use mynote_cli::daemon::{start_daemon_with_plugins_dir, DaemonConfig};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

fn temp_dir(tag: &str) -> PathBuf {
    let id = NEXT_ID.fetch_add(1, Ordering::SeqCst);
    let p = PathBuf::from("/tmp").join(format!("mn-open-{tag}-{}-{id}", std::process::id()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn mynote_open_launches_mynote_desktop_and_rejects_retired_web_flag() {
    let data_dir = temp_dir("switch");
    let home = data_dir.join("home");
    let plugins_dir = data_dir.join("plugins");
    fs::create_dir_all(&home).unwrap();
    fs::create_dir_all(&plugins_dir).unwrap();

    let daemon = start_daemon_with_plugins_dir(
        DaemonConfig {
            data_dir: data_dir.clone(),
            port: 0,
            enable_cloud_sync: false,
        },
        plugins_dir,
    )
    .await
    .expect("start isolated daemon");

    let mynote_bin = env!("CARGO_BIN_EXE_mynote");

    // Create a cross-platform stub launcher recording invocation arguments atomically
    // (write to `.tmp` then rename so the reader never observes a truncated `O_CREAT` file).
    let stamp_file = data_dir.join("launched_args.txt");
    let stamp_tmp = data_dir.join("launched_args.tmp");
    #[cfg(unix)]
    let stub_bin = {
        use std::os::unix::fs::PermissionsExt;
        let p = data_dir.join("fake-mynote-desktop.sh");
        fs::write(
            &p,
            format!(
                "#!/bin/sh\nprintf '%s\\n' \"$@\" > \"{}\" && mv \"{}\" \"{}\"\n",
                stamp_tmp.display(),
                stamp_tmp.display(),
                stamp_file.display()
            ),
        )
        .unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    };
    #[cfg(windows)]
    let stub_bin = {
        let p = data_dir.join("fake-mynote-desktop.cmd");
        fs::write(
            &p,
            format!(
                "@echo %* > \"{}\" && move /Y \"{}\" \"{}\" >NUL\r\n",
                stamp_tmp.display(),
                stamp_tmp.display(),
                stamp_file.display()
            ),
        )
        .unwrap();
        p
    };

    // 1. Default `mynote open --json` reports `mode = "desktop"` when desktop binary is present.
    let out_json = Command::new(mynote_bin)
        .args(["open", "--json"])
        .env("MYNOTE_DATA_DIR", &data_dir)
        .env("MYNOTE_DESKTOP_BIN", &stub_bin)
        .env("MYNOTE_KEYCHAIN", "file")
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        out_json.status.success(),
        "mynote open --json failed: {}",
        String::from_utf8_lossy(&out_json.stderr)
    );
    let parsed: serde_json::Value = serde_json::from_slice(&out_json.stdout).unwrap();
    assert_eq!(parsed["ok"], true);
    assert_eq!(parsed["data"]["status"], "opened");
    assert_eq!(parsed["data"]["mode"], "desktop");
    assert_eq!(parsed["data"]["port"], daemon.port);
    assert!(parsed["data"]["url"].as_str().unwrap().starts_with(&format!(
        "http://localhost:{}/v1/local/auth/exchange?ticket=",
        daemon.port
    )));

    // 2. Default `mynote open` (Human mode) spawns `mynote-desktop --daemon-dir <dir> --activate`.
    let out_human = Command::new(mynote_bin)
        .args(["open"])
        .env("MYNOTE_DATA_DIR", &data_dir)
        .env("MYNOTE_DESKTOP_BIN", &stub_bin)
        .env("MYNOTE_KEYCHAIN", "file")
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        out_human.status.success(),
        "mynote open human failed: {}",
        String::from_utf8_lossy(&out_human.stderr)
    );
    // Wait briefly for detached child script to finish writing and renaming stamp file.
    for _ in 0..200 {
        if fs::read_to_string(&stamp_file).is_ok_and(|s| !s.trim().is_empty()) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    let recorded = fs::read_to_string(&stamp_file).expect("desktop binary stub was spawned");
    assert!(
        recorded.contains("--daemon-dir"),
        "missing --daemon-dir in {recorded:?}"
    );
    assert!(
        recorded.contains(&data_dir.display().to_string()),
        "missing data_dir in {recorded:?}"
    );
    assert!(
        recorded.contains("--activate"),
        "missing --activate in {recorded:?}"
    );

    // 3. Retired `--web` flag MUST be rejected by CLI parser.
    let _ = fs::remove_file(&stamp_file);
    let out_web = Command::new(mynote_bin)
        .args(["open", "--web", "--json"])
        .env("MYNOTE_DATA_DIR", &data_dir)
        .env("MYNOTE_DESKTOP_BIN", &stub_bin)
        .env("MYNOTE_KEYCHAIN", "file")
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(
        !out_web.status.success(),
        "--web must be rejected after retiring desktop web UI"
    );
    assert!(
        !stamp_file.exists(),
        "rejected --web must NEVER spawn desktop binary"
    );

    // 4. When desktop binary is unavailable and MYNOTE_NO_BROWSER is unset, human `mynote open` fails cleanly (no web fallback).
    let missing_bin = data_dir.join("does-not-exist-desktop");
    let out_fb = Command::new(mynote_bin)
        .args(["open"])
        .env("MYNOTE_DATA_DIR", &data_dir)
        .env("MYNOTE_DESKTOP_BIN", &missing_bin)
        .env_remove("MYNOTE_NO_BROWSER")
        .env("MYNOTE_KEYCHAIN", "file")
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert_eq!(
        out_fb.status.code(),
        Some(3),
        "missing mynote-desktop in human mode must return NOT_FOUND (exit 3) without web fallback"
    );
    let stderr_fb = String::from_utf8_lossy(&out_fb.stderr);
    assert!(
        stderr_fb.contains("mynote-desktop binary not found"),
        "expected NOT_FOUND message in stderr: {stderr_fb}"
    );

    // 5. Programmatic `mynote open --json` (which never spawns a UI window) mints a ticket cleanly (`mode = "ticket_only"`).
    let out_ticket = Command::new(mynote_bin)
        .args(["open", "--json"])
        .env("MYNOTE_DATA_DIR", &data_dir)
        .env("MYNOTE_DESKTOP_BIN", &missing_bin)
        .env_remove("MYNOTE_NO_BROWSER")
        .env("MYNOTE_KEYCHAIN", "file")
        .env("HOME", &home)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .unwrap();
    assert!(out_ticket.status.success());
    let parsed_ticket: serde_json::Value = serde_json::from_slice(&out_ticket.stdout).unwrap();
    assert_eq!(parsed_ticket["data"]["mode"], "ticket_only");
    assert!(parsed_ticket["data"]["desktop_bin"].is_null());

    daemon.shutdown();
    let _ = fs::remove_dir_all(&data_dir);
}
