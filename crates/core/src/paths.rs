use std::path::{Path, PathBuf};

use crate::error::Error;

pub fn now_ms() -> i64 {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

pub fn cpu_count() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

pub fn default_db_path() -> PathBuf {
    let base = dirs::data_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("Chongying").join("chongying.db")
}

pub fn expand_tilde(input: &str) -> String {
    if input == "~" {
        return dirs::home_dir()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| input.to_string());
    }
    if let Some(rest) = input.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return format!("{}/{}", home.display(), rest);
        }
    }
    input.to_string()
}

pub fn normalize_dir(input: &str) -> Result<String, Error> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(Error::msg("路径是空的"));
    }
    let expanded = expand_tilde(trimmed);
    let path = PathBuf::from(&expanded);
    let canon = std::fs::canonicalize(&path).map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            Error::msg(format!("{trimmed} 暂不存在"))
        } else {
            Error::msg(format!("无法打开 {trimmed}：{err}"))
        }
    })?;
    if !canon.is_dir() {
        return Err(Error::msg(format!("{} 不是文件夹", canon.display())));
    }
    canon
        .to_str()
        .map(|s| s.to_string())
        .ok_or_else(|| Error::msg("这个路径包含无法用 UTF-8 表示的字符"))
}

/// `path` 是否在 `root` 里面（不含 root 自己）。
pub fn path_under(root: &str, path: &str) -> bool {
    let root = Path::new(root);
    let path = Path::new(path);
    path.starts_with(root) && path != root
}

pub fn dedupe_paths(roots: Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for root in roots {
        if !out.iter().any(|existing: &String| existing == &root) {
            out.push(root);
        }
    }
    out
}

/// 同一轮扫描里，上层目录已经包含下层时，只遍历上层。
pub fn collapse_nested(roots: Vec<String>) -> (Vec<String>, Vec<(String, String)>) {
    let mut sorted = roots;
    sorted.sort_by_key(|path| path.len());
    let mut kept = Vec::new();
    let mut skipped = Vec::new();
    for root in sorted {
        if let Some(parent) = kept.iter().find(|parent: &&String| path_under(parent, &root)) {
            skipped.push((root, (*parent).clone()));
        } else {
            kept.push(root);
        }
    }
    (kept, skipped)
}

pub fn file_name_of(path: &str) -> String {
    Path::new(path)
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("未命名")
        .to_string()
}

pub fn is_app_db(path: &str, db_path: &str) -> bool {
    path == db_path
        || path == format!("{db_path}-wal")
        || path == format!("{db_path}-shm")
}

#[cfg(test)]
mod tests {
    use super::path_under;

    #[test]
    fn prefix_does_not_match_sibling() {
        assert!(path_under("/a", "/a/b"));
        assert!(!path_under("/a", "/a-b"));
        assert!(!path_under("/a", "/a"));
        assert!(path_under("/", "/a"));
        assert!(!path_under("/", "/"));
    }
}
