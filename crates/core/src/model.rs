use serde::{Deserialize, Serialize};

pub(crate) const STATUS_OK: i64 = 0;
pub(crate) const STATUS_MISSING: i64 = 1;
pub(crate) const STATUS_UNREADABLE: i64 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum FileStatus {
    Ok,
    Missing,
    Unreadable,
}

impl FileStatus {
    pub(crate) fn from_i64(value: i64) -> Self {
        match value {
            STATUS_MISSING => Self::Missing,
            STATUS_UNREADABLE => Self::Unreadable,
            _ => Self::Ok,
        }
    }

    pub(crate) fn as_i64(self) -> i64 {
        match self {
            Self::Ok => STATUS_OK,
            Self::Missing => STATUS_MISSING,
            Self::Unreadable => STATUS_UNREADABLE,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RootInfo {
    pub path: String,
    pub added_at_ms: i64,
    pub last_scanned_at_ms: Option<i64>,
    pub file_count: i64,
    pub missing_count: i64,
    pub exists: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub md5: String,
    pub size: u64,
    pub mtime_ms: i64,
    pub status: FileStatus,
    pub root_path: String,
    pub hardlink_key: Option<String>,
    pub dirty: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicateGroup {
    pub md5: String,
    pub files: Vec<FileEntry>,
    pub file_count: usize,
    pub total_bytes: u64,
    pub reclaimable_bytes: u64,
    pub hidden_resolved: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DuplicatePage {
    pub total_groups: usize,
    pub hidden_resolved: usize,
    pub actionable_groups: usize,
    pub reclaimable_bytes: u64,
    pub duplicate_files: usize,
    pub offset: usize,
    pub limit: usize,
    pub groups: Vec<DuplicateGroup>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingPage {
    pub total: usize,
    pub offset: usize,
    pub limit: usize,
    pub unreadable_count: usize,
    pub files: Vec<FileEntry>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub file_count: i64,
    pub missing_count: i64,
    pub unreadable_count: i64,
    pub root_count: i64,
    pub resolved_count: i64,
    pub db_path: String,
    pub cpu_count: usize,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanReport {
    pub roots: Vec<String>,
    pub files_seen: u64,
    pub files_hashed: u64,
    pub files_skipped: u64,
    pub files_missing: u64,
    pub bytes_hashed: u64,
    pub warnings: Vec<String>,
    pub warning_count: u64,
    pub elapsed_ms: u64,
    pub cancelled: bool,
}

impl Default for ScanReport {
    fn default() -> Self {
        Self {
            roots: Vec::new(),
            files_seen: 0,
            files_hashed: 0,
            files_skipped: 0,
            files_missing: 0,
            bytes_hashed: 0,
            warnings: Vec::new(),
            warning_count: 0,
            elapsed_ms: 0,
            cancelled: false,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProgressSnapshot {
    pub running: bool,
    pub kind: String,
    pub phase: String,
    pub files_seen: u64,
    pub files_total: u64,
    pub files_hashed: u64,
    pub files_skipped: u64,
    pub files_missing: u64,
    pub bytes_hashed: u64,
    pub current_path: String,
    pub started_ms: u64,
    pub elapsed_ms: u64,
    pub job_id: u64,
    pub cancelled: bool,
    pub error: Option<String>,
    pub last_report: Option<ScanReport>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Bootstrap {
    pub stats: Stats,
    pub roots: Vec<RootInfo>,
    pub progress: ProgressSnapshot,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PathMessage {
    pub path: String,
    pub message: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRootsResponse {
    pub added: Vec<RootInfo>,
    pub errors: Vec<PathMessage>,
    pub notices: Vec<PathMessage>,
    pub roots: Vec<RootInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveRootReport {
    pub path: String,
    pub removed_files: u64,
    pub roots: Vec<RootInfo>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveReport {
    pub md5: String,
    pub keep_all: bool,
    pub kept_path: Option<String>,
    pub trashed: Vec<String>,
    pub removed_records: Vec<String>,
    pub errors: Vec<PathMessage>,
    pub hardlink_notes: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanReport {
    pub removed_files: u64,
    pub removed_roots: u64,
    pub removed_resolutions: u64,
    pub errors: Vec<PathMessage>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgetReport {
    pub removed: u64,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStart {
    pub started: bool,
    pub job_id: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddRootsRequest {
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoveRootRequest {
    pub path: String,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanRequest {
    #[serde(default)]
    pub roots: Option<Vec<String>>,
    #[serde(default)]
    pub force: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RefreshRequest {
    #[serde(default)]
    pub force: Option<bool>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListRequest {
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub limit: Option<usize>,
    #[serde(default)]
    pub query: Option<String>,
    #[serde(default)]
    pub include_resolved: Option<bool>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolveRequest {
    pub md5: String,
    pub keep_all: bool,
    #[serde(default)]
    pub keep_path: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CleanRequest {
    pub mode: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DropRequest {
    pub paths: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ForgetRequest {
    #[serde(default)]
    pub all: Option<bool>,
    #[serde(default)]
    pub md5: Option<String>,
    #[serde(default)]
    pub paths: Option<Vec<String>>,
}
