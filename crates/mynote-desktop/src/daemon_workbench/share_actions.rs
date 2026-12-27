//! GPUI workbench handlers for ShareBlock & SharesManager modals with client-RAM sealing (`SEC-03`).

use super::*;
use crate::protocol::{
    CreateShareClientRequest, ShareSyncContextDto, ShareTargetConfigDto, SyncShareClientRequest,
    UpsertShareTargetRequest,
};
use crate::workbench_overlays::ShareBlockActions;
use crate::workbench_panels::{SharesManagerActions, SharesManagerTab};
use mynote_core::ids::MonotonicUlidGen;
use mynote_core::share::{
    CompileShareInput, ShareProtectionMode, ShareThemePreset, compile_share_bundle, decode_fragment_key_b64u,
    format_share_url,
};
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

impl DaemonWorkbenchView {
    pub(super) fn init_share_inputs(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_zh = self.prefs.locale == Locale::ZhCn;
        let st = &mut self.drawers.shares_panel;
        st.locale = self.prefs.locale;
        st.password_input = Some(cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(if is_zh {
                "输入访问密码"
            } else {
                "Enter password"
            })
        }));
        st.resync_pwd_input = Some(cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(if is_zh {
                "输入原分享密码以重新加密同步"
            } else {
                "Enter password to re-seal & sync"
            })
        }));
        st.cf_label_input = Some(cx.new(|cx| {
            InputState::new(window, cx).placeholder(if is_zh {
                "例如：个人 Cloudflare 分享"
            } else {
                "e.g. Personal Cloudflare"
            })
        }));
        st.cf_endpoint_input =
            Some(cx.new(|cx| InputState::new(window, cx).placeholder("https://share.example.com")));
        st.cf_token_input = Some(cx.new(|cx| {
            InputState::new(window, cx).masked(true).placeholder(if is_zh {
                "首次保存必填；已存时留空可保留"
            } else {
                "Required on first save; leave blank to keep existing"
            })
        }));
        st.cf_import_code_input = Some(cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder("mynote-share-cfg:v1:...")
        }));
    }

    pub(super) fn clear_sensitive_share_state_on_vault_lock(&mut self, cx: &mut Context<Self>) {
        self.drawers.shares_panel.zeroize_transient_url();
        if let ActiveModal::ShareBlock { ref block_id } = self.overlays.active_modal {
            let is_locked_blk = self.sync.block(block_id).is_some_and(|e| e.is_locked());
            if is_locked_blk {
                self.overlays.active_modal = ActiveModal::None;
            }
        }
        cx.notify();
    }

    pub(super) fn open_share_block_modal(&mut self, block_id: String, cx: &mut Context<Self>) {
        let is_locked_blk = self.sync.block(&block_id).is_some_and(|e| e.is_locked());
        if is_locked_blk && self.vault.is_locked() {
            self.conn.status_note = SharedString::from(if self.prefs.locale == Locale::ZhCn {
                "请先解锁保险库后再加密分享此内容块"
            } else {
                "Unlock the Vault first to seal this block for encrypted sharing"
            });
            self.overlays.active_modal = ActiveModal::VaultDialog;
            cx.notify();
            return;
        }
        let st = &mut self.drawers.shares_panel;
        st.zeroize_transient_url();
        st.error_message = None;
        st.status_message = None;
        st.locale = self.prefs.locale;
        if is_locked_blk && st.create_mode == ShareProtectionMode::Public {
            st.create_mode = ShareProtectionMode::SecretLink;
        }
        self.overlays.active_modal = ActiveModal::ShareBlock { block_id };
        self.bridge.send(BgCommand::LoadShares);
        cx.notify();
    }

    pub(super) fn open_shares_manager_modal(&mut self, tab: SharesManagerTab, cx: &mut Context<Self>) {
        let st = &mut self.drawers.shares_panel;
        st.locale = self.prefs.locale;
        st.tab = tab;
        st.destroy_all_armed = false;
        st.resync_password_share_id = None;
        st.error_message = None;
        st.status_message = None;
        st.loading = true;
        self.overlays.active_modal = ActiveModal::SharesManager;
        self.bridge.send(BgCommand::LoadShares);
        self.bridge.send(BgCommand::RefreshShares);
        cx.notify();
    }

    pub(super) fn submit_create_share(
        &mut self,
        block_id: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_zh = self.prefs.locale == Locale::ZhCn;
        let Some(entry) = self.sync.block(&block_id) else {
            self.drawers.shares_panel.error_message = Some("Block not found".to_string());
            cx.notify();
            return;
        };
        let is_tier2 = entry.is_locked();
        if is_tier2 && !self.drawers.shares_panel.vault_export_confirmed {
            self.drawers.shares_panel.error_message = Some(
                if is_zh {
                    "请先确认保险库碎纸边界提示"
                } else {
                    "Confirm the Vault shred-boundary notice first"
                }
                .to_string(),
            );
            cx.notify();
            return;
        }
        let mode = if is_tier2 && self.drawers.shares_panel.create_mode == ShareProtectionMode::Public {
            ShareProtectionMode::SecretLink
        } else {
            self.drawers.shares_panel.create_mode
        };
        let password_z = if mode == ShareProtectionMode::Password {
            let raw = self
                .drawers
                .shares_panel
                .password_input
                .as_ref()
                .map(|i| i.read(cx).value().to_string())
                .unwrap_or_default();
            if raw.trim().is_empty() {
                self.drawers.shares_panel.error_message = Some(
                    if is_zh {
                        "密码双重加密模式需要输入非空密码"
                    } else {
                        "Enter a non-empty password"
                    }
                    .to_string(),
                );
                cx.notify();
                return;
            }
            Some(Zeroizing::new(raw))
        } else {
            None
        };

        let content_z = Zeroizing::new(entry.draft_text.clone());
        let lang = entry.confirmed.lang.clone();
        let buffer_id = entry.confirmed.buffer_id.clone();
        let ttl = self.drawers.shares_panel.create_ttl;
        let storage_backend = self.drawers.shares_panel.create_storage_backend;
        let target_profile_id = self.drawers.shares_panel.create_target_profile_id.clone();

        let now = now_ms();
        let expires_at_ms = ttl.expires_at_ms(now);
        let mut master_key = [0u8; 32];
        let mut kdf_salt = [0u8; 16];
        let mut iv = [0u8; 12];
        let mut rand_80 = [0u8; 10];
        if getrandom::fill(&mut master_key).is_err()
            || getrandom::fill(&mut kdf_salt).is_err()
            || getrandom::fill(&mut iv).is_err()
            || getrandom::fill(&mut rand_80).is_err()
        {
            self.drawers.shares_panel.error_message = Some("CSPRNG failure".to_string());
            cx.notify();
            return;
        }
        let mut ulid_gen = MonotonicUlidGen::default();
        let share_id = ulid_gen.next(now.max(0) as u64, rand_80).to_string();
        let theme = match (self.prefs.palette, self.prefs.theme) {
            (ThemePalette::EditorialWarm, ThemePreference::Dark) => ShareThemePreset::WarmDark,
            (ThemePalette::EditorialWarm, ThemePreference::Light) => ShareThemePreset::WarmLight,
            (ThemePalette::QuartzCool, ThemePreference::Dark) => ShareThemePreset::QuartzDark,
            (ThemePalette::QuartzCool, ThemePreference::Light) => ShareThemePreset::QuartzLight,
            _ => ShareThemePreset::Auto,
        };

        let compiled = match compile_share_bundle(&CompileShareInput {
            share_id: &share_id,
            content: &content_z,
            lang: &lang,
            mode,
            password: password_z.as_deref().map(String::as_str),
            theme,
            revision: 1,
            created_at_ms: now,
            expires_at_ms,
            max_views: None,
            master_key,
            kdf_salt,
            iv,
        }) {
            Ok(c) => c,
            Err(e) => {
                self.drawers.shares_panel.error_message = Some(e.message().to_string());
                cx.notify();
                return;
            }
        };

        let safe_title = if is_tier2 {
            if is_zh {
                "加密保险库块".to_string()
            } else {
                "Encrypted Vault block".to_string()
            }
        } else {
            compiled.title_preview
        };

        if let Some(ref inp) = self.drawers.shares_panel.password_input {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }

        self.drawers.shares_panel.busy = true;
        self.drawers.shares_panel.error_message = None;
        let master_key_b64u_for_keyring = compiled
            .url_fragment_key_b64u
            .as_ref()
            .map(|z| z.as_str().to_string());
        self.bridge.send(BgCommand::CreateShareSealed {
            request: Box::new(CreateShareClientRequest {
                block_id,
                buffer_id,
                lang,
                title_preview: safe_title,
                mode: mode.as_str().to_string(),
                ttl: ttl.as_str().to_string(),
                expires_at_ms,
                max_views: None,
                target_profile_id,
                storage_backend: storage_backend.api_value().map(str::to_string),
                theme: theme.as_str().to_string(),
                share_id: compiled.share_id,
                gateway_bundle: compiled.gateway_bundle,
                content_sha256: compiled.content_sha256_hex,
                master_key_b64u: master_key_b64u_for_keyring,
            }),
            fragment_key_b64u: compiled.url_fragment_key_b64u,
            is_tier2,
        });
        cx.notify();
    }

    fn complete_resync_with_context(
        &mut self,
        ctx_dto: ShareSyncContextDto,
        password: Option<Zeroizing<String>>,
        cx: &mut Context<Self>,
    ) {
        let is_zh = self.prefs.locale == Locale::ZhCn;
        let share = ctx_dto.share;
        let Some(entry) = self.sync.block(&share.block_id) else {
            // Fallback: let Daemon sync if block isn't loaded into the active desktop buffer.
            self.bridge.send(BgCommand::SyncShareDaemon {
                share_id: share.share_id,
                password,
            });
            return;
        };
        if entry.is_locked() && self.vault.is_locked() {
            self.drawers.shares_panel.busy = false;
            self.drawers.shares_panel.error_message = Some(
                if is_zh {
                    "请先解锁保险库后再同步加密块"
                } else {
                    "Unlock the Vault first to re-sync this encrypted block"
                }
                .to_string(),
            );
            cx.notify();
            return;
        }
        let master_key = if share.protection_mode == ShareProtectionMode::Public {
            [0u8; 32]
        } else {
            let Some(mk_b64) = ctx_dto.master_key_b64u.as_deref() else {
                self.drawers.shares_panel.busy = false;
                self.drawers.shares_panel.error_message = Some(
                    if is_zh {
                        "系统钥匙串中缺少原分享密钥，无法覆盖同步"
                    } else {
                        "Original share master key missing from OS Keyring"
                    }
                    .to_string(),
                );
                cx.notify();
                return;
            };
            match decode_fragment_key_b64u(mk_b64) {
                Ok(k) => *k,
                Err(e) => {
                    self.drawers.shares_panel.busy = false;
                    self.drawers.shares_panel.error_message = Some(e.message().to_string());
                    cx.notify();
                    return;
                }
            }
        };
        let mut kdf_salt = [0u8; 16];
        let mut iv = [0u8; 12];
        if getrandom::fill(&mut kdf_salt).is_err() || getrandom::fill(&mut iv).is_err() {
            self.drawers.shares_panel.busy = false;
            self.drawers.shares_panel.error_message = Some("CSPRNG failure".to_string());
            cx.notify();
            return;
        }
        let content_z = Zeroizing::new(entry.draft_text.clone());
        let theme = ShareThemePreset::parse(&share.theme).unwrap_or(ShareThemePreset::Auto);
        let next_rev = share.revision.saturating_add(1);
        let compiled = match compile_share_bundle(&CompileShareInput {
            share_id: &share.share_id,
            content: &content_z,
            lang: &entry.confirmed.lang,
            mode: share.protection_mode,
            password: password.as_deref().map(String::as_str),
            theme,
            revision: next_rev,
            created_at_ms: share.created_at_ms,
            expires_at_ms: share.expires_at_ms,
            max_views: share.max_views,
            master_key,
            kdf_salt,
            iv,
        }) {
            Ok(c) => c,
            Err(e) => {
                self.drawers.shares_panel.busy = false;
                self.drawers.shares_panel.error_message = Some(e.message().to_string());
                cx.notify();
                return;
            }
        };
        let safe_title = if entry.is_locked() {
            share.title_preview
        } else {
            compiled.title_preview
        };
        self.bridge.send(BgCommand::SyncShareSealed {
            share_id: share.share_id,
            request: Box::new(SyncShareClientRequest {
                title_preview: safe_title,
                storage_backend: (!share.storage_backend.is_empty()).then_some(share.storage_backend),
                expires_at_ms: share.expires_at_ms,
                gateway_bundle: compiled.gateway_bundle,
                content_sha256: compiled.content_sha256_hex,
            }),
        });
    }

    pub(super) fn submit_save_share_target(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let st = &self.drawers.shares_panel;
        let read = |opt: &Option<Entity<InputState>>| -> String {
            opt.as_ref()
                .map(|e| e.read(cx).value().trim().to_string())
                .unwrap_or_default()
        };
        let label = read(&st.cf_label_input);
        let endpoint = read(&st.cf_endpoint_input);
        let token = read(&st.cf_token_input);
        let storage_backend = st.target_storage_backend;
        let is_zh = self.prefs.locale == Locale::ZhCn;

        if endpoint.is_empty() {
            self.drawers.shares_panel.error_message = Some(
                if is_zh {
                    "请输入 Cloudflare Worker Endpoint URL"
                } else {
                    "Enter your Cloudflare Worker endpoint URL"
                }
                .to_string(),
            );
            cx.notify();
            return;
        }
        let profile_id = "cf-default".to_string();
        let existing_has_token = self
            .drawers
            .shares_panel
            .targets
            .iter()
            .any(|t| t.profile_id == profile_id && t.has_publish_token);
        if token.is_empty() && !existing_has_token {
            self.drawers.shares_panel.error_message = Some(
                if is_zh {
                    "首次保存必须填写 Publish Token（不会自动生成，请粘贴部署 cloud-share 时的 SHARE_PUBLISH_TOKEN 或导入配置码）"
                } else {
                    "Publish Token is required on first save (paste your SHARE_PUBLISH_TOKEN or import a setup code)"
                }
                .to_string(),
            );
            cx.notify();
            return;
        }
        let req = UpsertShareTargetRequest {
            label: if label.is_empty() {
                "Cloudflare Share".to_string()
            } else {
                label
            },
            config: ShareTargetConfigDto {
                endpoint,
                storage_backend,
            },
            is_default: true,
            api_token: (!token.is_empty()).then_some(token),
        };
        if let Some(ref inp) = self.drawers.shares_panel.cf_token_input {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.bridge.send(BgCommand::SaveShareTarget {
            profile_id,
            request: req,
        });
        cx.notify();
    }

    pub(super) fn submit_import_share_setup_code(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let is_zh = self.prefs.locale == Locale::ZhCn;
        let raw = self
            .drawers
            .shares_panel
            .cf_import_code_input
            .as_ref()
            .map(|e| e.read(cx).value().trim().to_string())
            .unwrap_or_default();
        if raw.is_empty() {
            self.drawers.shares_panel.error_message = Some(
                if is_zh {
                    "请先粘贴 mynote-share-cfg:v1:... 配置码"
                } else {
                    "Paste a mynote-share-cfg:v1:... setup code first"
                }
                .to_string(),
            );
            cx.notify();
            return;
        }
        if let Some(ref inp) = self.drawers.shares_panel.cf_import_code_input {
            inp.update(cx, |s, cx| s.set_value("", window, cx));
        }
        self.drawers.shares_panel.error_message = None;
        self.drawers.shares_panel.busy = true;
        self.bridge.send(BgCommand::ImportShareTargetCode {
            setup_code: Zeroizing::new(raw),
        });
        cx.notify();
    }

    pub(super) fn handle_share_bg_event(
        &mut self,
        event: BgEvent,
        cx: &mut Context<Self>,
    ) -> Option<BgEvent> {
        match event {
            BgEvent::SharesLoaded {
                snapshot,
                sync_enabled,
            } => {
                self.drawers.shares_panel.apply_snapshot(snapshot);
                self.drawers.shares_panel.sync_enabled = sync_enabled;
                cx.notify();
                None
            }
            BgEvent::ShareCreated {
                receipt,
                fragment_key_b64u,
                is_tier2,
            } => {
                self.drawers.shares_panel.busy = false;
                let full_url = format_share_url(
                    &receipt.share.public_url,
                    fragment_key_b64u.as_deref().map(String::as_str),
                );
                cx.write_to_clipboard(ClipboardItem::new_string(full_url.as_str().to_string()));
                self.drawers.shares_panel.just_created_full_url = Some(full_url);
                self.drawers.shares_panel.just_created_is_tier2 = is_tier2;
                self.bridge.send(BgCommand::LoadShares);
                cx.notify();
                None
            }
            BgEvent::ShareSyncContextLoaded { context, password } => {
                self.complete_resync_with_context(context, password, cx);
                None
            }
            BgEvent::ShareActiveUrlReady { full_url } => {
                cx.write_to_clipboard(ClipboardItem::new_string(full_url.as_str().to_string()));
                self.drawers.shares_panel.status_message = Some(
                    if self.prefs.locale == Locale::ZhCn {
                        "已复制完整分享链接"
                    } else {
                        "Copied full share link"
                    }
                    .to_string(),
                );
                cx.notify();
                None
            }
            BgEvent::ShareSetupCodeReady { code } => {
                cx.write_to_clipboard(ClipboardItem::new_string(code.as_str().to_string()));
                self.drawers.shares_panel.status_message = Some(
                    if self.prefs.locale == Locale::ZhCn {
                        "已复制分享配置码（含 Publish Token，请妥善保管）"
                    } else {
                        "Copied setup code (contains Publish Token — handle securely)"
                    }
                    .to_string(),
                );
                cx.notify();
                None
            }
            BgEvent::ShareActionErr { message } => {
                self.drawers.shares_panel.busy = false;
                self.drawers.shares_panel.destroy_all_armed = false;
                self.drawers.shares_panel.error_message = Some(message);
                cx.notify();
                None
            }
            BgEvent::ShareStatusMsg { message } => {
                self.drawers.shares_panel.busy = false;
                self.drawers.shares_panel.destroy_all_armed = false;
                self.drawers.shares_panel.resync_password_share_id = None;
                self.drawers.shares_panel.status_message = Some(message);
                self.drawers.shares_panel.error_message = None;
                self.bridge.send(BgCommand::LoadShares);
                cx.notify();
                None
            }
            other => Some(other),
        }
    }

    pub(super) fn build_share_block_actions(
        &self,
        block_id: String,
        cx: &mut Context<Self>,
    ) -> ShareBlockActions {
        let e_close = cx.entity().clone();
        let e_mode = cx.entity().clone();
        let e_ttl = cx.entity().clone();
        let e_storage = cx.entity().clone();
        let e_tgt = cx.entity().clone();
        let e_vc = cx.entity().clone();
        let e_open_cf = cx.entity().clone();
        let e_sub = cx.entity().clone();
        let e_copy = cx.entity().clone();
        ShareBlockActions {
            on_close: Some(Rc::new(move |win, cx| {
                e_close.update(cx, |this, cx| {
                    this.drawers.shares_panel.zeroize_transient_url();
                    this.overlays.active_modal = ActiveModal::None;
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
            on_set_mode: Some(Rc::new(move |m, _, cx| {
                e_mode.update(cx, |this, cx| {
                    this.drawers.shares_panel.create_mode = m;
                    cx.notify();
                });
            })),
            on_set_ttl: Some(Rc::new(move |t, _, cx| {
                e_ttl.update(cx, |this, cx| {
                    this.drawers.shares_panel.create_ttl = t;
                    cx.notify();
                });
            })),
            on_set_storage: Some(Rc::new(move |s, _, cx| {
                e_storage.update(cx, |this, cx| {
                    this.drawers.shares_panel.create_storage_backend = s;
                    cx.notify();
                });
            })),
            on_select_target: Some(Rc::new(move |pid, _, cx| {
                e_tgt.update(cx, |this, cx| {
                    this.drawers.shares_panel.create_target_profile_id = Some(pid);
                    cx.notify();
                });
            })),
            on_toggle_vault_confirm: Some(Rc::new(move |checked, _, cx| {
                e_vc.update(cx, |this, cx| {
                    this.drawers.shares_panel.vault_export_confirmed = checked;
                    cx.notify();
                });
            })),
            on_open_cloudflare: Some(Rc::new(move |_, cx| {
                e_open_cf.update(cx, |this, cx| {
                    this.open_shares_manager_modal(SharesManagerTab::Cloudflare, cx);
                });
            })),
            on_submit: Some(Rc::new(move |win, cx| {
                let bid = block_id.clone();
                e_sub.update(cx, |this, cx| {
                    this.submit_create_share(bid, win, cx);
                });
            })),
            on_copy_created: Some(Rc::new(move |url, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(url));
                e_copy.update(cx, |this, cx| {
                    this.conn.status_note = SharedString::from("Copied share URL");
                    cx.notify();
                });
            })),
        }
    }

    pub(super) fn build_shares_manager_actions(&self, cx: &mut Context<Self>) -> SharesManagerActions {
        let e_close = cx.entity().clone();
        let e_tab = cx.entity().clone();
        let e_ref = cx.entity().clone();
        let e_sweep = cx.entity().clone();
        let e_da = cx.entity().clone();
        let e_copy = cx.entity().clone();
        let e_sync = cx.entity().clone();
        let e_sync_pwd = cx.entity().clone();
        let e_cancel_pwd = cx.entity().clone();
        let e_rev = cx.entity().clone();
        let e_purge = cx.entity().clone();
        let e_ts = cx.entity().clone();
        let e_save = cx.entity().clone();
        let e_test = cx.entity().clone();
        let e_del = cx.entity().clone();
        let e_exp = cx.entity().clone();
        let e_imp = cx.entity().clone();
        SharesManagerActions {
            on_close: Some(Rc::new(move |win, cx| {
                e_close.update(cx, |this, cx| {
                    this.drawers.shares_panel.zeroize_transient_url();
                    this.overlays.active_modal = ActiveModal::None;
                    this.restore_editor_focus(win, cx);
                    cx.notify();
                });
            })),
            on_switch_tab: Some(Rc::new(move |tab, _, cx| {
                e_tab.update(cx, |this, cx| {
                    this.drawers.shares_panel.tab = tab;
                    this.drawers.shares_panel.destroy_all_armed = false;
                    this.drawers.shares_panel.resync_password_share_id = None;
                    cx.notify();
                });
            })),
            on_refresh: Some(Rc::new(move |_, cx| {
                e_ref.update(cx, |this, _| this.bridge.send(BgCommand::RefreshShares));
            })),
            on_sweep: Some(Rc::new(move |_, cx| {
                e_sweep.update(cx, |this, _| this.bridge.send(BgCommand::SweepShares));
            })),
            on_destroy_all_click: Some(Rc::new(move |_, cx| {
                e_da.update(cx, |this, cx| {
                    if !this.drawers.shares_panel.destroy_all_armed {
                        this.drawers.shares_panel.destroy_all_armed = true;
                        this.drawers.shares_panel.status_message = Some(
                            if this.prefs.locale == Locale::ZhCn {
                                "再次点击「再次点击确认销毁」将物理销毁 Cloudflare 上的全部分享文件"
                            } else {
                                "Click again to permanently destroy ALL published share files on Cloudflare"
                            }
                            .to_string(),
                        );
                        cx.notify();
                    } else {
                        this.drawers.shares_panel.destroy_all_armed = false;
                        this.drawers.shares_panel.busy = true;
                        this.bridge.send(BgCommand::DestroyAllShares);
                        cx.notify();
                    }
                });
            })),
            on_copy_url: Some(Rc::new(move |share_id, _mode, _, cx| {
                e_copy.update(cx, |this, _| {
                    this.bridge.send(BgCommand::CopyActiveShareUrl { share_id });
                });
            })),
            on_sync_share: Some(Rc::new(move |share_id, mode, _, cx| {
                e_sync.update(cx, |this, cx| {
                    if mode == ShareProtectionMode::Password {
                        this.drawers.shares_panel.resync_password_share_id = Some(share_id);
                        this.drawers.shares_panel.error_message = None;
                        cx.notify();
                    } else {
                        this.drawers.shares_panel.busy = true;
                        this.bridge.send(BgCommand::FetchShareSyncContext {
                            share_id,
                            password: None,
                        });
                        cx.notify();
                    }
                });
            })),
            on_confirm_resync_password: Some(Rc::new(move |share_id, win, cx| {
                e_sync_pwd.update(cx, |this, cx| {
                    let raw = this
                        .drawers
                        .shares_panel
                        .resync_pwd_input
                        .as_ref()
                        .map(|i| i.read(cx).value().to_string())
                        .unwrap_or_default();
                    if raw.trim().is_empty() {
                        this.drawers.shares_panel.error_message = Some(
                            if this.prefs.locale == Locale::ZhCn {
                                "请输入原分享密码"
                            } else {
                                "Enter the share password"
                            }
                            .to_string(),
                        );
                        cx.notify();
                        return;
                    }
                    if let Some(ref inp) = this.drawers.shares_panel.resync_pwd_input {
                        inp.update(cx, |s, cx| s.set_value("", win, cx));
                    }
                    this.drawers.shares_panel.busy = true;
                    this.drawers.shares_panel.resync_password_share_id = None;
                    this.bridge.send(BgCommand::FetchShareSyncContext {
                        share_id,
                        password: Some(Zeroizing::new(raw)),
                    });
                    cx.notify();
                });
            })),
            on_cancel_resync_password: Some(Rc::new(move |_, cx| {
                e_cancel_pwd.update(cx, |this, cx| {
                    this.drawers.shares_panel.resync_password_share_id = None;
                    cx.notify();
                });
            })),
            on_revoke: Some(Rc::new(move |id, _, cx| {
                e_rev.update(cx, |this, _| {
                    this.bridge.send(BgCommand::RevokeShare { share_id: id })
                });
            })),
            on_purge: Some(Rc::new(move |id, force, _, cx| {
                e_purge.update(cx, |this, _| {
                    this.bridge.send(BgCommand::DeleteShareRecord {
                        share_id: id,
                        force_abandon: force,
                    })
                });
            })),
            on_select_target_storage: Some(Rc::new(move |b, _, cx| {
                e_ts.update(cx, |this, cx| {
                    this.drawers.shares_panel.target_storage_backend = b;
                    cx.notify();
                });
            })),
            on_save_target: Some(Rc::new(move |win, cx| {
                e_save.update(cx, |this, cx| this.submit_save_share_target(win, cx));
            })),
            on_test_target: Some(Rc::new(move |pid, _, cx| {
                e_test.update(cx, |this, _| {
                    this.bridge.send(BgCommand::TestShareTarget { profile_id: pid })
                });
            })),
            on_delete_target: Some(Rc::new(move |pid, _, cx| {
                e_del.update(cx, |this, _| {
                    this.bridge.send(BgCommand::DeleteShareTarget { profile_id: pid })
                });
            })),
            on_export_target_code: Some(Rc::new(move |pid, _, cx| {
                e_exp.update(cx, |this, _| {
                    this.bridge
                        .send(BgCommand::ExportShareTargetCode { profile_id: pid })
                });
            })),
            on_import_target_code: Some(Rc::new(move |win, cx| {
                e_imp.update(cx, |this, cx| this.submit_import_share_setup_code(win, cx));
            })),
        }
    }
}
