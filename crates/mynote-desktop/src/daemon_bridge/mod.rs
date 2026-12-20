//! Dedicated background Tokio transport + Tier 2 WASM / biometric worker bridge for `DaemonWorkbenchView`.

mod commands_aux;
mod commands_notes;
mod messages;
mod quick_excerpt;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use gpui_kit::component::input::InputState;
use gpui_kit::{Entity, Subscription};

use crate::platform_shell::{DaemonAutostartOutcome, ensure_existing_daemon_running};
use crate::sync_engine::ConnectionGen;
use crate::tier2_plugin_host::Tier2PluginWorker;
use crate::transport::{LocalDaemonClient, TransportError};
use crate::vault_biometric::BiometricBackend;
use crate::workbench_panels::VaultPanelState;

pub(crate) use messages::{BgCommand, BgEvent};

pub(super) struct BgCtx<'a> {
    pub(super) data_dir: &'a Path,
    pub(super) client: &'a LocalDaemonClient,
    pub(super) evt_tx: &'a std::sync::mpsc::Sender<BgEvent>,
    pub(super) tier2_worker: &'a Arc<Tier2PluginWorker>,
    pub(super) biometric_backend: &'a Arc<dyn BiometricBackend>,
    pub(super) bg_self_tx: &'a tokio::sync::mpsc::UnboundedSender<BgCommand>,
    pub(super) ws_abort: &'a mut Option<tokio::task::AbortHandle>,
    pub(super) is_zh: bool,
    pub(super) loc: crate::prefs::Locale,
}

pub(crate) struct BgBridge {
    pub(crate) cmd_tx: tokio::sync::mpsc::UnboundedSender<BgCommand>,
    pub(crate) evt_rx: std::sync::mpsc::Receiver<BgEvent>,
    _thread: std::thread::JoinHandle<()>,
    locale: Arc<AtomicU8>,
    pub(crate) vault_panel: VaultPanelState,
    pub(crate) vault_passphrase_input: Entity<InputState>,
    _vault_passphrase_sub: Subscription,
    pub(crate) piclist: crate::piclist::PiclistDesktopState,
}

fn current_locale(flag: &AtomicU8) -> crate::prefs::Locale {
    if flag.load(Ordering::Relaxed) == 1 {
        crate::prefs::Locale::ZhCn
    } else {
        crate::prefs::Locale::En
    }
}

fn pick<'a>(is_zh: bool, zh: &'a str, en: &'a str) -> &'a str {
    if is_zh { zh } else { en }
}

fn extract_upgrade_min(err: &TransportError) -> Option<String> {
    err.api_error().and_then(|b| {
        b.details
            .as_ref()
            .and_then(|d| d.get("min_client_version"))
            .and_then(|v| v.as_str())
            .map(ToOwned::to_owned)
    })
}

fn send_transport_err(
    tx: &std::sync::mpsc::Sender<BgEvent>,
    is_zh: bool,
    zh: &str,
    en: &str,
    err: TransportError,
) {
    if err.is_upgrade_required() {
        let _ = tx.send(BgEvent::UpgradeRequired {
            min_version: extract_upgrade_min(&err),
        });
    }
    let prefix = pick(is_zh, zh, en);
    let detail = match &err {
        TransportError::Api { body, .. } => body.message.clone(),
        _ => err.to_string(),
    };
    let sep = if is_zh { "：" } else { ": " };
    let _ = tx.send(BgEvent::StatusNotice(format!("{prefix}{sep}{detail}")));
}

impl BgBridge {
    pub(crate) fn spawn_with_biometric(
        data_dir: PathBuf,
        biometric_backend: Arc<dyn BiometricBackend>,
        vault_passphrase_input: Entity<InputState>,
        vault_passphrase_sub: Subscription,
    ) -> Self {
        let (cmd_tx, mut cmd_rx) = tokio::sync::mpsc::unbounded_channel::<BgCommand>();
        let bg_self_tx = cmd_tx.clone();
        let (evt_tx, evt_rx) = std::sync::mpsc::channel::<BgEvent>();
        let locale = Arc::new(AtomicU8::new(0));
        let bg_locale = locale.clone();
        let thread = std::thread::Builder::new()
            .name("gpui-daemon-transport".to_string())
            .spawn(move || {
                let rt = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("build daemon transport tokio runtime");

                rt.block_on(async move {
                    let client = match LocalDaemonClient::new(&data_dir) {
                        Ok(c) => c,
                        Err(e) => {
                            let _ = evt_tx.send(BgEvent::ConnectFailed {
                                conn_gen: ConnectionGen(1),
                                message: e.to_string(),
                            });
                            return;
                        }
                    };
                    let tier2_worker = Arc::new(Tier2PluginWorker::spawn());
                    let mut ws_abort: Option<tokio::task::AbortHandle> = None;

                    while let Some(cmd) = cmd_rx.recv().await {
                        let is_zh = bg_locale.load(Ordering::Relaxed) == 1;
                        let loc = current_locale(&bg_locale);
                        match cmd {
                            BgCommand::Shutdown => {
                                if let Some(h) = ws_abort.take() {
                                    h.abort();
                                }
                                break;
                            }
                            other => {
                                let mut ctx = BgCtx {
                                    data_dir: &data_dir,
                                    client: &client,
                                    evt_tx: &evt_tx,
                                    tier2_worker: &tier2_worker,
                                    biometric_backend: &biometric_backend,
                                    bg_self_tx: &bg_self_tx,
                                    ws_abort: &mut ws_abort,
                                    is_zh,
                                    loc,
                                };
                                if let Some(aux) = commands_notes::handle_note_command(other, &mut ctx).await
                                {
                                    commands_aux::handle_aux_command(aux, &ctx).await;
                                }
                            }
                        }
                    }
                });
            })
            .expect("spawn daemon transport thread");

        Self {
            cmd_tx,
            evt_rx,
            _thread: thread,
            locale,
            vault_panel: VaultPanelState::default(),
            vault_passphrase_input,
            _vault_passphrase_sub: vault_passphrase_sub,
            piclist: crate::piclist::PiclistDesktopState::default(),
        }
    }

    pub(crate) fn set_locale(&self, locale: crate::prefs::Locale) {
        self.locale.store(
            match locale {
                crate::prefs::Locale::En => 0,
                crate::prefs::Locale::ZhCn => 1,
            },
            Ordering::Relaxed,
        );
    }

    pub(crate) fn send(&self, cmd: BgCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

impl Drop for BgBridge {
    fn drop(&mut self) {
        let _ = self.cmd_tx.send(BgCommand::Shutdown);
    }
}

async fn connect_and_bootstrap(
    conn_gen: ConnectionGen,
    try_autostart: bool,
    data_dir: &Path,
    client: &LocalDaemonClient,
    evt_tx: &std::sync::mpsc::Sender<BgEvent>,
    ws_abort: &mut Option<tokio::task::AbortHandle>,
    locale: crate::prefs::Locale,
) {
    if let Some(h) = ws_abort.take() {
        h.abort();
    }
    let is_zh = locale == crate::prefs::Locale::ZhCn;
    if try_autostart {
        match ensure_existing_daemon_running(data_dir) {
            DaemonAutostartOutcome::FreshUninitialized => {
                let _ = evt_tx.send(BgEvent::FreshOnboarding { conn_gen });
                return;
            }
            DaemonAutostartOutcome::DaemonBinaryNotFound => {
                let _ = evt_tx.send(BgEvent::ConnectFailed {
                    conn_gen,
                    message: if is_zh {
                        format!(
                            "检测到已有笔记库，但未找到 `mynote` 命令行程序以自动拉起服务。请手动运行 `MYNOTE_DATA_DIR={} mynote daemon`。",
                            data_dir.display()
                        )
                    } else {
                        format!(
                            "Found an existing workspace, but could not find the `mynote` CLI binary to start the local service. Run `MYNOTE_DATA_DIR={} mynote daemon` manually.",
                            data_dir.display()
                        )
                    },
                });
                return;
            }
            DaemonAutostartOutcome::SpawnFailed(msg) => {
                let _ = evt_tx.send(BgEvent::ConnectFailed {
                    conn_gen,
                    message: msg,
                });
                return;
            }
            DaemonAutostartOutcome::AlreadyRunning | DaemonAutostartOutcome::SpawnedAndReady => {}
        }
    }
    match client.authenticate().await {
        Ok(port) => {
            let ws_res = client.connect_ws().await;
            match (ws_res, client.bootstrap().await) {
                (Ok(mut ws_stream), Ok(resp)) => {
                    let _ = evt_tx.send(BgEvent::BootstrapOk { conn_gen, port, resp });
                    let tx_ws = evt_tx.clone();
                    let handle = tokio::spawn(async move {
                        while let Some(item) = LocalDaemonClient::next_ws_frame(&mut ws_stream).await {
                            match item {
                                Ok(frame) => {
                                    if tx_ws.send(BgEvent::WsFrame { conn_gen, frame }).is_err() {
                                        break;
                                    }
                                }
                                Err(err) => {
                                    let _ = tx_ws.send(BgEvent::WsDisconnected {
                                        conn_gen,
                                        reason: err.to_string(),
                                    });
                                    break;
                                }
                            }
                        }
                        let _ = tx_ws.send(BgEvent::WsDisconnected {
                            conn_gen,
                            reason: crate::i18n::t(locale).bridge_local_conn_closed.to_string(),
                        });
                    });
                    *ws_abort = Some(handle.abort_handle());
                }
                (Err(e), _) | (_, Err(e)) => {
                    if e.is_upgrade_required() {
                        let _ = evt_tx.send(BgEvent::UpgradeRequired {
                            min_version: extract_upgrade_min(&e),
                        });
                    }
                    let _ = evt_tx.send(BgEvent::ConnectFailed {
                        conn_gen,
                        message: e.to_string(),
                    });
                }
            }
        }
        Err(err) => {
            if err.is_upgrade_required() {
                let _ = evt_tx.send(BgEvent::UpgradeRequired {
                    min_version: extract_upgrade_min(&err),
                });
            }
            let _ = evt_tx.send(BgEvent::ConnectFailed {
                conn_gen,
                message: err.to_string(),
            });
        }
    }
}
