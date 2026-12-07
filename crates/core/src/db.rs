use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::time::Duration;

use rusqlite::{params, Connection};

use crate::error::Error;
use crate::hashing::md5_path_set;
use crate::model::{STATUS_MISSING, STATUS_OK};
use crate::paths::now_ms;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS roots (
    path TEXT PRIMARY KEY,
    added_at INTEGER NOT NULL,
    last_scanned_at INTEGER,
    file_count INTEGER NOT NULL DEFAULT 0
);
CREATE TABLE IF NOT EXISTS files (
    path TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    md5 TEXT NOT NULL,
    size INTEGER NOT NULL,
    mtime_ns INTEGER NOT NULL,
    scanned_at INTEGER NOT NULL,
    status INTEGER NOT NULL DEFAULT 0,
    root_path TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_files_md5 ON files(md5);
CREATE INDEX IF NOT EXISTS idx_files_status ON files(status);
CREATE TABLE IF NOT EXISTS resolutions (
    md5 TEXT NOT NULL,
    path_set_hash TEXT NOT NULL,
    paths_json TEXT NOT NULL,
    resolved_at INTEGER NOT NULL,
    PRIMARY KEY (md5, path_set_hash)
);
";

pub struct Database {
    conn: Connection,
}

#[derive(Debug, Clone)]
pub struct FileRow {
    pub path: String,
    pub name: String,
    pub md5: String,
    pub size: u64,
    pub mtime_ns: i64,
    pub status: i64,
    pub root_path: String,
}

#[derive(Debug, Clone)]
pub struct CacheEntry {
    pub md5: String,
    pub size: u64,
    pub mtime_ns: i64,
}

#[derive(Debug, Clone)]
pub struct RootRow {
    pub path: String,
    pub added_at: i64,
    pub last_scanned_at: Option<i64>,
}

#[derive(Debug, Clone)]
struct ResolutionRow {
    md5: String,
    path_set_hash: String,
    paths_json: String,
}

#[derive(Debug, Clone)]
pub struct NewFile {
    pub path: String,
    pub name: String,
    pub md5: String,
    pub size: u64,
    pub mtime_ns: i64,
    pub root_path: String,
}

pub enum RefreshWrite {
    Missing,
    Unreadable,
    Present,
    Updated { md5: String, size: u64, mtime_ns: i64 },
}

impl Database {
    pub fn open(path: &Path) -> Result<Self, Error> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|err| {
                    Error::msg(format!("无法创建数据库目录 {}：{err}", parent.display()))
                })?;
            }
        }
        let conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(8))?;
        conn.execute_batch(
            "
            PRAGMA journal_mode=WAL;
            PRAGMA synchronous=NORMAL;
            PRAGMA temp_store=MEMORY;
            PRAGMA mmap_size=268435456;
            PRAGMA cache_size=-64000;
            PRAGMA foreign_keys=ON;
            ",
        )?;
        conn.execute_batch(SCHEMA)?;
        let version: i64 = conn.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version == 0 {
            conn.execute_batch("PRAGMA user_version = 1")?;
        } else if version > 1 {
            return Err(Error::msg(format!(
                "数据库版本 {version} 比这个软件新，请换新版本打开"
            )));
        }
        Ok(Self { conn })
    }

    pub fn upsert_root(&mut self, path: &str) -> Result<(), Error> {
        self.conn.execute(
            "INSERT INTO roots (path, added_at, last_scanned_at, file_count)
             VALUES (?1, ?2, NULL, 0)
             ON CONFLICT(path) DO NOTHING",
            params![path, now_ms()],
        )?;
        Ok(())
    }

    pub fn touch_root(&mut self, path: &str, file_count: i64) -> Result<(), Error> {
        self.conn.execute(
            "UPDATE roots SET last_scanned_at = ?1, file_count = ?2 WHERE path = ?3",
            params![now_ms(), file_count, path],
        )?;
        Ok(())
    }

    pub fn delete_root(&mut self, path: &str) -> Result<(), Error> {
        self.conn
            .execute("DELETE FROM roots WHERE path = ?1", [path])?;
        Ok(())
    }

    pub fn list_roots(&self) -> Result<Vec<RootRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT path, added_at, last_scanned_at FROM roots ORDER BY added_at, path",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(RootRow {
                path: row.get(0)?,
                added_at: row.get(1)?,
                last_scanned_at: row.get(2)?,
            })
        })?;
        collect(rows)
    }

    pub fn root_paths(&self) -> Result<Vec<String>, Error> {
        Ok(self.list_roots()?.into_iter().map(|row| row.path).collect())
    }

    pub fn cache_under(&self, root: &str) -> Result<HashMap<String, CacheEntry>, Error> {
        if root == "/" {
            let mut stmt = self
                .conn
                .prepare("SELECT path, md5, size, mtime_ns FROM files")?;
            let rows = stmt.query_map([], map_cache)?;
            return rows_to_cache(rows);
        }
        let prefix = format!("{root}/");
        let mut stmt = self.conn.prepare(
            "SELECT path, md5, size, mtime_ns FROM files
             WHERE path = ?1 OR substr(path, 1, length(?2)) = ?2",
        )?;
        let rows = stmt.query_map(params![root, prefix], map_cache)?;
        rows_to_cache(rows)
    }

    pub fn paths_under(&self, root: &str) -> Result<Vec<String>, Error> {
        Ok(self.cache_under(root)?.into_keys().collect())
    }

    pub fn count_under(&self, root: &str) -> Result<i64, Error> {
        Ok(self.paths_under(root)?.len() as i64)
    }

    pub fn all_files(&self) -> Result<Vec<FileRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, md5, size, mtime_ns, status, root_path FROM files",
        )?;
        let rows = stmt.query_map([], map_file)?;
        collect(rows)
    }

    pub fn duplicate_rows(&self) -> Result<Vec<FileRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, md5, size, mtime_ns, status, root_path
             FROM files
             WHERE md5 IN (SELECT md5 FROM files GROUP BY md5 HAVING COUNT(*) > 1)",
        )?;
        let rows = stmt.query_map([], map_file)?;
        collect(rows)
    }

    pub fn files_by_md5(&self, md5: &str) -> Result<Vec<FileRow>, Error> {
        let mut stmt = self.conn.prepare(
            "SELECT path, name, md5, size, mtime_ns, status, root_path
             FROM files WHERE md5 = ?1 ORDER BY path",
        )?;
        let rows = stmt.query_map([md5], map_file)?;
        collect(rows)
    }

    pub fn upsert_files(&mut self, files: &[NewFile]) -> Result<(), Error> {
        let now = now_ms();
        let tx = self.conn.transaction()?;
        for file in files {
            tx.execute(
                "INSERT INTO files (path, name, md5, size, mtime_ns, scanned_at, status, root_path)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(path) DO UPDATE SET
                    name = excluded.name,
                    md5 = excluded.md5,
                    size = excluded.size,
                    mtime_ns = excluded.mtime_ns,
                    scanned_at = excluded.scanned_at,
                    status = 0,
                    root_path = excluded.root_path",
                params![
                    file.path,
                    file.name,
                    file.md5,
                    file.size as i64,
                    file.mtime_ns,
                    now,
                    STATUS_OK,
                    file.root_path
                ],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn mark_missing(&mut self, paths: &[String]) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        for path in paths {
            tx.execute(
                "UPDATE files SET status = ?1 WHERE path = ?2",
                params![STATUS_MISSING, path],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn set_statuses(&mut self, updates: &[(String, i64)]) -> Result<(), Error> {
        let tx = self.conn.transaction()?;
        for (path, status) in updates {
            tx.execute(
                "UPDATE files SET status = ?1 WHERE path = ?2",
                params![status, path],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn apply_refresh(&mut self, updates: &[(String, RefreshWrite)]) -> Result<(), Error> {
        let now = now_ms();
        let tx = self.conn.transaction()?;
        for (path, action) in updates {
            match action {
                RefreshWrite::Missing => {
                    tx.execute(
                        "UPDATE files SET status = 1 WHERE path = ?1",
                        [path],
                    )?;
                }
                RefreshWrite::Unreadable => {
                    tx.execute(
                        "UPDATE files SET status = 2 WHERE path = ?1",
                        [path],
                    )?;
                }
                RefreshWrite::Present => {
                    tx.execute(
                        "UPDATE files SET status = 0, scanned_at = ?1 WHERE path = ?2",
                        params![now, path],
                    )?;
                }
                RefreshWrite::Updated { md5, size, mtime_ns } => {
                    tx.execute(
                        "UPDATE files
                         SET status = 0, md5 = ?1, size = ?2, mtime_ns = ?3, scanned_at = ?4
                         WHERE path = ?5",
                        params![md5, *size as i64, mtime_ns, now, path],
                    )?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn delete_files(&mut self, paths: &[String]) -> Result<u64, Error> {
        let tx = self.conn.transaction()?;
        let mut removed = 0u64;
        for path in paths {
            removed += tx.execute("DELETE FROM files WHERE path = ?1", [path])? as u64;
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn count_files(&self) -> Result<i64, Error> {
        self.count("SELECT COUNT(*) FROM files")
    }

    pub fn count_status(&self, status: i64) -> Result<i64, Error> {
        let n: i64 = self
            .conn
            .query_row("SELECT COUNT(*) FROM files WHERE status = ?1", [status], |row| {
                row.get(0)
            })?;
        Ok(n)
    }

    pub fn count_resolutions(&self) -> Result<i64, Error> {
        self.count("SELECT COUNT(*) FROM resolutions")
    }

    pub fn resolution_keys(&self) -> Result<HashSet<(String, String)>, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT md5, path_set_hash FROM resolutions")?;
        let rows = stmt.query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?;
        let mut set = HashSet::new();
        for row in rows {
            set.insert(row?);
        }
        Ok(set)
    }

    pub fn insert_resolution(&mut self, md5: &str, paths: &[String]) -> Result<(), Error> {
        let key = md5_path_set(md5, paths);
        let mut ordered = paths.to_vec();
        ordered.sort();
        let json = serde_json::to_string(&ordered)
            .map_err(|err| Error::msg(format!("无法记录处理结果：{err}")))?;
        self.conn.execute(
            "INSERT INTO resolutions (md5, path_set_hash, paths_json, resolved_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(md5, path_set_hash) DO UPDATE SET
                paths_json = excluded.paths_json,
                resolved_at = excluded.resolved_at",
            params![md5, key, json, now_ms()],
        )?;
        Ok(())
    }

    pub fn delete_resolutions_mentioning(&mut self, paths: &[String]) -> Result<u64, Error> {
        if paths.is_empty() {
            return Ok(0);
        }
        let set: HashSet<&str> = paths.iter().map(String::as_str).collect();
        let all = self.all_resolutions()?;
        let tx = self.conn.transaction()?;
        let mut removed = 0u64;
        for row in all {
            let stored: Vec<String> =
                serde_json::from_str(&row.paths_json).unwrap_or_default();
            if stored.iter().any(|path| set.contains(path.as_str())) {
                removed += tx.execute(
                    "DELETE FROM resolutions WHERE md5 = ?1 AND path_set_hash = ?2",
                    params![row.md5, row.path_set_hash],
                )? as u64;
            }
        }
        tx.commit()?;
        Ok(removed)
    }

    pub fn delete_resolution(&mut self, md5: &str, paths: &[String]) -> Result<u64, Error> {
        let key = md5_path_set(md5, paths);
        let n = self.conn.execute(
            "DELETE FROM resolutions WHERE md5 = ?1 AND path_set_hash = ?2",
            params![md5, key],
        )?;
        Ok(n as u64)
    }

    pub fn delete_resolutions_for_md5(&mut self, md5: &str) -> Result<u64, Error> {
        let n = self
            .conn
            .execute("DELETE FROM resolutions WHERE md5 = ?1", [md5])?;
        Ok(n as u64)
    }

    pub fn delete_all_resolutions(&mut self) -> Result<u64, Error> {
        let n = self.conn.execute("DELETE FROM resolutions", [])?;
        Ok(n as u64)
    }

    pub fn wipe(&mut self) -> Result<(u64, u64, u64), Error> {
        let files = self.conn.execute("DELETE FROM files", [])? as u64;
        let resolutions = self.conn.execute("DELETE FROM resolutions", [])? as u64;
        let roots = self.conn.execute("DELETE FROM roots", [])? as u64;
        Ok((files, roots, resolutions))
    }

    pub fn delete_missing(&mut self) -> Result<(u64, u64), Error> {
        let paths = {
            let mut stmt = self
                .conn
                .prepare("SELECT path FROM files WHERE status = ?1")?;
            let rows = stmt.query_map([STATUS_MISSING], |row| row.get::<_, String>(0))?;
            collect(rows)?
        };
        let resolutions = self.delete_resolutions_mentioning(&paths)?;
        let files = self.delete_files(&paths)?;
        Ok((files, resolutions))
    }

    fn all_resolutions(&self) -> Result<Vec<ResolutionRow>, Error> {
        let mut stmt = self
            .conn
            .prepare("SELECT md5, path_set_hash, paths_json FROM resolutions")?;
        let rows = stmt.query_map([], |row| {
            Ok(ResolutionRow {
                md5: row.get(0)?,
                path_set_hash: row.get(1)?,
                paths_json: row.get(2)?,
            })
        })?;
        collect(rows)
    }

    fn count(&self, sql: &str) -> Result<i64, Error> {
        let n = self.conn.query_row(sql, [], |row| row.get(0))?;
        Ok(n)
    }
}

fn map_cache(row: &rusqlite::Row<'_>) -> rusqlite::Result<(String, CacheEntry)> {
    Ok((
        row.get(0)?,
        CacheEntry {
            md5: row.get(1)?,
            size: row.get::<_, i64>(2)? as u64,
            mtime_ns: row.get(3)?,
        },
    ))
}

fn rows_to_cache<I>(rows: I) -> Result<HashMap<String, CacheEntry>, Error>
where
    I: IntoIterator<Item = rusqlite::Result<(String, CacheEntry)>>,
{
    let mut map = HashMap::new();
    for row in rows {
        let (path, entry) = row?;
        map.insert(path, entry);
    }
    Ok(map)
}

fn map_file(row: &rusqlite::Row<'_>) -> rusqlite::Result<FileRow> {
    Ok(FileRow {
        path: row.get(0)?,
        name: row.get(1)?,
        md5: row.get(2)?,
        size: row.get::<_, i64>(3)? as u64,
        mtime_ns: row.get(4)?,
        status: row.get(5)?,
        root_path: row.get(6)?,
    })
}

fn collect<T, I>(rows: I) -> Result<Vec<T>, Error>
where
    I: IntoIterator<Item = rusqlite::Result<T>>,
{
    let mut out = Vec::new();
    for row in rows {
        out.push(row?);
    }
    Ok(out)
}
