use std::cell::{Cell, RefCell};
use std::fs::File;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

use md5::{Digest, Md5};

const BUF_LEN: usize = 1024 * 1024;

thread_local! {
    static SCRATCH: RefCell<Vec<u8>> = RefCell::new(vec![0u8; BUF_LEN]);
    static TICK: Cell<u32> = const { Cell::new(0) };
}

pub fn md5_path_set(md5: &str, paths: &[String]) -> String {
    let mut ordered: Vec<&String> = paths.iter().collect();
    ordered.sort();
    let mut hasher = Md5::new();
    hasher.update(md5.as_bytes());
    hasher.update([0]);
    for path in ordered {
        hasher.update(path.as_bytes());
        hasher.update([0]);
    }
    format!("{:x}", hasher.finalize())
}

pub fn md5_file(
    path: &Path,
    cancel: &AtomicBool,
    bytes: &AtomicU64,
) -> io::Result<String> {
    SCRATCH.with(|cell| {
        let mut buf = cell.borrow_mut();
        if buf.len() != BUF_LEN {
            buf.resize(BUF_LEN, 0);
        }
        hash_with(path, &mut buf, cancel, bytes)
    })
}

fn hash_with(
    path: &Path,
    buf: &mut [u8],
    cancel: &AtomicBool,
    bytes: &AtomicU64,
) -> io::Result<String> {
    let mut file = File::open(path)?;
    advise_sequential(&file);
    let mut hasher = Md5::new();
    loop {
        if cancel.load(Ordering::Relaxed) {
            return Err(io::Error::new(io::ErrorKind::Interrupted, "cancelled"));
        }
        let n = file.read(buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
        bytes.fetch_add(n as u64, Ordering::Relaxed);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

/// 每隔若干个文件才刷新“当前路径”，避免多线程抢同一把锁。
pub fn note_current_path(slot: &std::sync::Mutex<String>, path: &str) {
    TICK.with(|tick| {
        let n = tick.get();
        tick.set(n.wrapping_add(1));
        if n % 24 == 0 {
            if let Ok(mut guard) = slot.lock() {
                *guard = path.to_string();
            }
        }
    });
}

#[cfg(target_os = "linux")]
fn advise_sequential(file: &File) {
    use std::os::fd::AsRawFd;
    unsafe {
        let _ = libc::posix_fadvise(file.as_raw_fd(), 0, 0, libc::POSIX_FADV_SEQUENTIAL);
    }
}

#[cfg(target_os = "macos")]
fn advise_sequential(file: &File) {
    use std::os::fd::AsRawFd;
    unsafe {
        // 告诉内核接下来是顺序读，读完就不必留在缓存里。
        let _ = libc::fcntl(file.as_raw_fd(), libc::F_RDAHEAD, 1);
        let _ = libc::fcntl(file.as_raw_fd(), libc::F_NOCACHE, 1);
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn advise_sequential(_file: &File) {}

pub fn install_thread_pool() {
    let threads = crate::paths::cpu_count();
    let _ = rayon::ThreadPoolBuilder::new()
        .num_threads(threads)
        .thread_name(|index| format!("chongying-hash-{index}"))
        .build_global();
}

#[cfg(test)]
mod tests {
    use super::md5_file;
    use std::sync::atomic::{AtomicBool, AtomicU64};

    #[test]
    fn known_vectors() {
        let dir = tempfile::tempdir().unwrap();
        let cases = [
            ("empty", &b""[..], "d41d8cd98f00b204e9800998ecf8427e"),
            ("abc", b"abc", "900150983cd24fb0d6963f7d28e17f72"),
            ("hello", b"hello", "5d41402abc4b2a76b9719d911017c592"),
        ];
        let cancel = AtomicBool::new(false);
        let bytes = AtomicU64::new(0);
        for (name, data, expect) in cases {
            let path = dir.path().join(name);
            std::fs::write(&path, data).unwrap();
            let got = md5_file(&path, &cancel, &bytes).unwrap();
            assert_eq!(got, expect);
        }
    }
}
