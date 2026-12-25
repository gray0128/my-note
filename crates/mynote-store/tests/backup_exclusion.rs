use mynote_store::credentials::exclude_from_os_backups;

#[cfg(target_os = "macos")]
#[test]
fn exclude_from_os_backups_sets_time_machine_xattr_fast() {
    use std::process::Command;
    use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("mynote_backup_excl_{ts}"));
    std::fs::create_dir_all(&dir).expect("create temp dir");

    let start = Instant::now();
    exclude_from_os_backups(&dir);
    let elapsed = start.elapsed();

    let out = Command::new("/usr/bin/tmutil")
        .arg("isexcluded")
        .arg(&dir)
        .output()
        .expect("run tmutil isexcluded");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(
        elapsed < Duration::from_secs(2),
        "exclude_from_os_backups took {elapsed:?} (expected fast setxattr)"
    );
    assert!(out.status.success(), "tmutil isexcluded failed: {out:?}");
    let stdout = String::from_utf8_lossy(&out.stdout);
    assert!(
        stdout.contains("[Excluded]"),
        "expected [Excluded] from tmutil isexcluded, got: {stdout:?}"
    );
}

#[test]
fn exclude_from_os_backups_is_best_effort_on_missing_path() {
    let missing = std::env::temp_dir().join("mynote_backup_excl_nonexistent_path_check");
    let _ = std::fs::remove_dir_all(&missing);
    exclude_from_os_backups(&missing);
}
