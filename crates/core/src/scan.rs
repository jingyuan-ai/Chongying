use std::collections::HashSet;
use std::fs::Metadata;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Instant;

use jwalk::WalkDir;
use rayon::prelude::*;

use crate::db::{CacheEntry, Database, FileRow, NewFile, RefreshWrite};
use crate::error::Error;
use crate::hashing::{md5_file, note_current_path};
use crate::model::{FileEntry, FileStatus, STATUS_OK};
use crate::paths::{file_name_of, is_app_db, path_under};
use crate::progress::ProgressState;

#[derive(Clone)]
struct SeenFile {
    path: String,
    size: u64,
    mtime_ns: i64,
}

struct WalkOutcome {
    files: Vec<SeenFile>,
    protected: Vec<String>,
    warnings: Vec<String>,
    warning_count: u64,
    completed: bool,
}

pub struct LiveInfo {
    pub status: i64,
    pub dirty: bool,
    pub hardlink_key: Option<String>,
}

enum Hashed {
    Ok {
        root: String,
        file: SeenFile,
        md5: String,
    },
    Fail(String, String),
    Cancelled(String),
}

pub fn run_scan(
    db: &Mutex<Database>,
    db_path: &str,
    mut roots: Vec<String>,
    force: bool,
    progress: &ProgressState,
    cancel: &AtomicBool,
) -> Result<crate::model::ScanReport, Error> {
    let started = Instant::now();
    if roots.is_empty() {
        roots = lock(db).root_paths()?;
    }
    if roots.is_empty() {
        return Err(Error::msg("还没有添加目录"));
    }
    for root in &roots {
        lock(db).upsert_root(root)?;
    }

    let (roots, nested) = crate::paths::collapse_nested(crate::paths::dedupe_paths(roots));
    let mut report = crate::model::ScanReport {
        roots: roots.clone(),
        ..crate::model::ScanReport::default()
    };
    for (child, parent) in &nested {
        push_warning(
            &mut report.warnings,
            &mut report.warning_count,
            format!("扫描「{parent}」时会包含「{child}」，这一轮不再单独遍历"),
        );
    }

    progress.set_phase("正在遍历目录");
    let mut planned: Vec<(String, SeenFile, Option<CacheEntry>)> = Vec::new();
    let mut walks: Vec<(String, WalkOutcome)> = Vec::new();

    for root in &roots {
        if cancel.load(Ordering::Relaxed) {
            report.cancelled = true;
            break;
        }
        if !Path::new(root).is_dir() {
            push_warning(
                &mut report.warnings,
                &mut report.warning_count,
                format!("{root} 暂不存在"),
            );
            let missing = lock(db).paths_under(root)?;
            lock(db).mark_missing(&missing)?;
            report.files_missing += missing.len() as u64;
            progress
                .files_missing
                .store(report.files_missing, Ordering::Relaxed);
            let count = lock(db).count_under(root)?;
            lock(db).touch_root(root, count)?;
            continue;
        }

        let walk = collect_files(root, db_path, progress, cancel)?;
        report.warning_count += walk.warning_count;
        for warning in &walk.warnings {
            if report.warnings.len() < 80 {
                report.warnings.push(warning.clone());
            }
        }
        if !walk.completed {
            report.cancelled = true;
        }
        let cache = lock(db).cache_under(root)?;
        for file in &walk.files {
            report.files_seen += 1;
            let cached = if force { None } else { cache.get(&file.path).cloned() };
            planned.push((root.clone(), file.clone(), cached));
        }
        walks.push((root.clone(), walk));
        if report.cancelled {
            break;
        }
    }

    progress
        .files_seen
        .store(report.files_seen, Ordering::Relaxed);

    let mut to_hash: Vec<(String, SeenFile)> = Vec::new();
    let mut ready: Vec<NewFile> = Vec::new();
    for (root, file, cached) in planned {
        if let Some(cached) = cached {
            if cached.size == file.size && cached.mtime_ns == file.mtime_ns {
                report.files_skipped += 1;
                progress
                    .files_skipped
                    .fetch_add(1, Ordering::Relaxed);
                ready.push(new_file(&file, cached.md5, &root));
                continue;
            }
        }
        to_hash.push((root, file));
    }
    progress
        .files_total
        .store(to_hash.len() as u64, Ordering::Relaxed);

    progress.set_phase("正在计算 MD5");
    let hashed = hash_all(&to_hash, progress, cancel);
    let mut failed: HashSet<String> = HashSet::new();
    for item in hashed {
        match item {
            Hashed::Ok { root, file, md5 } => {
                ready.push(new_file(&file, md5, &root));
                report.files_hashed += 1;
            }
            Hashed::Fail(path, message) => {
                push_warning(
                    &mut report.warnings,
                    &mut report.warning_count,
                    format!("无法计算 {path}：{message}"),
                );
                failed.insert(path);
            }
            Hashed::Cancelled(path) => {
                report.cancelled = true;
                failed.insert(path);
            }
        }
    }
    report.bytes_hashed = progress.bytes_hashed.load(Ordering::Relaxed);

    progress.set_phase("正在写入记录");
    for chunk in ready.chunks(400) {
        lock(db).upsert_files(chunk)?;
    }

    if !report.cancelled {
        for (root, walk) in &walks {
            if !walk.completed {
                continue;
            }
            let mut protect = walk.protected.clone();
            protect.extend(failed.iter().cloned());
            let cache = lock(db).cache_under(root)?;
            let seen: HashSet<&str> = walk.files.iter().map(|file| file.path.as_str()).collect();
            let mut missing = Vec::new();
            for path in cache.keys() {
                if seen.contains(path.as_str()) || is_protected(path, &protect) {
                    continue;
                }
                missing.push(path.clone());
            }
            lock(db).mark_missing(&missing)?;
            report.files_missing += missing.len() as u64;
            let count = lock(db).count_under(root)?;
            lock(db).touch_root(root, count)?;
        }
    }
    progress
        .files_missing
        .store(report.files_missing, Ordering::Relaxed);

    for (child, parent) in &nested {
        if walks
            .iter()
            .any(|(root, walk)| root == parent && walk.completed && !report.cancelled)
        {
            let count = lock(db).count_under(child)?;
            lock(db).touch_root(child, count)?;
        }
    }

    report.elapsed_ms = started.elapsed().as_millis() as u64;
    Ok(report)
}

pub fn run_refresh(
    db: &Mutex<Database>,
    force: bool,
    progress: &ProgressState,
    cancel: &AtomicBool,
) -> Result<crate::model::ScanReport, Error> {
    let started = Instant::now();
    progress.set_phase("正在核对已记录的文件");
    let rows = lock(db).all_files()?;
    progress
        .files_total
        .store(rows.len() as u64, Ordering::Relaxed);
    progress.files_seen.store(rows.len() as u64, Ordering::Relaxed);

    let updates: Vec<(String, Option<RefreshWrite>)> = rows
        .par_iter()
        .map(|row| {
            if cancel.load(Ordering::Relaxed) {
                return (row.path.clone(), None);
            }
            note_current_path(&progress.current_path, &row.path);
            let action = refresh_one(row, force, progress, cancel);
            (row.path.clone(), action)
        })
        .collect();

    let mut report = crate::model::ScanReport::default();
    report.files_seen = rows.len() as u64;
    let old_status: std::collections::HashMap<&str, i64> = rows
        .iter()
        .map(|row| (row.path.as_str(), row.status))
        .collect();
    let mut writes = Vec::new();
    for (path, action) in updates {
        match action {
            None => report.cancelled = true,
            Some(RefreshWrite::Present) => {
                report.files_skipped += 1;
                progress.files_skipped.fetch_add(1, Ordering::Relaxed);
                if old_status.get(path.as_str()).copied().unwrap_or(STATUS_OK) != STATUS_OK {
                    writes.push((path, RefreshWrite::Present));
                }
            }
            Some(RefreshWrite::Missing) => {
                report.files_missing += 1;
                writes.push((path, RefreshWrite::Missing));
            }
            Some(RefreshWrite::Unreadable) => {
                writes.push((path, RefreshWrite::Unreadable));
            }
            Some(RefreshWrite::Updated { md5, size, mtime_ns }) => {
                report.files_hashed += 1;
                writes.push((
                    path,
                    RefreshWrite::Updated { md5, size, mtime_ns },
                ));
            }
        }
    }
    progress
        .files_missing
        .store(report.files_missing, Ordering::Relaxed);
    progress.set_phase("正在写入记录");
    lock(db).apply_refresh(&writes)?;
    report.bytes_hashed = progress.bytes_hashed.load(Ordering::Relaxed);
    report.elapsed_ms = started.elapsed().as_millis() as u64;
    report.cancelled = report.cancelled || cancel.load(Ordering::Relaxed);
    Ok(report)
}

fn refresh_one(
    row: &FileRow,
    force: bool,
    progress: &ProgressState,
    cancel: &AtomicBool,
) -> Option<RefreshWrite> {
    if cancel.load(Ordering::Relaxed) {
        return None;
    }
    let path = Path::new(&row.path);
    match std::fs::symlink_metadata(path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Some(RefreshWrite::Missing),
        Err(_) => Some(RefreshWrite::Unreadable),
        Ok(meta) => {
            if !is_regular_file(&meta) || is_dataless(&meta) {
                return Some(RefreshWrite::Unreadable);
            }
            let size = meta.len();
            let mtime_ns = mtime_ns_of(&meta);
            if !force && size == row.size && mtime_ns == row.mtime_ns {
                return Some(RefreshWrite::Present);
            }
            match md5_file(path, cancel, &progress.bytes_hashed) {
                Ok(md5) => {
                    progress.files_hashed.fetch_add(1, Ordering::Relaxed);
                    Some(RefreshWrite::Updated {
                        md5,
                        size,
                        mtime_ns,
                    })
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => None,
                Err(_) => Some(RefreshWrite::Unreadable),
            }
        }
    }
}

pub fn classify_files(rows: &[FileRow]) -> Vec<LiveInfo> {
    if rows.is_empty() {
        return Vec::new();
    }
    rows.par_iter().map(classify_one).collect()
}

pub fn classify_one(row: &FileRow) -> LiveInfo {
    match std::fs::symlink_metadata(&row.path) {
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => LiveInfo {
            status: FileStatus::Missing.as_i64(),
            dirty: false,
            hardlink_key: None,
        },
        Err(_) => LiveInfo {
            status: FileStatus::Unreadable.as_i64(),
            dirty: false,
            hardlink_key: None,
        },
        Ok(meta) => {
            if !is_regular_file(&meta) || is_dataless(&meta) {
                return LiveInfo {
                    status: FileStatus::Unreadable.as_i64(),
                    dirty: false,
                    hardlink_key: None,
                };
            }
            let size = meta.len();
            let mtime_ns = mtime_ns_of(&meta);
            LiveInfo {
                status: FileStatus::Ok.as_i64(),
                dirty: size != row.size || mtime_ns != row.mtime_ns,
                hardlink_key: hardlink_key_of(&meta),
            }
        }
    }
}

pub fn entry_from(row: &FileRow, live: &LiveInfo) -> FileEntry {
    FileEntry {
        path: row.path.clone(),
        name: row.name.clone(),
        md5: row.md5.clone(),
        size: row.size,
        mtime_ms: row.mtime_ns / 1_000_000,
        status: FileStatus::from_i64(live.status),
        root_path: row.root_path.clone(),
        hardlink_key: live.hardlink_key.clone(),
        dirty: live.dirty,
    }
}

fn collect_files(
    root: &str,
    db_path: &str,
    progress: &ProgressState,
    cancel: &AtomicBool,
) -> Result<WalkOutcome, Error> {
    let mut outcome = WalkOutcome {
        files: Vec::new(),
        protected: Vec::new(),
        warnings: Vec::new(),
        warning_count: 0,
        completed: true,
    };
    let walker = WalkDir::new(root)
        .follow_links(false)
        .skip_hidden(false)
        .parallelism(jwalk::Parallelism::RayonDefaultPool {
            busy_timeout: std::time::Duration::from_secs(1),
        });
    for entry in walker {
        if cancel.load(Ordering::Relaxed) {
            outcome.completed = false;
            break;
        }
        match entry {
            Ok(entry) => {
                let file_type = entry.file_type();
                if file_type.is_dir() || file_type.is_symlink() || !file_type.is_file() {
                    continue;
                }
                let path = entry.path();
                let Some(path_str) = path.to_str() else {
                    push_warning(
                        &mut outcome.warnings,
                        &mut outcome.warning_count,
                        format!("跳过无法用 UTF-8 表示的路径：{}", path.display()),
                    );
                    continue;
                };
                if is_app_db(path_str, db_path) {
                    outcome.protected.push(path_str.to_string());
                    continue;
                }
                note_current_path(&progress.current_path, path_str);
                match entry.metadata() {
                    Ok(meta) => {
                        if is_dataless(&meta) || !is_regular_file(&meta) {
                            push_warning(
                                &mut outcome.warnings,
                                &mut outcome.warning_count,
                                format!("{path_str} 还没下载到本地或不是普通文件，已跳过"),
                            );
                            outcome.protected.push(path_str.to_string());
                            continue;
                        }
                        outcome.files.push(SeenFile {
                            path: path_str.to_string(),
                            size: meta.len(),
                            mtime_ns: mtime_ns_of(&meta),
                        });
                        progress.files_seen.fetch_add(1, Ordering::Relaxed);
                    }
                    Err(err) => {
                        push_warning(
                            &mut outcome.warnings,
                            &mut outcome.warning_count,
                            format!("无法读取 {path_str}：{err}"),
                        );
                        if path.exists() {
                            outcome.protected.push(path_str.to_string());
                        }
                    }
                }
            }
            Err(err) => {
                push_warning(
                    &mut outcome.warnings,
                    &mut outcome.warning_count,
                    format!("遍历时出错：{err}"),
                );
                if let Some(path) = err.path() {
                    if path.exists() {
                        if let Some(text) = path.to_str() {
                            outcome.protected.push(text.to_string());
                        }
                    }
                }
            }
        }
    }
    Ok(outcome)
}

fn hash_all(
    files: &[(String, SeenFile)],
    progress: &ProgressState,
    cancel: &AtomicBool,
) -> Vec<Hashed> {
    files
        .par_iter()
        .map(|(root, file)| {
            if cancel.load(Ordering::Relaxed) {
                return Hashed::Cancelled(file.path.clone());
            }
            note_current_path(&progress.current_path, &file.path);
            match md5_file(Path::new(&file.path), cancel, &progress.bytes_hashed) {
                Ok(md5) => {
                    progress.files_hashed.fetch_add(1, Ordering::Relaxed);
                    Hashed::Ok {
                        root: root.clone(),
                        file: file.clone(),
                        md5,
                    }
                }
                Err(err) if err.kind() == std::io::ErrorKind::Interrupted => {
                    Hashed::Cancelled(file.path.clone())
                }
                Err(err) => Hashed::Fail(file.path.clone(), err.to_string()),
            }
        })
        .collect()
}

fn new_file(file: &SeenFile, md5: String, root: &str) -> NewFile {
    NewFile {
        path: file.path.clone(),
        name: file_name_of(&file.path),
        md5,
        size: file.size,
        mtime_ns: file.mtime_ns,
        root_path: root.to_string(),
    }
}

fn is_protected(path: &str, protected: &[String]) -> bool {
    protected
        .iter()
        .any(|prefix| prefix == path || path_under(prefix, path))
}

fn push_warning(warnings: &mut Vec<String>, count: &mut u64, message: String) {
    *count += 1;
    if warnings.len() < 80 {
        warnings.push(message);
    }
}

fn lock(db: &Mutex<Database>) -> std::sync::MutexGuard<'_, Database> {
    db.lock().unwrap_or_else(|err| err.into_inner())
}

#[cfg(unix)]
fn mtime_ns_of(meta: &Metadata) -> i64 {
    use std::os::unix::fs::MetadataExt;
    meta.mtime()
        .saturating_mul(1_000_000_000)
        .saturating_add(meta.mtime_nsec())
}

#[cfg(not(unix))]
fn mtime_ns_of(meta: &Metadata) -> i64 {
    meta.modified()
        .ok()
        .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|duration| duration.as_nanos() as i64)
        .unwrap_or(0)
}

#[cfg(unix)]
fn hardlink_key_of(meta: &Metadata) -> Option<String> {
    use std::os::unix::fs::MetadataExt;
    Some(format!("{}:{}", meta.dev(), meta.ino()))
}

#[cfg(not(unix))]
fn hardlink_key_of(_meta: &Metadata) -> Option<String> {
    None
}

#[cfg(unix)]
fn is_regular_file(meta: &Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let kind = meta.file_type();
    meta.is_file()
        && !kind.is_symlink()
        && !kind.is_fifo()
        && !kind.is_socket()
        && !kind.is_block_device()
        && !kind.is_char_device()
}

#[cfg(not(unix))]
fn is_regular_file(meta: &Metadata) -> bool {
    meta.is_file()
}

#[cfg(target_os = "macos")]
fn is_dataless(meta: &Metadata) -> bool {
    // `st_flags` 只在 Darwin 的 MetadataExt 上，Unix 那份 trait 没有这个方法。
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    meta.st_flags() & SF_DATALESS != 0
}

#[cfg(not(target_os = "macos"))]
fn is_dataless(_meta: &Metadata) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::{lock, run_scan};
    use crate::db::Database;
    use crate::progress::ProgressState;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::Mutex;

    #[test]
    fn cancelled_scan_does_not_drop_existing_records() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("root");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("a.txt"), b"same").unwrap();
        std::fs::write(root.join("b.txt"), b"same").unwrap();
        let db_file = dir.path().join("t.db");
        let db = Mutex::new(Database::open(&db_file).unwrap());
        let progress = ProgressState::new();
        let root_text = root.to_str().unwrap().to_string();
        let idle = AtomicBool::new(false);
        run_scan(
            &db,
            db_file.to_str().unwrap(),
            vec![root_text.clone()],
            false,
            &progress,
            &idle,
        )
        .unwrap();
        assert_eq!(lock(&db).count_files().unwrap(), 2);

        progress.reset("scan");
        let cancel = AtomicBool::new(true);
        assert!(cancel.load(Ordering::SeqCst));
        let report = run_scan(
            &db,
            db_file.to_str().unwrap(),
            vec![root_text],
            true,
            &progress,
            &cancel,
        )
        .unwrap();
        assert!(report.cancelled);
        assert_eq!(report.files_hashed, 0);
        assert_eq!(lock(&db).count_files().unwrap(), 2);
    }
}
