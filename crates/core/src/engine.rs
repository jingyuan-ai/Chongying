use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use crate::db::Database;
use crate::error::Error;
use crate::hashing::{install_thread_pool, md5_path_set};
use crate::model::*;
use crate::paths::{cpu_count, default_db_path, normalize_dir, path_under};
use crate::progress::ProgressState;
use crate::scan::{self, entry_from};

#[derive(Clone)]
pub struct Engine {
    inner: Arc<Inner>,
}

struct Inner {
    db_path: PathBuf,
    db: Mutex<Database>,
    job: Mutex<JobSlot>,
    progress: ProgressState,
}

struct JobSlot {
    running: bool,
    cancel: Arc<AtomicBool>,
}

struct JobGuard<'a> {
    inner: &'a Inner,
}

impl Drop for JobGuard<'_> {
    fn drop(&mut self) {
        self.inner.progress.mark_stopped();
        let mut job = lock_job(&self.inner.job);
        job.running = false;
    }
}

impl Engine {
    pub fn open(path: impl AsRef<Path>) -> Result<Self, Error> {
        install_thread_pool();
        let path = path.as_ref().to_path_buf();
        let db = Database::open(&path)?;
        Ok(Self {
            inner: Arc::new(Inner {
                db_path: path,
                db: Mutex::new(db),
                job: Mutex::new(JobSlot {
                    running: false,
                    cancel: Arc::new(AtomicBool::new(false)),
                }),
                progress: ProgressState::new(),
            }),
        })
    }

    pub fn open_default() -> Result<Self, Error> {
        if let Ok(custom) = std::env::var("CHONGYING_DB") {
            let custom = custom.trim();
            if !custom.is_empty() {
                return Self::open(PathBuf::from(custom));
            }
        }
        Self::open(default_db_path())
    }

    pub fn db_path(&self) -> &Path {
        &self.inner.db_path
    }

    pub fn progress(&self) -> ProgressSnapshot {
        self.inner.progress.snapshot()
    }

    pub fn bootstrap(&self) -> Result<Bootstrap, Error> {
        Ok(Bootstrap {
            stats: self.stats()?,
            roots: self.root_infos()?,
            progress: self.progress(),
        })
    }

    pub fn stats(&self) -> Result<Stats, Error> {
        let db = lock_db(&self.inner.db);
        Ok(Stats {
            file_count: db.count_files()?,
            missing_count: db.count_status(crate::model::STATUS_MISSING)?,
            unreadable_count: db.count_status(crate::model::STATUS_UNREADABLE)?,
            root_count: db.list_roots()?.len() as i64,
            resolved_count: db.count_resolutions()?,
            db_path: self.inner.db_path.display().to_string(),
            cpu_count: cpu_count(),
        })
    }

    pub fn add_roots(&self, paths: Vec<String>) -> Result<AddRootsResponse, Error> {
        self.ensure_idle()?;
        let mut added = Vec::new();
        let mut errors = Vec::new();
        let mut notices = Vec::new();
        {
            let mut db = lock_db(&self.inner.db);
            let existing = db.root_paths()?;
            for raw in paths {
                match normalize_dir(&raw) {
                    Ok(path) => {
                        if existing.iter().any(|item| item == &path)
                            || added.iter().any(|item| item == &path)
                        {
                            notices.push(PathMessage {
                                path: path.clone(),
                                message: "这个文件夹已经在列表里".into(),
                            });
                            continue;
                        }
                        if let Some(parent) = existing
                            .iter()
                            .chain(added.iter())
                            .find(|parent| path_under(parent, &path))
                        {
                            notices.push(PathMessage {
                                path: path.clone(),
                                message: format!("它已经包含在「{parent}」里，仍会单独记一笔，方便以后只更新这一层"),
                            });
                        }
                        db.upsert_root(&path)?;
                        added.push(path);
                    }
                    Err(err) => errors.push(PathMessage {
                        path: raw,
                        message: err.to_string(),
                    }),
                }
            }
        }
        let roots = self.root_infos()?;
        let added = roots
            .iter()
            .filter(|root| added.iter().any(|path| path == &root.path))
            .cloned()
            .collect();
        Ok(AddRootsResponse {
            added,
            errors,
            notices,
            roots,
        })
    }

    pub fn remove_root(&self, path: &str) -> Result<RemoveRootReport, Error> {
        self.ensure_idle()?;
        let mut db = lock_db(&self.inner.db);
        let roots = db.root_paths()?;
        let target = match_root(&roots, path)?;
        let others: Vec<String> = roots.into_iter().filter(|root| root != &target).collect();
        let under = db.paths_under(&target)?;
        let remove: Vec<String> = under
            .into_iter()
            .filter(|file| !others.iter().any(|root| path_under(root, file)))
            .collect();
        db.delete_resolutions_mentioning(&remove)?;
        let removed_files = db.delete_files(&remove)?;
        db.delete_root(&target)?;
        drop(db);
        Ok(RemoveRootReport {
            path: target,
            removed_files,
            roots: self.root_infos()?,
        })
    }

    pub fn list_duplicates(
        &self,
        offset: usize,
        limit: usize,
        query: Option<String>,
        include_resolved: bool,
    ) -> Result<DuplicatePage, Error> {
        let limit = limit.clamp(1, 100);
        let query = normalize_query(query);
        let rows = lock_db(&self.inner.db).duplicate_rows()?;
        let live = scan::classify_files(&rows);
        let status_updates = status_changes(&rows, &live);
        let resolutions = {
            let mut db = lock_db(&self.inner.db);
            if !status_updates.is_empty() {
                db.set_statuses(&status_updates)?;
            }
            db.resolution_keys()?
        };
        build_duplicate_page(&rows, &live, &resolutions, offset, limit, query, include_resolved)
    }

    pub fn list_missing(
        &self,
        offset: usize,
        limit: usize,
        query: Option<String>,
    ) -> Result<MissingPage, Error> {
        let limit = limit.clamp(1, 200);
        let query = normalize_query(query);
        let rows = lock_db(&self.inner.db).all_files()?;
        let live = scan::classify_files(&rows);
        let status_updates = status_changes(&rows, &live);
        if !status_updates.is_empty() {
            lock_db(&self.inner.db).set_statuses(&status_updates)?;
        }
        let mut files = Vec::new();
        let mut unreadable = 0usize;
        for (row, info) in rows.iter().zip(live.iter()) {
            match FileStatus::from_i64(info.status) {
                FileStatus::Missing => files.push(entry_from(row, info)),
                FileStatus::Unreadable => unreadable += 1,
                FileStatus::Ok => {}
            }
        }
        if let Some(query) = &query {
            files.retain(|file| {
                file.name.to_lowercase().contains(query)
                    || file.path.to_lowercase().contains(query)
            });
        }
        files.sort_by(|a, b| a.path.cmp(&b.path));
        let total = files.len();
        let page = files.into_iter().skip(offset).take(limit).collect();
        Ok(MissingPage {
            total,
            offset,
            limit,
            unreadable_count: unreadable,
            files: page,
        })
    }

    pub fn start_scan(&self, roots: Vec<String>, force: bool) -> Result<JobStart, Error> {
        let cancel = self.begin_job("scan")?;
        let job_id = self.inner.progress.job_id();
        let inner = Arc::clone(&self.inner);
        let spawned = thread::Builder::new()
            .name("chongying-scan".into())
            .spawn(move || {
                let _guard = JobGuard { inner: &inner };
                let db_path = inner.db_path.display().to_string();
                let result = scan::run_scan(&inner.db, &db_path, roots, force, &inner.progress, &cancel);
                finish_progress(&inner.progress, &result);
            });
        self.after_spawn(spawned, job_id)
    }

    pub fn start_refresh(&self, force: bool) -> Result<JobStart, Error> {
        let cancel = self.begin_job("refresh")?;
        let job_id = self.inner.progress.job_id();
        let inner = Arc::clone(&self.inner);
        let spawned = thread::Builder::new()
            .name("chongying-refresh".into())
            .spawn(move || {
                let _guard = JobGuard { inner: &inner };
                let result = scan::run_refresh(&inner.db, force, &inner.progress, &cancel);
                finish_progress(&inner.progress, &result);
            });
        self.after_spawn(spawned, job_id)
    }

    pub fn scan_blocking(&self, roots: Vec<String>, force: bool) -> Result<ScanReport, Error> {
        let cancel = self.begin_job("scan")?;
        let _guard = JobGuard { inner: &self.inner };
        let db_path = self.inner.db_path.display().to_string();
        let result = scan::run_scan(
            &self.inner.db,
            &db_path,
            roots,
            force,
            &self.inner.progress,
            &cancel,
        );
        finish_progress(&self.inner.progress, &result);
        result
    }

    pub fn refresh_blocking(&self, force: bool) -> Result<ScanReport, Error> {
        let cancel = self.begin_job("refresh")?;
        let _guard = JobGuard { inner: &self.inner };
        let result = scan::run_refresh(&self.inner.db, force, &self.inner.progress, &cancel);
        finish_progress(&self.inner.progress, &result);
        result
    }

    pub fn cancel(&self) {
        let job = lock_job(&self.inner.job);
        job.cancel.store(true, Ordering::SeqCst);
        self.inner.progress.cancelled.store(true, Ordering::SeqCst);
    }

    pub fn resolve(&self, md5: &str, keep_all: bool, keep_path: Option<&str>) -> Result<ResolveReport, Error> {
        self.ensure_idle()?;
        let rows = {
            let db = lock_db(&self.inner.db);
            let rows = db.files_by_md5(md5)?;
            if rows.len() < 2 {
                return Err(Error::msg("这组文件已经不是重复项"));
            }
            rows
        };
        if keep_all {
            let paths: Vec<String> = rows.iter().map(|row| row.path.clone()).collect();
            lock_db(&self.inner.db).insert_resolution(md5, &paths)?;
            return Ok(ResolveReport {
                md5: md5.to_string(),
                keep_all: true,
                kept_path: None,
                trashed: Vec::new(),
                removed_records: Vec::new(),
                errors: Vec::new(),
                hardlink_notes: Vec::new(),
            });
        }
        let keep = keep_path
            .map(str::trim)
            .filter(|path| !path.is_empty())
            .ok_or_else(|| Error::msg("请选择要保留的那一份"))?;
        if !rows.iter().any(|row| row.path == keep) {
            return Err(Error::msg("要保留的文件不在这组重复里"));
        }
        let keep_meta = std::fs::symlink_metadata(keep).map_err(|_| {
            Error::msg("要保留的文件暂不存在，请另选一份还在磁盘上的")
        })?;
        if !keep_meta.is_file() || keep_meta.file_type().is_symlink() {
            return Err(Error::msg("要保留的路径不是普通文件"));
        }
        let keep_key = hardlink_of(&keep_meta);
        let db_path = self.inner.db_path.display().to_string();
        let mut trashed = Vec::new();
        let mut removed_records = Vec::new();
        let mut errors = Vec::new();
        let mut hardlink_notes = Vec::new();
        for row in &rows {
            if row.path == keep {
                continue;
            }
            if crate::paths::is_app_db(&row.path, &db_path) {
                errors.push(PathMessage {
                    path: row.path.clone(),
                    message: "这是重影自己的数据库，不能删除".into(),
                });
                continue;
            }
            match std::fs::symlink_metadata(&row.path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    removed_records.push(row.path.clone());
                }
                Err(err) => errors.push(PathMessage {
                    path: row.path.clone(),
                    message: format!("无法确认这个文件：{err}"),
                }),
                Ok(meta) => {
                    if meta.file_type().is_symlink() || !meta.is_file() {
                        removed_records.push(row.path.clone());
                        errors.push(PathMessage {
                            path: row.path.clone(),
                            message: "不是普通文件，只从记录里移除，没有动磁盘".into(),
                        });
                        continue;
                    }
                    if let Some(key) = hardlink_of(&meta) {
                        if keep_key.as_ref() == Some(&key) {
                            hardlink_notes.push(format!(
                                "「{}」和保留的文件是同一个硬链接，去掉这个路径不会释放磁盘空间",
                                row.name
                            ));
                        }
                    }
                    match trash::delete(&row.path) {
                        Ok(()) => {
                            trashed.push(row.path.clone());
                            removed_records.push(row.path.clone());
                        }
                        Err(err) => errors.push(PathMessage {
                            path: row.path.clone(),
                            message: format!("无法移到废纸篓：{err}"),
                        }),
                    }
                }
            }
        }
        if !removed_records.is_empty() {
            let mut db = lock_db(&self.inner.db);
            db.delete_resolutions_mentioning(&removed_records)?;
            db.delete_files(&removed_records)?;
        }
        Ok(ResolveReport {
            md5: md5.to_string(),
            keep_all: false,
            kept_path: Some(keep.to_string()),
            trashed,
            removed_records,
            errors,
            hardlink_notes,
        })
    }

    pub fn clean(&self, mode: &str) -> Result<CleanReport, Error> {
        self.ensure_idle()?;
        let mut db = lock_db(&self.inner.db);
        match mode {
            "missing" => {
                let (removed_files, removed_resolutions) = db.delete_missing()?;
                Ok(CleanReport {
                    removed_files,
                    removed_roots: 0,
                    removed_resolutions,
                    errors: Vec::new(),
                })
            }
            "all" => {
                let (removed_files, removed_roots, removed_resolutions) = db.wipe()?;
                Ok(CleanReport {
                    removed_files,
                    removed_roots,
                    removed_resolutions,
                    errors: Vec::new(),
                })
            }
            _ => Err(Error::msg("未知的清理方式")),
        }
    }

    pub fn drop_records(&self, paths: Vec<String>) -> Result<CleanReport, Error> {
        self.ensure_idle()?;
        let mut removed = Vec::new();
        let mut errors = Vec::new();
        for path in paths {
            match std::fs::symlink_metadata(&path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => removed.push(path),
                Err(err) => errors.push(PathMessage {
                    path,
                    message: format!("无法确认这个路径，记录还留着：{err}"),
                }),
                Ok(_) => errors.push(PathMessage {
                    path,
                    message: "文件还在，不能只删记录".into(),
                }),
            }
        }
        let mut db = lock_db(&self.inner.db);
        let removed_resolutions = db.delete_resolutions_mentioning(&removed)?;
        let removed_files = db.delete_files(&removed)?;
        Ok(CleanReport {
            removed_files,
            removed_roots: 0,
            removed_resolutions,
            errors,
        })
    }

    pub fn forget(&self, all: bool, md5: Option<&str>, paths: Option<&[String]>) -> Result<ForgetReport, Error> {
        self.ensure_idle()?;
        let mut db = lock_db(&self.inner.db);
        let removed = if all {
            db.delete_all_resolutions()?
        } else if let (Some(md5), Some(paths)) = (md5, paths) {
            db.delete_resolution(md5, paths)?
        } else if let Some(md5) = md5 {
            db.delete_resolutions_for_md5(md5)?
        } else {
            return Err(Error::msg("没有指定要撤销的处理结果"));
        };
        Ok(ForgetReport { removed })
    }

    fn root_infos(&self) -> Result<Vec<RootInfo>, Error> {
        let db = lock_db(&self.inner.db);
        let roots = db.list_roots()?;
        let files = db.all_files()?;
        let mut infos = Vec::with_capacity(roots.len());
        for root in roots {
            let mut file_count = 0i64;
            let mut missing_count = 0i64;
            for file in &files {
                if path_under(&root.path, &file.path) {
                    file_count += 1;
                    if file.status == crate::model::STATUS_MISSING {
                        missing_count += 1;
                    }
                }
            }
            infos.push(RootInfo {
                exists: Path::new(&root.path).is_dir(),
                path: root.path,
                added_at_ms: root.added_at,
                last_scanned_at_ms: root.last_scanned_at,
                file_count,
                missing_count,
            });
        }
        Ok(infos)
    }

    fn ensure_idle(&self) -> Result<(), Error> {
        let job = lock_job(&self.inner.job);
        if job.running {
            Err(Error::Busy)
        } else {
            Ok(())
        }
    }

    fn begin_job(&self, kind: &str) -> Result<Arc<AtomicBool>, Error> {
        let mut job = lock_job(&self.inner.job);
        if job.running {
            return Err(Error::Busy);
        }
        let cancel = Arc::new(AtomicBool::new(false));
        job.cancel = Arc::clone(&cancel);
        job.running = true;
        drop(job);
        self.inner.progress.reset(kind);
        Ok(cancel)
    }

    fn after_spawn(
        &self,
        spawned: std::io::Result<thread::JoinHandle<()>>,
        job_id: u64,
    ) -> Result<JobStart, Error> {
        match spawned {
            Ok(_) => Ok(JobStart {
                started: true,
                job_id,
            }),
            Err(err) => {
                self.inner.progress.mark_stopped();
                let mut job = lock_job(&self.inner.job);
                job.running = false;
                Err(Error::msg(format!("无法启动计算线程：{err}")))
            }
        }
    }
}

fn finish_progress(progress: &ProgressState, result: &Result<ScanReport, Error>) {
    match result {
        Ok(report) if report.cancelled => {
            progress.set_phase("已取消");
            progress.set_report(report.clone());
        }
        Ok(report) => {
            progress.set_phase("完成");
            progress.set_report(report.clone());
        }
        Err(err) => {
            progress.set_phase("没有完成");
            progress.set_error(err.to_string());
        }
    }
}

fn build_duplicate_page(
    rows: &[crate::db::FileRow],
    live: &[scan::LiveInfo],
    resolutions: &std::collections::HashSet<(String, String)>,
    offset: usize,
    limit: usize,
    query: Option<String>,
    include_resolved: bool,
) -> Result<DuplicatePage, Error> {
    let mut groups_by_md5: HashMap<String, Vec<usize>> = HashMap::new();
    let mut order = Vec::new();
    for (index, row) in rows.iter().enumerate() {
        if !groups_by_md5.contains_key(&row.md5) {
            order.push(row.md5.clone());
        }
        groups_by_md5.entry(row.md5.clone()).or_default().push(index);
    }

    let mut hidden = 0usize;
    let mut actionable = 0usize;
    let mut reclaimable_bytes = 0u64;
    let mut duplicate_files = 0usize;
    let mut visible = Vec::new();

    for md5 in order {
        let indexes = &groups_by_md5[&md5];
        let mut files = Vec::with_capacity(indexes.len());
        for index in indexes {
            files.push(entry_from(&rows[*index], &live[*index]));
        }
        files.sort_by(|a, b| a.mtime_ms.cmp(&b.mtime_ms).then(a.path.cmp(&b.path)));
        if let Some(query) = &query {
            let hit = files.iter().any(|file| {
                file.name.to_lowercase().contains(query)
                    || file.path.to_lowercase().contains(query)
                    || file.md5.starts_with(query.as_str())
            });
            if !hit {
                continue;
            }
        }
        let paths: Vec<String> = files.iter().map(|file| file.path.clone()).collect();
        let hidden_resolved = resolutions.contains(&(md5.clone(), md5_path_set(&md5, &paths)));
        let total_bytes: u64 = files.iter().map(|file| file.size).sum();
        let max_size = files.iter().map(|file| file.size).max().unwrap_or(0);
        let reclaimable = total_bytes.saturating_sub(max_size);
        let file_count = files.len();
        let group = DuplicateGroup {
            md5,
            files,
            file_count,
            total_bytes,
            reclaimable_bytes: reclaimable,
            hidden_resolved,
        };
        if hidden_resolved {
            hidden += 1;
            if include_resolved {
                visible.push(group);
            }
        } else {
            actionable += 1;
            reclaimable_bytes += reclaimable;
            duplicate_files += file_count;
            visible.push(group);
        }
    }

    visible.sort_by(|a, b| {
        b.reclaimable_bytes
            .cmp(&a.reclaimable_bytes)
            .then(a.md5.cmp(&b.md5))
    });
    let total_groups = visible.len();
    let groups = visible.into_iter().skip(offset).take(limit).collect();
    Ok(DuplicatePage {
        total_groups,
        hidden_resolved: hidden,
        actionable_groups: actionable,
        reclaimable_bytes,
        duplicate_files,
        offset,
        limit,
        groups,
    })
}

fn status_changes(rows: &[crate::db::FileRow], live: &[scan::LiveInfo]) -> Vec<(String, i64)> {
    rows.iter()
        .zip(live.iter())
        .filter(|(row, info)| row.status != info.status)
        .map(|(row, info)| (row.path.clone(), info.status))
        .collect()
}

fn normalize_query(query: Option<String>) -> Option<String> {
    query.and_then(|value| {
        let trimmed = value.trim().to_lowercase();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    })
}

fn match_root(roots: &[String], request: &str) -> Result<String, Error> {
    if let Some(found) = roots.iter().find(|root| root.as_str() == request.trim()) {
        return Ok(found.clone());
    }
    if let Ok(canon) = normalize_dir(request) {
        if let Some(found) = roots.iter().find(|root| root.as_str() == canon) {
            return Ok(found.clone());
        }
    }
    Err(Error::msg("没有这个文件夹的记录"))
}

fn hardlink_of(meta: &std::fs::Metadata) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        Some(format!("{}:{}", meta.dev(), meta.ino()))
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        None
    }
}

fn lock_db(db: &Mutex<Database>) -> std::sync::MutexGuard<'_, Database> {
    db.lock().unwrap_or_else(|err| err.into_inner())
}

fn lock_job(job: &Mutex<JobSlot>) -> std::sync::MutexGuard<'_, JobSlot> {
    job.lock().unwrap_or_else(|err| err.into_inner())
}
