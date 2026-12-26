use super::{Queue, directory_handle, read_snapshot, save_backup};
use std::fs::{self, File};
use std::io::ErrorKind;
use std::os::{fd::OwnedFd, unix::net::UnixStream};
use tempfile::{NamedTempFile, tempdir};

#[test]
fn replacing_the_queue_while_reading_invalidates_the_snapshot() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("queue");
    fs::write(&path, "original").unwrap();
    let mut file = File::open(&path).unwrap();
    let before = file.metadata().unwrap();
    fs::rename(&path, dir.path().join("previous")).unwrap();
    fs::write(&path, "new").unwrap();
    let error = read_snapshot(&mut file, &path, &before).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(&path).unwrap(), b"new");
}

#[test]
fn a_missing_queue_is_distinct_from_an_empty_queue() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("queue");
    let mut file = File::create_new(&path).unwrap();
    let before = file.metadata().unwrap();
    fs::remove_file(&path).unwrap();
    let error = read_snapshot(&mut file, &path, &before).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::NotFound);
}

#[test]
fn a_failed_read_never_yields_an_empty_snapshot() {
    let dir = tempdir().unwrap();
    let path = dir.path().join("queue");
    fs::write(&path, "original").unwrap();
    let mut file = File::options().write(true).open(&path).unwrap();
    let before = file.metadata().unwrap();
    assert!(read_snapshot(&mut file, &path, &before).is_err());
    assert_eq!(fs::read(&path).unwrap(), b"original");
}

#[test]
fn an_unwritable_backup_is_not_retained_as_a_valid_copy() {
    let dir = tempdir().unwrap();
    let directory = directory_handle(dir.path()).unwrap();
    let path = NamedTempFile::new_in(dir.path()).unwrap().into_temp_path();
    let read_only = File::open(&path).unwrap();
    let copy = NamedTempFile::from_parts(read_only, path);
    assert!(save_backup(copy, &directory, b"original").is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 0);
}

#[test]
fn a_failed_directory_sync_leaves_the_completed_backup_in_place() {
    let dir = tempdir().unwrap();
    let copy = NamedTempFile::new_in(dir.path()).unwrap();
    let path = copy.path().to_owned();
    let (writer, _reader) = UnixStream::pair().unwrap();
    let unsyncable = File::from(OwnedFd::from(writer));
    assert!(save_backup(copy, &unsyncable, b"original").is_err());
    assert_eq!(fs::read(path).unwrap(), b"original");
}

#[test]
fn an_edit_after_staging_prevents_the_final_rename() {
    let dir = tempdir().unwrap();
    let queue = Queue::new(&dir.path().canonicalize().unwrap());
    let path = queue.path();
    fs::write(&path, b"[false]").unwrap();
    let plan = queue.prepare_recovery().unwrap().unwrap();
    let directory = directory_handle(dir.path()).unwrap();
    let staged = queue.stage(&plan.replacement).unwrap();
    fs::write(&path, b"[false,true]").unwrap();
    let error = plan.commit(&path, staged, &directory).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidData);
    assert_eq!(fs::read(path).unwrap(), b"[false,true]");
    assert_eq!(fs::read(plan.backup_path()).unwrap(), b"[false]");
}

#[test]
fn a_lost_staged_file_does_not_consume_the_review() {
    let dir = tempdir().unwrap();
    let queue = Queue::new(&dir.path().canonicalize().unwrap());
    let path = queue.path();
    fs::write(&path, b"[false]").unwrap();
    let plan = queue.prepare_recovery().unwrap().unwrap();
    let directory = directory_handle(dir.path()).unwrap();
    let staged = queue.stage(&plan.replacement).unwrap();
    fs::remove_file(staged.path()).unwrap();
    assert_eq!(
        plan.commit(&path, staged, &directory).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(fs::read(&path).unwrap(), b"[false]");
    queue.apply_reviewed_recovery(&plan).unwrap();
    assert_eq!(fs::read(path).unwrap(), b"[]");
    assert_eq!(fs::read(plan.backup_path()).unwrap(), b"[false]");
}
