use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;

use crate::model::{ProgressSnapshot, ScanReport};
use crate::paths::now_ms;

pub struct ProgressState {
    pub running: AtomicBool,
    pub cancelled: AtomicBool,
    pub files_seen: AtomicU64,
    pub files_total: AtomicU64,
    pub files_hashed: AtomicU64,
    pub files_skipped: AtomicU64,
    pub files_missing: AtomicU64,
    pub bytes_hashed: AtomicU64,
    pub started_ms: AtomicU64,
    pub ended_ms: AtomicU64,
    pub job_id: AtomicU64,
    pub kind: Mutex<String>,
    pub phase: Mutex<String>,
    pub current_path: Mutex<String>,
    pub error: Mutex<Option<String>>,
    pub last_report: Mutex<Option<ScanReport>>,
}

impl ProgressState {
    pub fn new() -> Self {
        Self {
            running: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            files_seen: AtomicU64::new(0),
            files_total: AtomicU64::new(0),
            files_hashed: AtomicU64::new(0),
            files_skipped: AtomicU64::new(0),
            files_missing: AtomicU64::new(0),
            bytes_hashed: AtomicU64::new(0),
            started_ms: AtomicU64::new(0),
            ended_ms: AtomicU64::new(0),
            job_id: AtomicU64::new(0),
            kind: Mutex::new("idle".into()),
            phase: Mutex::new("空闲".into()),
            current_path: Mutex::new(String::new()),
            error: Mutex::new(None),
            last_report: Mutex::new(None),
        }
    }

    pub fn reset(&self, kind: &str) {
        self.running.store(true, Ordering::SeqCst);
        self.cancelled.store(false, Ordering::SeqCst);
        self.files_seen.store(0, Ordering::SeqCst);
        self.files_total.store(0, Ordering::SeqCst);
        self.files_hashed.store(0, Ordering::SeqCst);
        self.files_skipped.store(0, Ordering::SeqCst);
        self.files_missing.store(0, Ordering::SeqCst);
        self.bytes_hashed.store(0, Ordering::SeqCst);
        self.started_ms
            .store(now_ms().max(0) as u64, Ordering::SeqCst);
        self.ended_ms.store(0, Ordering::SeqCst);
        self.job_id.fetch_add(1, Ordering::SeqCst);
        *self.lock(&self.kind) = kind.to_string();
        *self.lock(&self.phase) = match kind {
            "refresh" => "正在核对已记录的文件".into(),
            _ => "正在遍历目录".into(),
        };
        self.lock(&self.current_path).clear();
        *self.lock(&self.error) = None;
        *self.lock(&self.last_report) = None;
    }

    pub fn set_phase(&self, phase: &str) {
        *self.lock(&self.phase) = phase.to_string();
    }

    pub fn set_error(&self, message: String) {
        *self.lock(&self.error) = Some(message);
    }

    pub fn set_report(&self, report: ScanReport) {
        *self.lock(&self.last_report) = Some(report);
    }

    pub fn mark_stopped(&self) {
        let now = now_ms().max(0) as u64;
        if self.ended_ms.load(Ordering::SeqCst) == 0 {
            self.ended_ms.store(now, Ordering::SeqCst);
        }
        self.running.store(false, Ordering::SeqCst);
    }

    pub fn job_id(&self) -> u64 {
        self.job_id.load(Ordering::SeqCst)
    }

    pub fn snapshot(&self) -> ProgressSnapshot {
        let started = self.started_ms.load(Ordering::SeqCst);
        let ended = self.ended_ms.load(Ordering::SeqCst);
        let now = now_ms().max(0) as u64;
        let elapsed = if started == 0 {
            0
        } else if ended == 0 {
            now.saturating_sub(started)
        } else {
            ended.saturating_sub(started)
        };
        ProgressSnapshot {
            running: self.running.load(Ordering::SeqCst),
            kind: self.lock(&self.kind).clone(),
            phase: self.lock(&self.phase).clone(),
            files_seen: self.files_seen.load(Ordering::Relaxed),
            files_total: self.files_total.load(Ordering::Relaxed),
            files_hashed: self.files_hashed.load(Ordering::Relaxed),
            files_skipped: self.files_skipped.load(Ordering::Relaxed),
            files_missing: self.files_missing.load(Ordering::Relaxed),
            bytes_hashed: self.bytes_hashed.load(Ordering::Relaxed),
            current_path: self.lock(&self.current_path).clone(),
            started_ms: started,
            elapsed_ms: elapsed,
            job_id: self.job_id(),
            cancelled: self.cancelled.load(Ordering::Relaxed),
            error: self.lock(&self.error).clone(),
            last_report: self.lock(&self.last_report).clone(),
        }
    }

    fn lock<'a, T>(&'a self, mutex: &'a Mutex<T>) -> std::sync::MutexGuard<'a, T> {
        mutex.lock().unwrap_or_else(|err| err.into_inner())
    }
}

impl Default for ProgressState {
    fn default() -> Self {
        Self::new()
    }
}
