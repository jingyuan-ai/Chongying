use std::fs;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use chongying_core::{Engine, FileStatus};

struct Scratch {
    _keep: tempfile::TempDir,
    root: PathBuf,
    db: PathBuf,
}

fn scratch() -> Scratch {
    let base = dirs_cache();
    fs::create_dir_all(&base).unwrap();
    let keep = tempfile::TempDir::new_in(&base).unwrap();
    let root = keep.path().join("files");
    fs::create_dir_all(&root).unwrap();
    Scratch {
        db: keep.path().join("test.db"),
        root,
        _keep: keep,
    }
}

fn dirs_cache() -> PathBuf {
    if let Some(home) = std::env::var_os("HOME") {
        return PathBuf::from(home).join(".cache").join("chongying-tests");
    }
    std::env::temp_dir().join("chongying-tests")
}

fn write(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).unwrap();
    }
    fs::write(path, bytes).unwrap();
}

fn engine(scratch: &Scratch) -> Engine {
    Engine::open(&scratch.db).unwrap()
}

#[test]
fn scan_caches_and_lists_only_duplicates() {
    let scratch = scratch();
    let photos = scratch.root.join("photos");
    let downloads = scratch.root.join("downloads");
    write(&photos.join("a.txt"), b"same");
    write(&downloads.join("a-copy.txt"), b"same");
    write(&photos.join("only.txt"), b"unique");
    write(&photos.join("照片.jpg"), "照片".as_bytes());
    write(&downloads.join("照片 (1).jpg"), "照片".as_bytes());
    write(&photos.join("empty-1"), b"");
    write(&downloads.join("empty-2"), b"");

    let engine = engine(&scratch);
    let added = engine
        .add_roots(vec![photos.to_string_lossy().into(), downloads.to_string_lossy().into()])
        .unwrap();
    assert_eq!(added.added.len(), 2, "{:?}", added.errors);

    let first = engine.scan_blocking(vec![], false).unwrap();
    assert!(!first.cancelled);
    assert!(first.files_seen >= 7);
    assert!(first.files_hashed >= 7);

    let page = engine.list_duplicates(0, 50, None, false).unwrap();
    assert!(page.groups.iter().all(|group| group.file_count >= 2));
    assert!(page.actionable_groups >= 3);
    assert!(!page.groups.iter().any(|group| {
        group.files.iter().any(|file| file.name == "only.txt")
    }));
    let photo = page
        .groups
        .iter()
        .find(|group| group.files.iter().any(|file| file.name == "照片.jpg"))
        .expect("unicode duplicate");
    assert_eq!(photo.md5.len(), 32);
    assert!(photo.files.iter().all(|file| file.md5 == photo.md5));

    let second = engine.scan_blocking(vec![], false).unwrap();
    assert_eq!(second.files_hashed, 0);
    assert!(second.files_skipped >= 7);

    let forced = engine.scan_blocking(vec![], true).unwrap();
    assert!(forced.files_hashed >= 7);

    write(&photos.join("a.txt"), b"changed-a");
    let third = engine.scan_blocking(vec![photos.to_string_lossy().into()], false).unwrap();
    assert!(third.files_hashed >= 1);

    drop(engine);
    let reopened = Engine::open(&scratch.db).unwrap();
    let again = reopened.list_duplicates(0, 50, None, false).unwrap();
    assert!(again.total_groups >= 1);
    let stats = reopened.stats().unwrap();
    assert!(stats.file_count >= 7);
    assert!(stats.cpu_count >= 1);
}

#[test]
fn keep_one_moves_the_rest_and_keeps_a_bystander() {
    let scratch = scratch();
    let dir = scratch.root.join("dup");
    let keep = dir.join("keep.txt");
    let drop = dir.join("drop.txt");
    let other = dir.join("other.txt");
    write(&keep, b"twin");
    write(&drop, b"twin");
    write(&other, b"solo");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();

    let report = engine
        .resolve("unused", false, Some(keep.to_str().unwrap()))
        .expect_err("unknown md5");
    assert!(report.to_string().contains("不是重复"));

    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    let group = page
        .groups
        .iter()
        .find(|group| group.files.iter().any(|file| file.name == "keep.txt"))
        .unwrap();
    let resolved = engine
        .resolve(&group.md5, false, Some(keep.to_str().unwrap()))
        .unwrap();
    assert!(resolved.errors.is_empty(), "{:?}", resolved.errors);
    assert!(resolved.trashed.iter().any(|path| path.ends_with("drop.txt")));
    assert!(keep.exists());
    assert!(!drop.exists());
    assert!(other.exists());

    let after = engine.list_duplicates(0, 10, None, false).unwrap();
    assert!(!after.groups.iter().any(|group| {
        group.files.iter().any(|file| file.name == "keep.txt")
    }));
}

#[test]
fn keep_all_hides_until_a_new_copy_appears() {
    let scratch = scratch();
    let dir = scratch.root.join("all");
    let a = dir.join("a.txt");
    let b = dir.join("b.txt");
    write(&a, b"both");
    write(&b, b"both");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    let md5 = page.groups[0].md5.clone();
    engine.resolve(&md5, true, None).unwrap();
    let hidden = engine.list_duplicates(0, 10, None, false).unwrap();
    assert_eq!(hidden.actionable_groups, 0);
    assert_eq!(hidden.hidden_resolved, 1);
    let shown = engine.list_duplicates(0, 10, None, true).unwrap();
    assert!(shown.groups.iter().any(|group| group.hidden_resolved));

    write(&dir.join("c.txt"), b"both");
    engine.scan_blocking(vec![], false).unwrap();
    let again = engine.list_duplicates(0, 10, None, false).unwrap();
    assert!(again.actionable_groups >= 1);

    let forgotten = engine.forget(true, None, None).unwrap();
    assert!(forgotten.removed >= 1);
}

#[test]
fn missing_paths_are_marked_and_can_be_cleaned() {
    let scratch = scratch();
    let dir = scratch.root.join("gone");
    let file = dir.join("note.txt");
    write(&file, b"note");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    fs::remove_file(&file).unwrap();

    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    assert_eq!(page.total_groups, 0);

    let missing = engine.list_missing(0, 20, None).unwrap();
    assert_eq!(missing.total, 1);
    assert_eq!(missing.files[0].status, FileStatus::Missing);
    assert_eq!(missing.files[0].name, "note.txt");

    let cleaned = engine.clean("missing").unwrap();
    assert_eq!(cleaned.removed_files, 1);
    let after = engine.list_missing(0, 20, None).unwrap();
    assert_eq!(after.total, 0);

    let refused = engine.drop_records(vec!["/definitely/missing".into()]).unwrap();
    assert_eq!(refused.removed_files, 0);
}

#[test]
fn refresh_marks_a_deleted_duplicate_without_rehashing_the_rest() {
    let scratch = scratch();
    let dir = scratch.root.join("refresh");
    let a = dir.join("a.txt");
    let b = dir.join("b.txt");
    write(&a, b"pair");
    write(&b, b"pair");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    fs::remove_file(&b).unwrap();
    let report = engine.refresh_blocking(false).unwrap();
    assert!(report.files_missing >= 1);
    assert_eq!(report.files_hashed, 0);
    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    let group = &page.groups[0];
    assert!(group.files.iter().any(|file| file.status == FileStatus::Missing));
    assert!(group.files.iter().any(|file| file.status == FileStatus::Ok));
}

#[test]
fn remove_root_drops_records_but_leaves_files() {
    let scratch = scratch();
    let parent = scratch.root.join("parent");
    let child = parent.join("child");
    let file = child.join("x.txt");
    write(&file, b"x");
    let engine = engine(&scratch);
    engine
        .add_roots(vec![
            parent.to_string_lossy().into(),
            child.to_string_lossy().into(),
        ])
        .unwrap();
    let report = engine.scan_blocking(vec![], false).unwrap();
    assert!(report.warnings.iter().any(|warning| warning.contains("不再单独遍历")));
    assert_eq!(engine.stats().unwrap().file_count, 1);

    let removed_child = engine.remove_root(child.to_str().unwrap()).unwrap();
    assert_eq!(removed_child.removed_files, 0);
    assert!(file.exists());
    assert_eq!(engine.stats().unwrap().file_count, 1);

    let removed_parent = engine.remove_root(parent.to_str().unwrap()).unwrap();
    assert_eq!(removed_parent.removed_files, 1);
    assert!(file.exists());
    assert_eq!(engine.stats().unwrap().file_count, 0);
}

#[test]
fn symlinks_are_not_followed_and_hardlinks_share_a_key() {
    let scratch = scratch();
    let dir = scratch.root.join("links");
    let real = dir.join("real");
    fs::create_dir_all(&real).unwrap();
    let file = real.join("a.txt");
    write(&file, b"linked");
    std::os::unix::fs::symlink(&real, dir.join("alias")).unwrap();
    std::os::unix::fs::symlink(&file, dir.join("file-link")).unwrap();
    fs::hard_link(&file, dir.join("hard.txt")).unwrap();

    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    let stats = engine.stats().unwrap();
    assert_eq!(stats.file_count, 2);

    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    assert_eq!(page.groups.len(), 1);
    let keys: Vec<_> = page.groups[0]
        .files
        .iter()
        .filter_map(|file| file.hardlink_key.clone())
        .collect();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0], keys[1]);
}

#[test]
fn deleted_root_is_reported_as_missing() {
    let scratch = scratch();
    let dir = scratch.root.join("temp-root");
    write(&dir.join("a.txt"), b"a");
    write(&dir.join("b.txt"), b"a");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    fs::remove_dir_all(&dir).unwrap();
    let report = engine.scan_blocking(vec![], false).unwrap();
    assert!(report.warnings.iter().any(|warning| warning.contains("暂不存在")));
    let roots = engine.bootstrap().unwrap().roots;
    assert!(!roots[0].exists);
    let missing = engine.list_missing(0, 10, Some("a.txt".into())).unwrap();
    assert_eq!(missing.total, 1);
}

#[test]
fn cancel_with_no_job_does_not_wipe_records() {
    let scratch = scratch();
    let dir = scratch.root.join("cancel");
    write(&dir.join("a.txt"), b"same");
    write(&dir.join("b.txt"), b"same");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    engine.cancel();
    let report = engine.scan_blocking(vec![], false).unwrap();
    assert!(!report.cancelled);
    assert_eq!(report.files_hashed, 0);
    assert_eq!(engine.stats().unwrap().file_count, 2);
}

#[test]
fn background_scan_finishes() {
    let scratch = scratch();
    let dir = scratch.root.join("bg");
    write(&dir.join("a.txt"), b"bg");
    write(&dir.join("b.txt"), b"bg");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    let started = engine.start_scan(vec![], false).unwrap();
    assert!(started.started);
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let progress = engine.progress();
        if !progress.running && progress.job_id == started.job_id {
            assert_eq!(progress.phase, "完成");
            break;
        }
        if Instant::now() > deadline {
            panic!("扫描没有结束: {progress:?}");
        }
        thread::sleep(Duration::from_millis(20));
    }
    let page = engine.list_duplicates(0, 10, None, false).unwrap();
    assert_eq!(page.actionable_groups, 1);
}

#[test]
fn clean_all_resets_the_database() {
    let scratch = scratch();
    let dir = scratch.root.join("wipe");
    write(&dir.join("a.txt"), b"a");
    let engine = engine(&scratch);
    engine.add_roots(vec![dir.to_string_lossy().into()]).unwrap();
    engine.scan_blocking(vec![], false).unwrap();
    let report = engine.clean("all").unwrap();
    assert!(report.removed_files >= 1);
    assert_eq!(engine.stats().unwrap().file_count, 0);
    assert_eq!(engine.stats().unwrap().root_count, 0);
    assert!(dir.join("a.txt").exists());
}
