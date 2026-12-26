use std::fs;
use std::io::ErrorKind;
use tempfile::tempdir;
use yc_desktop::queue::{Change, Kind, Queue};

const FILE: &str = "sync-queue.json";
const FIRST: &str = r#"{"type":"create","entityId":"a","entityType":"sample","id":"first","timestamp":1,"retryCount":0,"data":{"n":1.00},"future":[false,{}]}"#;
const LAST: &str = r#"{"type":"delete","entityId":"a","entityType":"sample","id":"last","timestamp":3,"retryCount":5,"data":null,"extension":"v2"}"#;

fn mixed() -> String {
    format!(" [\r\n {FIRST}, {{\"id\":2}}, {LAST}, false ]\n")
}

#[test]
fn every_duplicate_and_blank_identifier_needs_review_before_replay() {
    let dir = tempdir().unwrap();
    let q = Queue::new(dir.path());
    let duplicate = FIRST.replace("\"a\"", "\"b\"");
    let blank = FIRST.replace("first", "  ");
    let data = format!("[{FIRST},{LAST},{duplicate},{blank}]");
    fs::write(dir.path().join(FILE), &data).unwrap();
    assert!(q.all().is_err());
    assert!(q.pop("first").is_err());
    let plan = q.prepare_recovery().unwrap().unwrap();
    assert_eq!(plan.rejected_positions(), &[0, 2, 3]);
    assert_eq!(plan.retained_count(), 1);
    assert_eq!(fs::read_to_string(plan.backup_path()).unwrap(), data);
    q.apply_reviewed_recovery(&plan).unwrap();
    assert_eq!(
        fs::read_to_string(dir.path().join(FILE)).unwrap(),
        format!("[{LAST}]")
    );
    for invalid in [format!("[{FIRST},{duplicate}]"), format!("[{blank}]")] {
        fs::write(dir.path().join(FILE), &invalid).unwrap();
        assert_eq!(q.peek(Some(1)).unwrap_err().kind(), ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(dir.path().join(FILE)).unwrap(), invalid);
    }
}

#[test]
fn normal_operations_and_restart_cannot_skip_a_gap() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    assert!(q.all().is_err());
    assert!(q.pop("first").is_err());
    assert!(q.mark_failed("first").is_err());
    let change = Change {
        kind: Kind::Update,
        entity_type: "sample".into(),
        entity_id: "a".into(),
        data: None,
    };
    assert!(q.push(change, 4).is_err());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    let plan = q.prepare_recovery().unwrap().unwrap();
    assert_eq!(plan.rejected_positions(), &[1, 3]);
    assert_eq!(plan.retained_count(), 2);
    assert!(Queue::new(dir.path()).peek(Some(1)).is_err());
    assert!(fs::read(&path).unwrap() == mixed().as_bytes());
}

#[test]
fn reviewed_replacement_preserves_order_and_raw_fields() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();
    let old = fs::File::open(&path).unwrap();
    q.apply_reviewed_recovery(&plan).unwrap();
    assert_eq!(old.metadata().unwrap().len(), mixed().len() as u64);
    assert!(fs::read(&path).unwrap() == format!("[{FIRST},{LAST}]").as_bytes());
    let reopened = Queue::new(dir.path());
    let rows = reopened.peek(None).unwrap();
    assert_eq!(rows.len(), 2);
    assert!(rows[0].id == "first" && rows[1].id == "last" && rows[1].failed());
    assert!(reopened.prepare_recovery().unwrap().is_none());
    assert!(reopened.pop("first").unwrap());
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    assert_eq!(reopened.all().unwrap().len(), 1);
    assert!(fs::read(plan.backup_path()).unwrap() == mixed().as_bytes());
}

#[test]
fn repeated_reviews_keep_separate_private_copies() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let first = q.prepare_recovery().unwrap().unwrap();
    let second = q.prepare_recovery().unwrap().unwrap();
    assert_ne!(first.backup_path(), second.backup_path());
    for plan in [first, second] {
        assert!(fs::read(plan.backup_path()).unwrap() == mixed().as_bytes());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = plan.backup_path().metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }
}

#[test]
fn missing_changed_or_exposed_backup_blocks_replacement() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();
    let backup = plan.backup_path();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(backup, fs::Permissions::from_mode(0o644)).unwrap();
        assert_eq!(
            q.apply_reviewed_recovery(&plan).unwrap_err().kind(),
            ErrorKind::PermissionDenied
        );
        fs::set_permissions(backup, fs::Permissions::from_mode(0o600)).unwrap();
    }
    fs::write(backup, b"[]").unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    fs::remove_file(backup).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    assert!(fs::read(&path).unwrap() == mixed().as_bytes());
}

#[test]
fn invalid_top_level_and_unreadable_inputs_are_untouched() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    let q = Queue::new(dir.path());
    assert!(q.prepare_recovery().is_err());
    fs::create_dir(&path).unwrap();
    assert!(q.prepare_recovery().is_err());
    fs::remove_dir(&path).unwrap();
    for input in ["", "null", "{}", "42", "[1,", "[] junk", "\"synthetic\""] {
        fs::write(&path, input).unwrap();
        let err = q.prepare_recovery().err().unwrap();
        assert_eq!(err.kind(), ErrorKind::InvalidData);
        assert!(!err.to_string().contains("synthetic"));
        assert!(fs::read(&path).unwrap() == input.as_bytes());
    }
    let invalid_utf8 = b"[\"\xff\"]";
    fs::write(&path, invalid_utf8).unwrap();
    assert!(q.prepare_recovery().is_err());
    assert!(fs::read(&path).unwrap() == invalid_utf8);
    for clean in [" [ ] ".to_string(), format!(" [ {FIRST} ] ")] {
        fs::write(&path, &clean).unwrap();
        assert!(q.prepare_recovery().unwrap().is_none());
        assert!(fs::read(&path).unwrap() == clean.as_bytes());
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
}

#[test]
fn both_stages_require_the_queue_writer() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    let lock = dir.path().join("sync-queue.lock");
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();
    fs::remove_file(&lock).unwrap();
    fs::create_dir(lock).unwrap();
    assert!(q.prepare_recovery().is_err());
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    assert!(fs::read(&path).unwrap() == mixed().as_bytes());
}

#[test]
fn incompatible_rows_require_review_even_with_string_identifiers() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    let unknown = FIRST.replace("create", "future");
    let bad_count = LAST.replace("\"retryCount\":5", "\"retryCount\":-1");
    let input = format!("[null,{unknown},{bad_count},{LAST}]");
    fs::write(&path, &input).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();
    assert_eq!(plan.rejected_positions(), &[0, 1, 2]);
    assert_eq!(plan.retained_count(), 1);
    let other = tempdir().unwrap();
    fs::write(other.path().join(FILE), &input).unwrap();
    assert!(
        Queue::new(other.path())
            .apply_reviewed_recovery(&plan)
            .is_err()
    );
    // The reviewed location must match even when another path reaches the same file.
    let child = dir.path().join("child");
    fs::create_dir(&child).unwrap();
    assert!(
        Queue::new(&child.join(".."))
            .apply_reviewed_recovery(&plan)
            .is_err()
    );
    fs::write(&path, format!(" {input}")).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    assert!(fs::read(&path).unwrap() == format!(" {input}").as_bytes());
}

#[test]
fn unavailable_queue_or_destination_cannot_consume_a_review() {
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o500)).unwrap();
        // Privileged processes may still create files in a read-only directory.
        if tempfile::NamedTempFile::new_in(dir.path()).is_err() {
            let prepare = q.prepare_recovery();
            let apply = q.apply_reviewed_recovery(&plan);
            assert_eq!(prepare.err().unwrap().kind(), ErrorKind::PermissionDenied);
            assert_eq!(apply.unwrap_err().kind(), ErrorKind::PermissionDenied);
        }
        fs::set_permissions(dir.path(), fs::Permissions::from_mode(0o700)).unwrap();
        assert!(fs::read(&path).unwrap() == mixed().as_bytes());
    }

    fs::remove_file(&path).unwrap();
    assert_eq!(
        q.apply_reviewed_recovery(&plan).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert!(!path.exists());
    assert!(fs::read(plan.backup_path()).unwrap() == mixed().as_bytes());
}

#[cfg(unix)]
#[test]
fn recovery_refuses_a_linked_directory_before_creating_any_files() {
    use std::os::unix::fs::symlink;
    let outside = tempdir().unwrap();
    let parent = tempdir().unwrap();
    let link = parent.path().join("linked");
    let source = outside.path().join(FILE);
    fs::write(&source, mixed()).unwrap();
    symlink(outside.path(), &link).unwrap();
    let queue = Queue::new(&link);
    assert_eq!(
        queue.prepare_recovery().err().unwrap().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read_dir(outside.path()).unwrap().count(), 1);
    let plan = Queue::new(outside.path())
        .prepare_recovery()
        .unwrap()
        .unwrap();
    assert_eq!(
        queue.apply_reviewed_recovery(&plan).unwrap_err().kind(),
        ErrorKind::PermissionDenied
    );
    assert_eq!(fs::read(&source).unwrap(), mixed().as_bytes());
    assert_eq!(fs::read(plan.backup_path()).unwrap(), mixed().as_bytes());
}

#[cfg(unix)]
#[test]
fn identical_replacements_and_linked_copies_invalidate_review() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    let q = Queue::new(dir.path());
    fs::write(&path, mixed()).unwrap();
    let plan = q.prepare_recovery().unwrap().unwrap();
    let original = dir.path().join("original");
    fs::rename(&path, &original).unwrap();
    fs::write(&path, mixed()).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    fs::rename(&original, &path).unwrap();

    let backup = plan.backup_path();
    fs::rename(backup, &original).unwrap();
    fs::copy(&original, backup).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    fs::remove_file(backup).unwrap();
    symlink(&original, backup).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    fs::rename(backup, dir.path().join("link")).unwrap();
    fs::hard_link(&original, backup).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    fs::remove_file(original).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o400)).unwrap();
    assert!(q.apply_reviewed_recovery(&plan).is_err());
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o400);
    assert!(fs::read(path).unwrap() == mixed().as_bytes());
}

#[cfg(unix)]
#[test]
fn directory_and_file_access_errors_leave_both_snapshots_intact() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempdir().unwrap();
    let path = dir.path().join(FILE);
    fs::write(&path, mixed()).unwrap();
    let q = Queue::new(dir.path());
    let plan = q.prepare_recovery().unwrap().unwrap();
    // Search access permits opening known names, but cannot open the directory to sync it.
    for (target, mode, restore) in [(dir.path(), 0o300, 0o700), (path.as_path(), 0o200, 0o600)] {
        fs::set_permissions(target, fs::Permissions::from_mode(mode)).unwrap();
        if fs::File::open(target).is_err() {
            assert!(q.prepare_recovery().is_err());
            assert!(q.apply_reviewed_recovery(&plan).is_err());
        }
        fs::set_permissions(target, fs::Permissions::from_mode(restore)).unwrap();
        assert!(fs::read(&path).unwrap() == mixed().as_bytes());
        assert!(fs::read(plan.backup_path()).unwrap() == mixed().as_bytes());
    }
    q.apply_reviewed_recovery(&plan).unwrap();
    assert_eq!(path.metadata().unwrap().permissions().mode() & 0o777, 0o600);
}
