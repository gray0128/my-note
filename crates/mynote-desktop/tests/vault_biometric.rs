use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::base::Root;
use gpui_kit::test::TestWindowExt;
use gpui_kit::{AppContext, Entity, TestAppContext, px, size};
use mynote_core::crypto::RecoveryKeypair;

use mynote_desktop::daemon_workbench::DaemonWorkbenchView;
use mynote_desktop::local_ipc_client;
use mynote_desktop::transport::LocalDaemonClient;
use mynote_desktop::vault_biometric::{
    BiometricAuthError, BiometricAvailability, BiometricBackend, BiometricPassKeyRecord,
    BiometryKind,
};
use mynote_desktop::vault_runtime::VaultRuntime;

const CANARY: &str = "CANARY_BIOMETRIC_VAULT_SECRET_3f9e8d7c6b5a49382716";
const PASSPHRASE_V1: &str = "biometric-vault-passphrase-v1";
const PASSPHRASE_V2: &str = "biometric-vault-passphrase-v2";

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn find_mynote_binary() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("MYNOTE_BIN") {
        let p = PathBuf::from(explicit);
        if p.is_file() {
            return Some(p);
        }
    }
    let root = repo_root();
    let exe = format!("mynote{}", std::env::consts::EXE_SUFFIX);
    for profile in ["debug", "release"] {
        let candidate = root.join("target").join(profile).join(&exe);
        if candidate.is_file() {
            return Some(candidate);
        }
    }
    None
}

struct TempDaemon {
    data_dir: PathBuf,
    log_path: PathBuf,
    child: Option<Child>,
    keep_data_on_drop: bool,
}

impl TempDaemon {
    fn start(bin: &Path, tag: &str) -> Self {
        let unique = format!(
            "mn-bio-{tag}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
                % 1_000_000_000
        );
        let tmp_root = if cfg!(windows) {
            std::env::temp_dir()
        } else {
            PathBuf::from("/tmp")
        };
        let base = tmp_root.join(unique);
        let data_dir = base.join("d");
        let plugins_dir = base.join("p");
        let log_path = base.join("daemon.log");
        fs::create_dir_all(&data_dir).unwrap();
        fs::create_dir_all(&plugins_dir).unwrap();

        let home = data_dir.join("h");
        fs::create_dir_all(&home).unwrap();
        let log_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&log_path)
            .unwrap();
        let log_err = log_file.try_clone().unwrap();

        let child = Command::new(bin)
            .args(["daemon", "--port", "0", "--no-cloud-sync"])
            .env("MYNOTE_DATA_DIR", &data_dir)
            .env("MYNOTE_PLUGINS_DIR", &plugins_dir)
            .env("MYNOTE_KEYCHAIN", "file")
            .env("MYNOTE_DISABLE_CLIP_WATCH", "1")
            .env("HOME", &home)
            .stdout(Stdio::from(log_file))
            .stderr(Stdio::from(log_err))
            .spawn()
            .expect("spawn isolated mynote daemon");

        let deadline = Instant::now() + Duration::from_secs(25);
        while Instant::now() < deadline {
            if local_ipc_client::ping(&data_dir).is_ok() {
                return Self {
                    data_dir,
                    log_path,
                    child: Some(child),
                    keep_data_on_drop: false,
                };
            }
            std::thread::sleep(Duration::from_millis(80));
        }
        let log_tail = fs::read_to_string(&log_path).unwrap_or_default();
        panic!(
            "isolated mynote daemon failed to answer IPC Ping within 25s at {}: {log_tail}",
            data_dir.display()
        );
    }

    fn stop_keeping_data(mut self) -> (PathBuf, PathBuf) {
        self.keep_data_on_drop = true;
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        let sock = local_ipc_client::socket_path_for(&self.data_dir);
        let _ = fs::remove_file(sock);
        (self.data_dir.clone(), self.log_path.clone())
    }
}

impl Drop for TempDaemon {
    fn drop(&mut self) {
        if let Some(mut c) = self.child.take() {
            let _ = c.kill();
            let _ = c.wait();
        }
        if !self.keep_data_on_drop {
            if let Some(parent) = self.data_dir.parent() {
                let _ = fs::remove_dir_all(parent);
            }
        }
    }
}

#[derive(Default)]
struct AuthBarrier {
    entered: bool,
    released: bool,
}

struct MockState {
    availability: BiometricAvailability,
    stored: Option<BiometricPassKeyRecord>,
    next_auth_override: Option<Result<(), BiometricAuthError>>,
    enroll_calls: usize,
    unenroll_calls: usize,
    auth_calls: usize,
    pause_on_auth: bool,
}

struct MockBiometricBackend {
    state: Mutex<MockState>,
    barrier: Mutex<AuthBarrier>,
    cv: Condvar,
}

impl MockBiometricBackend {
    fn new_touch_id() -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(MockState {
                availability: BiometricAvailability {
                    available: true,
                    biometry: BiometryKind::TouchId,
                    unlock_label: "触控 ID 解锁",
                    unavailable_reason: None,
                },
                stored: None,
                next_auth_override: None,
                enroll_calls: 0,
                unenroll_calls: 0,
                auth_calls: 0,
                pause_on_auth: false,
            }),
            barrier: Mutex::new(AuthBarrier::default()),
            cv: Condvar::new(),
        })
    }

    fn stored_record(&self) -> Option<BiometricPassKeyRecord> {
        self.state.lock().unwrap().stored.clone()
    }

    fn enroll_calls(&self) -> usize {
        self.state.lock().unwrap().enroll_calls
    }

    fn unenroll_calls(&self) -> usize {
        self.state.lock().unwrap().unenroll_calls
    }

    fn auth_calls(&self) -> usize {
        self.state.lock().unwrap().auth_calls
    }

    fn set_next_auth_override(&self, res: Option<Result<(), BiometricAuthError>>) {
        self.state.lock().unwrap().next_auth_override = res;
    }

    fn arm_auth_barrier(&self) {
        let mut b = self.barrier.lock().unwrap();
        b.entered = false;
        b.released = false;
        self.state.lock().unwrap().pause_on_auth = true;
    }

    fn wait_until_auth_entered(&self, timeout: Duration) {
        let mut b = self.barrier.lock().unwrap();
        let deadline = Instant::now() + timeout;
        while !b.entered {
            let rem = deadline.saturating_duration_since(Instant::now());
            assert!(!rem.is_zero(), "timed out waiting for biometric auth barrier");
            let (guard, _) = self.cv.wait_timeout(b, rem).unwrap();
            b = guard;
        }
    }

    fn release_auth_barrier(&self) {
        self.state.lock().unwrap().pause_on_auth = false;
        let mut b = self.barrier.lock().unwrap();
        b.released = true;
        self.cv.notify_all();
    }
}

impl BiometricBackend for MockBiometricBackend {
    fn availability(&self) -> BiometricAvailability {
        self.state.lock().unwrap().availability.clone()
    }

    fn is_enrolled(&self, _data_dir: &Path) -> bool {
        self.state.lock().unwrap().stored.is_some()
    }

    fn enroll(
        &self,
        _data_dir: &Path,
        record: &BiometricPassKeyRecord,
    ) -> Result<(), BiometricAuthError> {
        let mut st = self.state.lock().unwrap();
        st.enroll_calls += 1;
        st.stored = Some(record.clone());
        Ok(())
    }

    fn unenroll(&self, _data_dir: &Path) -> Result<(), BiometricAuthError> {
        let mut st = self.state.lock().unwrap();
        st.unenroll_calls += 1;
        st.stored = None;
        Ok(())
    }

    fn authenticate_and_load(
        &self,
        _data_dir: &Path,
        _reason: &str,
    ) -> Result<BiometricPassKeyRecord, BiometricAuthError> {
        let should_pause = {
            let mut st = self.state.lock().unwrap();
            st.auth_calls += 1;
            st.pause_on_auth
        };
        if should_pause {
            let mut b = self.barrier.lock().unwrap();
            b.entered = true;
            self.cv.notify_all();
            while !b.released {
                b = self.cv.wait(b).unwrap();
            }
        }
        let mut st = self.state.lock().unwrap();
        if let Some(ov) = st.next_auth_override.take() {
            ov?;
        }
        st.stored.clone().ok_or(BiometricAuthError::NotEnrolled)
    }
}

fn scan_bytes_for_needle(haystack: &[u8], needle: &str) -> bool {
    let bytes = needle.as_bytes();
    !bytes.is_empty()
        && haystack.len() >= bytes.len()
        && haystack.windows(bytes.len()).any(|w| w == bytes)
}

fn scan_dir_recursively_for_needle(dir: &Path, needle: &str) -> Vec<PathBuf> {
    let mut hits = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return hits;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            hits.extend(scan_dir_recursively_for_needle(&path, needle));
        } else if path.is_file() {
            if let Ok(bytes) = fs::read(&path) {
                if scan_bytes_for_needle(&bytes, needle) {
                    hits.push(path);
                }
            }
        }
    }
    hits
}

fn drain_until<F>(
    cx: &mut TestAppContext,
    handle: gpui_kit::AnyWindowHandle,
    view: &Entity<DaemonWorkbenchView>,
    timeout: Duration,
    label: &str,
    mut pred: F,
) where
    F: FnMut(&DaemonWorkbenchView) -> bool,
{
    let deadline = Instant::now() + timeout;
    loop {
        let done = cx
            .update_window(handle, |_, window, cx| {
                view.update(cx, |this, cx| {
                    this.drain_bg_events(window, cx);
                });
                window.render_frame(cx);
                pred(view.read(cx))
            })
            .unwrap();
        if done {
            return;
        }
        assert!(Instant::now() < deadline, "timed out waiting for: {label}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[gpui_kit::test]
fn gpui_vault_biometric_enroll_unlock_cancel_rekey_race_and_canary_audit(
    cx: &mut TestAppContext,
) {
    let mynote_bin = find_mynote_binary()
        .expect("expected built mynote binary at target/debug/mynote or target/release/mynote");
    let daemon = TempDaemon::start(&mynote_bin, "vault-e2e");

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let (kp, _words) = RecoveryKeypair::from_entropy(&[0x55; 32]).unwrap();
    let (_buf_id, t2_blk_id) = rt.block_on(async {
        let peer = LocalDaemonClient::new(&daemon.data_dir).unwrap();
        peer.authenticate().await.unwrap();
        let boot = peer.bootstrap().await.unwrap();
        let buf_id = boot.buffers[0].id.clone();

        let mut peer_vault = VaultRuntime::new();
        let put_hdr = peer_vault
            .build_init_vault_header(PASSPHRASE_V1, &kp.recovery_pk)
            .unwrap();
        let saved_hdr = peer.put_vault_header(&put_hdr).await.unwrap();
        peer_vault.update_vault_header(saved_hdr);
        peer_vault.unlock_with_passphrase(PASSPHRASE_V1).unwrap();

        let (create_req, _) = peer_vault
            .seal_new_tier2_block(
                &buf_id,
                CANARY,
                "markdown",
                Some("biometric-secret".to_string()),
                None,
                Some("human".to_string()),
            )
            .unwrap();
        let created = peer.create_block(&create_req).await.unwrap();
        (buf_id, created.id)
    });

    let backend = MockBiometricBackend::new_touch_id();
    cx.update(gpui_kit::init);
    let mut created_view: Option<Entity<DaemonWorkbenchView>> = None;
    let handle = cx.open_window(size(px(1160.), px(780.)), |window, cx| {
        let view = cx.new(|cx| {
            DaemonWorkbenchView::new_with_biometric_backend(
                daemon.data_dir.clone(),
                backend.clone(),
                window,
                cx,
            )
        });
        created_view = Some(view.clone());
        Root::new(view, window, cx)
    });
    let view = created_view.expect("DaemonWorkbenchView created");
    let win_handle: gpui_kit::AnyWindowHandle = handle.into();

    // 0. Wait for bootstrap + initial BiometricProbe.
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(6),
        "bootstrap and biometric probe",
        |v| {
            v.connected_port().is_some()
                && v.vault_runtime().has_vault_header()
                && v.sync_engine().block(&t2_blk_id).is_some()
                && v.biometric_availability().available
                && !v.biometric_enrolled()
        },
    );

    // 1. Unlock with passphrase + enroll biometric unlock; verify raw passphrase & canary are absent.
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let gen1 = this
                .unlock_vault_with_passphrase_and_biometric(PASSPHRASE_V1, true, window, cx)
                .unwrap();
            assert_eq!(gen1, 1);
            assert_eq!(
                this.sync_engine().block(&t2_blk_id).unwrap().draft_text,
                CANARY
            );
        });
    })
    .unwrap();

    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "biometric enrollment completed",
        |v| v.biometric_enrolled() && backend.enroll_calls() == 1,
    );

    let enrolled_rec = backend.stored_record().expect("stored pass_key record");
    let encoded_rec = enrolled_rec.encode();
    assert_eq!(encoded_rec.len(), 49);
    assert!(!scan_bytes_for_needle(&*encoded_rec, PASSPHRASE_V1));
    assert!(!scan_bytes_for_needle(&*encoded_rec, CANARY));

    // Lock synchronously; verify zero plaintext in UI/Vault while biometric enrollment stays active.
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let outcome = this.hide_or_lock_atomic(window, cx);
            assert_eq!(outcome.new_generation, 2);
            assert!(this.vault_runtime().is_locked());
            assert!(!this.contains_canary_in_reachable_state(CANARY, cx));
            assert!(this.biometric_enrolled());
        });
    })
    .unwrap();

    // 2. Touch ID unlock succeeds and decrypts the Tier 2 canary block.
    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            assert!(this.trigger_biometric_unlock(cx));
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "biometric unlock",
        |v| {
            !v.vault_runtime().is_locked()
                && v.vault_runtime().generation() == 3
                && v.sync_engine()
                    .block(&t2_blk_id)
                    .is_some_and(|b| b.draft_text == CANARY)
        },
    );
    assert_eq!(backend.auth_calls(), 1);

    // 3. Local passphrase change -> VaultHeaderPutOk automatically rekeys Keychain record.
    let old_salt = enrolled_rec.kdf_salt;
    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            this.change_vault_passphrase(PASSPHRASE_V2, cx).unwrap();
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "local passphrase rekey persisted to keychain",
        |_| {
            backend.enroll_calls() == 2
                && backend
                    .stored_record()
                    .is_some_and(|r| r.kdf_salt != old_salt)
        },
    );

    // Lock and unlock with the rekeyed biometric record.
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.hide_or_lock_atomic(window, cx);
            assert!(this.trigger_biometric_unlock(cx));
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "biometric unlock after local rekey",
        |v| {
            !v.vault_runtime().is_locked()
                && v.sync_engine()
                    .block(&t2_blk_id)
                    .is_some_and(|b| b.draft_text == CANARY)
        },
    );

    // 4. Cancelled Touch ID opens Vault panel with fallback prompt and leaves Vault locked.
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.hide_or_lock_atomic(window, cx);
        });
    })
    .unwrap();
    backend.set_next_auth_override(Some(Err(BiometricAuthError::Cancelled)));
    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            assert!(this.trigger_biometric_unlock(cx));
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "cancelled biometric opens fallback panel",
        |v| v.vault_runtime().is_locked() && v.vault_panel_open() && v.vault_panel_error().is_some(),
    );

    // 5. In-flight biometric auth invalidated by hide_or_lock_atomic (zero post-lock unlock race).
    backend.arm_auth_barrier();
    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            assert!(this.trigger_biometric_unlock(cx));
        });
    })
    .unwrap();
    backend.wait_until_auth_entered(Duration::from_secs(4));

    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.hide_or_lock_atomic(window, cx);
        });
    })
    .unwrap();
    backend.release_auth_barrier();

    let prev_auth_calls = backend.auth_calls();
    std::thread::sleep(Duration::from_millis(120));
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.drain_bg_events(window, cx);
            assert!(
                this.vault_runtime().is_locked(),
                "stale in-flight biometric callback must never unlock after lock"
            );
            assert!(!this.contains_canary_in_reachable_state(CANARY, cx));
        });
    })
    .unwrap();
    assert_eq!(prev_auth_calls, 4);

    // 6. Passphrase changed elsewhere (new kdf_salt) -> stale biometric record auto-unenrolls.
    let mut stale_rec = backend.stored_record().unwrap();
    stale_rec.kdf_salt = [0xEE; 16]; // simulates salt from older passphrase before remote change
    backend.enroll(&daemon.data_dir, &stale_rec).unwrap();
    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            assert!(this.trigger_biometric_unlock(cx));
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "stale kdf_salt auto-unenrolls",
        |v| {
            v.vault_runtime().is_locked()
                && !v.biometric_enrolled()
                && backend.unenroll_calls() >= 1
                && v.vault_panel_open()
                && v.vault_panel_error().is_some()
        },
    );

    // 7. Re-enroll via passphrase fallback, then disable explicitly via disable_biometric_unlock.
    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            this.unlock_vault_with_passphrase_and_biometric(PASSPHRASE_V2, true, window, cx)
                .unwrap();
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "re-enrolled after fallback",
        |v| v.biometric_enrolled(),
    );

    cx.update_window(win_handle, |_, _, cx| {
        view.update(cx, |this, cx| {
            this.disable_biometric_unlock(cx);
        });
    })
    .unwrap();
    drain_until(
        cx,
        win_handle,
        &view,
        Duration::from_secs(4),
        "disabled biometric unlock",
        |v| !v.biometric_enrolled() && backend.stored_record().is_none(),
    );

    cx.update_window(win_handle, |_, window, cx| {
        view.update(cx, |this, cx| {
            let _ = this.hide_or_lock_atomic(window, cx);
            assert!(!this.trigger_biometric_unlock(cx));
            assert!(!this.contains_canary_in_reachable_state(CANARY, cx));
        });
    })
    .unwrap();

    // Stop Daemon cleanly and audit every byte on disk for zero Tier 2 plaintext / passphrase leak.
    let (data_dir, log_path) = daemon.stop_keeping_data();
    assert!(
        scan_dir_recursively_for_needle(&data_dir, CANARY).is_empty(),
        "CANARY leaked to daemon disk files"
    );
    assert!(
        scan_dir_recursively_for_needle(&data_dir, PASSPHRASE_V1).is_empty(),
        "PASSPHRASE_V1 leaked to daemon disk files"
    );
    assert!(
        scan_dir_recursively_for_needle(&data_dir, PASSPHRASE_V2).is_empty(),
        "PASSPHRASE_V2 leaked to daemon disk files"
    );
    let log_bytes = fs::read(&log_path).unwrap_or_default();
    assert!(!scan_bytes_for_needle(&log_bytes, CANARY));
    assert!(!scan_bytes_for_needle(&log_bytes, PASSPHRASE_V1));
    assert!(!scan_bytes_for_needle(&log_bytes, PASSPHRASE_V2));
    if let Some(parent) = data_dir.parent() {
        let _ = fs::remove_dir_all(parent);
    }
}
