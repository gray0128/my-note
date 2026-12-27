//! Per-block plugin execution lifecycle, full-width card footer rendering, inline loading & error
//! recovery, option-draft preservation, action validation, and submenu keyboard helpers.

use super::*;
use crate::plugin_catalog::{BlockPluginMenuAction, BlockPluginMenuData};
use crate::plugin_view::{
    PluginViewState, localize_plugin_name, localize_view_title, render_declarative_plugin_result_with_state,
    render_plugin_error_strip, render_plugin_loading_strip,
};

/// Classify whether a plugin error message indicates missing configuration/credentials
/// so the inline error recovery strip offers a direct "Open Settings" CTA.
pub fn classify_plugin_error_needs_config(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "api_key",
        "apikey",
        "passphrase",
        "endpoint",
        "401",
        "403",
        "config",
        "secret",
        "token",
        "missing",
    ]
    .iter()
    .any(|kw| lower.contains(kw))
}

/// Normalize `"md"` ↔ `"markdown"` when matching plugin language filters against a block's language.
pub fn plugin_language_matches(candidate: &str, block_lang: &str) -> bool {
    let norm = |s: &str| match s.trim().to_ascii_lowercase().as_str() {
        "md" | "markdown" => "markdown".to_string(),
        other => other.to_string(),
    };
    norm(candidate) == norm(block_lang)
}

/// Partition filtered overflow plugin menu groups into block-contextual (`is_lang_specific`)
/// and general/workspace (`!is_lang_specific`) flat action lists for visual grouping and keyboard nav.
pub fn partition_overflow_submenu_actions(
    menu_data: &BlockPluginMenuData,
    query: &str,
) -> (Vec<BlockPluginMenuAction>, Vec<BlockPluginMenuAction>) {
    let filtered_groups = filter_block_plugin_menu_groups(menu_data, query);
    let mut contextual = Vec::new();
    let mut general = Vec::new();
    for group in filtered_groups {
        for act in group.items {
            if act.is_lang_specific {
                contextual.push(act);
            } else {
                general.push(act);
            }
        }
    }
    (contextual, general)
}

/// Flatten all overflow plugin actions in display order (contextual section first, then general).
pub fn ordered_overflow_submenu_actions(
    menu_data: &BlockPluginMenuData,
    query: &str,
) -> Vec<BlockPluginMenuAction> {
    let (mut contextual, general) = partition_overflow_submenu_actions(menu_data, query);
    contextual.extend(general);
    contextual
}

impl DaemonWorkbenchView {
    pub(super) fn run_tier2_plugin_on_block_with_seq(
        &mut self,
        req_seq: u64,
        block_id: &str,
        plugin_id: &str,
        slot: PluginSlot,
        action: &str,
        cx: &mut Context<Self>,
    ) -> Result<u64, CoreError> {
        let s = t(self.prefs.locale);
        if self.vault.is_locked() {
            return Err(CoreError::new(
                ErrorCode::BlockLocked,
                s.err_vault_locked,
                s.err_unlock_vault_first,
            ));
        }
        let entry = self
            .sync
            .block(block_id)
            .ok_or_else(|| CoreError::new(ErrorCode::NotFound, s.err_block_not_found, s.err_refresh_list))?;
        let vault_gen = self.vault.generation();
        self.bridge.send(BgCommand::RunTier2Plugin {
            req_seq,
            vault_gen,
            block_id: block_id.to_string(),
            plugin_id: plugin_id.to_string(),
            slot,
            action: action.to_string(),
            content: Zeroizing::new(entry.draft_text.clone()),
            lang: entry.confirmed.lang.clone(),
        });
        cx.notify();
        Ok(vault_gen)
    }

    pub(super) fn next_plugin_req_seq(&mut self) -> u64 {
        self.plugins.next_plugin_request_seq = self.plugins.next_plugin_request_seq.wrapping_add(1).max(1);
        self.plugins.next_plugin_request_seq
    }

    pub(super) fn has_block_plugin_footer(&self, block_id: &str, is_sealed_locked: bool) -> bool {
        !is_sealed_locked
            && (self.vault.plugin_output(block_id).is_some()
                || self.plugins.tier1_plugin_outputs.contains_key(block_id)
                || self.plugins.in_flight_plugins.contains_key(block_id)
                || self.plugins.plugin_errors.contains_key(block_id))
    }

    pub(super) fn clear_plugin_state_for_block(&mut self, block_id: &str) {
        if let Some(job) = self.plugins.in_flight_plugins.remove(block_id) {
            self.plugins.cancelled_plugin_reqs.insert(job.request_seq);
        }
        if let Some(pending) = self.plugins.pending_plugin_invoke.remove(block_id) {
            self.plugins.cancelled_plugin_reqs.insert(pending.request_seq);
        }
        self.plugins.tier1_plugin_outputs.remove(block_id);
        self.plugins.plugin_errors.remove(block_id);
        self.plugins.diff_raw_overrides.remove(block_id);
        self.plugins.expanded_outputs.remove(block_id);
        self.plugins.last_invoked_actions.remove(block_id);
        self.plugins.plugin_output_revs.remove(block_id);
        self.vault.clear_plugin_output(block_id);
    }

    pub(super) fn clear_all_plugin_state_for_buffer_switch(&mut self) {
        for (_, job) in self.plugins.in_flight_plugins.drain() {
            self.plugins.cancelled_plugin_reqs.insert(job.request_seq);
        }
        for (_, pending) in self.plugins.pending_plugin_invoke.drain() {
            self.plugins.cancelled_plugin_reqs.insert(pending.request_seq);
        }
        self.plugins.tier1_plugin_outputs.clear();
        self.plugins.plugin_errors.clear();
        self.plugins.diff_raw_overrides.clear();
        self.plugins.expanded_outputs.clear();
        self.plugins.last_invoked_actions.clear();
        self.plugins.plugin_output_revs.clear();
    }

    /// Dismiss any active plugin result, error strip, or in-flight job attached to `block_id`.
    /// Returns `true` if something was dismissed (used by `Esc` stack and card close actions).
    pub(super) fn dismiss_block_plugin_footer(&mut self, block_id: &str, cx: &mut Context<Self>) -> bool {
        let mut changed = false;
        if let Some(job) = self.plugins.in_flight_plugins.remove(block_id) {
            self.plugins.cancelled_plugin_reqs.insert(job.request_seq);
            changed = true;
        }
        if let Some(pending) = self.plugins.pending_plugin_invoke.remove(block_id) {
            self.plugins.cancelled_plugin_reqs.insert(pending.request_seq);
            changed = true;
        }
        if self.plugins.plugin_errors.remove(block_id).is_some() {
            changed = true;
        }
        if self.plugins.tier1_plugin_outputs.remove(block_id).is_some() {
            changed = true;
        }
        if self.vault.plugin_output(block_id).is_some() {
            self.vault.clear_plugin_output(block_id);
            changed = true;
        }
        if changed {
            self.bump_plugin_output_rev(block_id);
            cx.notify();
        }
        changed
    }

    pub(super) fn open_plugins_modal_for(
        &mut self,
        plugin_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.overlays.recording_hotkey_slot = None;
        self.clear_overflow_menu_state();
        self.menus.sidebar_menu_buffer_id = None;
        self.drawers.plugin_manager.error_message = None;
        self.drawers.plugin_manager.status_message = None;
        self.drawers.plugin_manager.select_plugin(plugin_id);
        self.sync_plugin_option_inputs_preserving_drafts(true, window, cx);
        self.overlays.active_modal = ActiveModal::PluginsManager;
        self.bridge.send(BgCommand::LoadPluginCatalog);
        self.bridge.send(BgCommand::LoadPluginOptions {
            plugin_id: plugin_id.to_string(),
        });
        cx.notify();
    }

    pub(super) fn ensure_plugin_loading_ticker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.plugins.loading_ticker_active || self.plugins.in_flight_plugins.is_empty() {
            return;
        }
        self.plugins.loading_ticker_active = true;
        cx.spawn_in(window, async move |weak, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(1)).await;
                let keep_going = cx.update(|_, app| {
                    weak.update(app, |this, cx| {
                        if this.plugins.in_flight_plugins.is_empty() {
                            this.plugins.loading_ticker_active = false;
                            false
                        } else {
                            cx.notify();
                            true
                        }
                    })
                    .unwrap_or(false)
                });
                if !keep_going.unwrap_or(false) {
                    break;
                }
            }
        })
        .detach();
    }

    pub(super) fn localized_action_title_for(
        &self,
        plugin_id: &str,
        slot: PluginSlot,
        action_id: &str,
    ) -> String {
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        let fallback_title = self
            .drawers
            .plugin_manager
            .catalog
            .iter()
            .find(|c| c.summary.id == plugin_id)
            .and_then(|c| c.actions.iter().find(|a| a.action_id == action_id))
            .map(|a| a.title.as_str())
            .unwrap_or(action_id);
        crate::plugin_catalog::localized_plugin_action_meta(
            plugin_id,
            slot,
            action_id,
            fallback_title,
            &[],
            None,
            is_zh,
        )
        .title
    }

    /// Merge live text/number `InputState` edits into `plugin_manager.draft_values` before
    /// persisting a boolean switch toggle so unsaved text/number fields are never wiped.
    pub(super) fn merge_option_inputs_into_draft(&mut self, cx: &App) {
        let Some(item) = self.drawers.plugin_manager.selected_plugin().cloned() else {
            return;
        };
        for opt in &item.options {
            let Some(inp) = self.inputs.plugin_option_inputs.get(&opt.key) else {
                continue;
            };
            let raw = inp.read(cx).value().to_string();
            match opt.kind {
                crate::workbench_panels::PluginOptionKind::String => {
                    if !raw.is_empty() || self.drawers.plugin_manager.draft_values.contains_key(&opt.key) {
                        self.drawers
                            .plugin_manager
                            .draft_values
                            .insert(opt.key.clone(), serde_json::Value::String(raw));
                    }
                }
                crate::workbench_panels::PluginOptionKind::Number => {
                    let trimmed = raw.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(iv) = trimmed.parse::<i64>() {
                        self.drawers
                            .plugin_manager
                            .draft_values
                            .insert(opt.key.clone(), serde_json::Value::from(iv));
                    } else if let Ok(fv) = trimmed.parse::<f64>()
                        && let Some(num) = serde_json::Number::from_f64(fv)
                    {
                        self.drawers
                            .plugin_manager
                            .draft_values
                            .insert(opt.key.clone(), serde_json::Value::Number(num));
                    }
                }
                crate::workbench_panels::PluginOptionKind::Boolean
                | crate::workbench_panels::PluginOptionKind::Secret => {}
            }
        }
    }

    /// Sync plugin option `InputState`s cleanly; when `force_rebuild` is `false` and the same
    /// plugin is already mounted, updates untouched fields to match newly loaded server values
    /// while preserving any locally edited unsaved fields.
    pub(super) fn sync_plugin_option_inputs_preserving_drafts(
        &mut self,
        force_rebuild: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(item) = self.drawers.plugin_manager.selected_plugin().cloned() else {
            self.inputs.plugin_option_inputs.clear();
            self.inputs.plugin_secret_inputs.clear();
            self.plugins.option_inputs_plugin_id = None;
            self.plugins.last_synced_option_values.clear();
            return;
        };
        let same_plugin = self.plugins.option_inputs_plugin_id.as_deref() == Some(item.summary.id.as_str());
        if force_rebuild || !same_plugin {
            self.inputs.plugin_option_inputs.clear();
            self.inputs.plugin_secret_inputs.clear();
            self.plugins.last_synced_option_values.clear();
            self.plugins.option_inputs_plugin_id = Some(item.summary.id.clone());
        }
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        for opt in &item.options {
            match opt.kind {
                crate::workbench_panels::PluginOptionKind::String
                | crate::workbench_panels::PluginOptionKind::Number => {
                    let desired = self
                        .drawers
                        .plugin_manager
                        .draft_values
                        .get(&opt.key)
                        .or_else(|| item.effective_values.get(&opt.key))
                        .or(opt.default_value.as_ref())
                        .map(|v| match v {
                            serde_json::Value::String(s) => s.clone(),
                            serde_json::Value::Null => String::new(),
                            other => other.to_string(),
                        })
                        .unwrap_or_default();
                    if let Some(inp) = self.inputs.plugin_option_inputs.get(&opt.key).cloned() {
                        let live = inp.read(cx).value().to_string();
                        let last_synced = self
                            .plugins
                            .last_synced_option_values
                            .get(&opt.key)
                            .map(String::as_str)
                            .unwrap_or("");
                        if live == last_synced {
                            if live != desired {
                                inp.update(cx, |st, cx| st.set_value(desired.clone(), window, cx));
                            }
                            self.plugins
                                .last_synced_option_values
                                .insert(opt.key.clone(), desired);
                        } else if live == desired {
                            self.plugins
                                .last_synced_option_values
                                .insert(opt.key.clone(), desired);
                        }
                        continue;
                    }
                    let (_, _, placeholder) =
                        crate::workbench_panels::localized_plugin_option_meta(&item.summary.id, opt, is_zh);
                    let initial = desired.clone();
                    let inp = cx.new(|cx| {
                        let mut st = InputState::new(window, cx).placeholder(placeholder);
                        if !initial.is_empty() {
                            st.set_value(initial, window, cx);
                        }
                        st
                    });
                    self.inputs.plugin_option_inputs.insert(opt.key.clone(), inp);
                    self.plugins
                        .last_synced_option_values
                        .insert(opt.key.clone(), desired);
                }
                crate::workbench_panels::PluginOptionKind::Secret => {
                    if self.inputs.plugin_secret_inputs.contains_key(&opt.key) {
                        continue;
                    }
                    let placeholder = t(self.prefs.locale).plugins_secret_placeholder;
                    let inp = cx.new(|cx| InputState::new(window, cx).masked(true).placeholder(placeholder));
                    self.inputs.plugin_secret_inputs.insert(opt.key.clone(), inp);
                }
                crate::workbench_panels::PluginOptionKind::Boolean => {}
            }
        }
    }

    /// Validate language & Vault/Tier 2 compatibility for executing an action from Plugin Manager.
    /// Returns `Ok(Some(block_id))` for block-targeted execution, `Ok(None)` for workspace-global
    /// commands with no active block, or `Err(localized_message)` to keep the modal open with feedback.
    pub(super) fn validate_plugin_action_for_modal(
        &self,
        plugin_id: &str,
        slot: PluginSlot,
        action_id: &str,
        preferred_block_id: Option<String>,
    ) -> Result<Option<String>, String> {
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        let item = self
            .drawers
            .plugin_manager
            .catalog
            .iter()
            .find(|c| c.summary.id == plugin_id);
        let tier2_capable = item.is_some_and(|c| c.summary.tier2_capable);
        let languages: Vec<String> = item
            .and_then(|c| {
                c.actions
                    .iter()
                    .find(|a| a.action_id == action_id && a.slot == slot)
                    .or_else(|| c.actions.iter().find(|a| a.action_id == action_id))
            })
            .map(|a| a.languages.clone())
            .unwrap_or_default();

        let target = preferred_block_id
            .filter(|id| self.sync.block(id).is_some())
            .or_else(|| self.blocks.focused_block_id.clone())
            .or_else(|| self.sync.ordered_blocks().first().map(|e| e.confirmed.id.clone()));

        let is_block_scoped = slot != PluginSlot::Command || !languages.is_empty();
        let Some(bid) = target else {
            if is_block_scoped {
                return Err(if is_zh {
                    "当前笔记本还没有块，请先新建块再执行此插件。".to_string()
                } else {
                    "No block in the active notebook. Create a block first.".to_string()
                });
            }
            return Ok(None);
        };

        let Some(entry) = self.sync.block(&bid) else {
            return Ok(None);
        };

        if entry.is_locked() {
            if !tier2_capable {
                return Err(if is_zh {
                    "当前目标块为保险库加密块，此插件仅支持普通块。".to_string()
                } else {
                    "The target block is encrypted in Vault; this plugin only supports standard blocks."
                        .to_string()
                });
            }
            if self.vault.is_locked() {
                return Err(if is_zh {
                    "请先解锁保险库，再对受保护块运行此插件。".to_string()
                } else {
                    "Unlock Vault before running plugins on a protected block.".to_string()
                });
            }
        }

        if !languages.is_empty()
            && !languages
                .iter()
                .any(|cand| plugin_language_matches(cand, &entry.confirmed.lang))
        {
            let langs_str = languages.join("/");
            return Err(if is_zh {
                format!(
                    "当前块语言（{}）不兼容，此动作仅支持 {} 块。",
                    entry.confirmed.lang, langs_str
                )
            } else {
                format!(
                    "Target block language ({}) is incompatible; this action requires {} blocks.",
                    entry.confirmed.lang, langs_str
                )
            });
        }

        Ok(Some(bid))
    }

    pub(super) fn build_plugin_output_callbacks(
        &self,
        block_id: &str,
        _plugin_id: &str,
        cx: &mut Context<Self>,
    ) -> PluginActionCallbacks {
        let e1 = cx.entity().clone();
        let e2 = cx.entity().clone();
        let e3 = cx.entity().clone();
        let e4 = cx.entity().clone();
        let e5 = cx.entity().clone();
        let e6 = cx.entity().clone();
        let e7 = cx.entity().clone();
        let e8 = cx.entity().clone();
        let e9 = cx.entity().clone();
        let b_rep = block_id.to_string();
        let b_ins = block_id.to_string();
        let b_dis = block_id.to_string();
        let b_diff = block_id.to_string();
        let b_exp = block_id.to_string();
        let b_rerun = block_id.to_string();
        let b_cancel = block_id.to_string();

        PluginActionCallbacks::default()
            .with_apply_replace(move |new_content, new_lang, window, cx| {
                let target = b_rep.clone();
                e1.update(cx, |this, cx| {
                    let is_zh = matches!(this.prefs.locale, Locale::ZhCn);
                    if this.sync.on_local_edit(&target, new_content.clone()) {
                        if let Some(&lid) = this.blocks.id_map.get(&target)
                            && let Some(ed) = this.blocks.editor_pool.get(lid).cloned()
                        {
                            ed.update(cx, |st, cx| st.set_value(new_content, window, cx));
                        }
                        this.dispatch_save_for_block(&target);
                    }
                    if let Some(ref lang) = new_lang {
                        this.bridge.send(BgCommand::PatchBlockLang {
                            block_id: target.clone(),
                            lang: lang.clone(),
                        });
                    }
                    this.dismiss_block_plugin_footer(&target, cx);
                    this.push_toast(
                        if is_zh {
                            "已应用替换内容"
                        } else {
                            "Applied replacement"
                        },
                        window,
                        cx,
                    );
                });
            })
            .with_insert_block(move |target_buffer, after_block_id, lang, content, window, cx| {
                let target = b_ins.clone();
                e2.update(cx, |this, cx| {
                    let is_zh = matches!(this.prefs.locale, Locale::ZhCn);
                    let active_buf_id = this.sync.active_buffer_id().map(ToOwned::to_owned);
                    let active_buf_name = active_buf_id
                        .as_deref()
                        .and_then(|aid| this.sync.buffers().iter().find(|b| b.id == aid))
                        .map(|b| b.name.clone());
                    let target_other_buf = target_buffer
                        .as_deref()
                        .map(str::trim)
                        .filter(|b| !b.is_empty())
                        .filter(|b| {
                            active_buf_id
                                .as_deref()
                                .is_none_or(|id| !id.eq_ignore_ascii_case(b))
                                && active_buf_name
                                    .as_deref()
                                    .is_none_or(|name| !name.eq_ignore_ascii_case(b))
                        })
                        .map(ToOwned::to_owned);

                    let clean_lang = if lang.trim().is_empty() {
                        "markdown".to_string()
                    } else {
                        lang.trim().to_string()
                    };
                    let toast_msg = if let Some(buf_name) = target_other_buf {
                        let msg = if is_zh {
                            format!("已插入到笔记本「{buf_name}」")
                        } else {
                            format!("Inserted into notebook \"{buf_name}\"")
                        };
                        this.bridge.send(BgCommand::AppendTier1ToNamedBuffer {
                            buffer_name: buf_name,
                            lang: clean_lang,
                            content,
                            switch_and_focus: false,
                            notice: Some(msg.clone()),
                        });
                        msg
                    } else if let Some(buf_id) = active_buf_id {
                        this.bridge.send(BgCommand::CreateBlockWithContent {
                            buffer_id: buf_id,
                            lang: clean_lang,
                            content,
                            after_id: after_block_id.or(Some(target.clone())),
                            focus_after: true,
                        });
                        if is_zh {
                            "已在下方插入新块".to_string()
                        } else {
                            "Inserted new block below".to_string()
                        }
                    } else {
                        return;
                    };
                    this.dismiss_block_plugin_footer(&target, cx);
                    this.push_toast(toast_msg, window, cx);
                });
            })
            .with_dismiss(move |_win, cx| {
                let target = b_dis.clone();
                e3.update(cx, |this, cx| {
                    this.dismiss_block_plugin_footer(&target, cx);
                });
            })
            .with_copied(move |_text, window, cx| {
                e4.update(cx, |this, cx| {
                    this.push_toast(t(this.prefs.locale).common_copied, window, cx);
                });
            })
            .with_toggle_diff_mode(move |show_raw, _win, cx| {
                let target = b_diff.clone();
                e5.update(cx, |this, cx| {
                    this.plugins.diff_raw_overrides.insert(target.clone(), show_raw);
                    this.bump_plugin_output_rev(&target);
                    cx.notify();
                });
            })
            .with_toggle_expand(move |expanded, _win, cx| {
                let target = b_exp.clone();
                e6.update(cx, |this, cx| {
                    this.plugins.expanded_outputs.insert(target.clone(), expanded);
                    this.bump_plugin_output_rev(&target);
                    cx.notify();
                });
            })
            .with_rerun(move |window, cx| {
                let target = b_rerun.clone();
                e7.update(cx, |this, cx| {
                    if let Some((pid, slot, action_id)) =
                        this.plugins.last_invoked_actions.get(&target).cloned()
                    {
                        this.invoke_plugin_for_block(&target, &pid, slot, &action_id, false, window, cx);
                    }
                });
            })
            .with_open_settings(move |pid, window, cx| {
                e8.update(cx, |this, cx| {
                    this.open_plugins_modal_for(&pid, window, cx);
                });
            })
            .with_cancel(move |_win, cx| {
                let target = b_cancel.clone();
                e9.update(cx, |this, cx| {
                    if let Some(job) = this.plugins.in_flight_plugins.remove(&target) {
                        self_cancel_req(this, &target, job.request_seq, cx);
                    }
                });
            })
    }

    pub(super) fn render_card_plugin_footer(
        &self,
        lid: BlockId,
        block_id: &str,
        block_lang: &str,
        is_sealed_locked: bool,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        if is_sealed_locked {
            return None;
        }
        let locale = self.prefs.locale;

        if let Some(job) = self.plugins.in_flight_plugins.get(block_id) {
            let e_cancel = cx.entity().clone();
            let b_cancel = block_id.to_string();
            let on_cancel = Some(Rc::new(move |_w: &mut Window, cx: &mut App| {
                let target = b_cancel.clone();
                e_cancel.update(cx, |this, cx| {
                    if let Some(active) = this.plugins.in_flight_plugins.remove(&target) {
                        self_cancel_req(this, &target, active.request_seq, cx);
                    }
                });
            }) as crate::plugin_view::PluginCancelFn);
            return Some(render_plugin_loading_strip(
                lid.0,
                &job.plugin_id,
                &job.action_title,
                job.started_at.elapsed().as_secs(),
                on_cancel,
                locale,
                cx,
            ));
        }

        if let Some(err) = self.plugins.plugin_errors.get(block_id) {
            let e_set = cx.entity().clone();
            let e_retry = cx.entity().clone();
            let e_dis = cx.entity().clone();
            let b_retry = block_id.to_string();
            let b_dis = block_id.to_string();
            let r_pid = err.plugin_id.clone();
            let r_slot = err.slot;
            let r_act = err.action_id.clone();

            let on_settings = Some(Rc::new(move |pid: String, win: &mut Window, cx: &mut App| {
                e_set.update(cx, |this, cx| {
                    this.open_plugins_modal_for(&pid, win, cx);
                });
            }) as crate::plugin_view::PluginOpenSettingsFn);
            let on_retry = Some(Rc::new(move |win: &mut Window, cx: &mut App| {
                e_retry.update(cx, |this, cx| {
                    this.invoke_plugin_for_block(&b_retry, &r_pid, r_slot, &r_act, false, win, cx);
                });
            }) as crate::plugin_view::PluginRerunFn);
            let on_dismiss = Some(Rc::new(move |_win: &mut Window, cx: &mut App| {
                e_dis.update(cx, |this, cx| {
                    if this.plugins.plugin_errors.remove(&b_dis).is_some() {
                        this.bump_plugin_output_rev(&b_dis);
                        cx.notify();
                    }
                });
            }) as crate::plugin_view::PluginDismissFn);

            return Some(render_plugin_error_strip(
                lid.0,
                &err.plugin_id,
                &err.message,
                err.needs_config,
                on_settings,
                on_retry,
                on_dismiss,
                locale,
                cx,
            ));
        }

        let tier2_out = self
            .vault
            .plugin_output(block_id)
            .map(|p| (p.plugin_id.clone(), p.result.clone()));
        let tier1_out = self.plugins.tier1_plugin_outputs.get(block_id).cloned();
        let (pid, result) = tier2_out.or(tier1_out)?;

        let callbacks = self.build_plugin_output_callbacks(block_id, &pid, cx);
        let view_state = PluginViewState {
            show_raw_diff: self.plugins.diff_raw_overrides.get(block_id).copied(),
            expanded: self
                .plugins
                .expanded_outputs
                .get(block_id)
                .copied()
                .unwrap_or(false),
            block_lang: Some(block_lang.to_string()),
        };

        Some(render_declarative_plugin_result_with_state(
            lid.0,
            &pid,
            &result,
            self.blocks.mermaid_cache.clone(),
            self.blocks.security_audit.clone(),
            callbacks,
            view_state,
            locale,
        ))
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_tier1_plugin_done(
        &mut self,
        req_seq: u64,
        block_id: Option<String>,
        plugin_id: String,
        result: PluginResult,
        server_applied: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let is_zh = matches!(self.prefs.locale, Locale::ZhCn);
        if req_seq != 0 && self.plugins.cancelled_plugin_reqs.remove(&req_seq) {
            return;
        }
        if let Some(ref bid) = block_id
            && self
                .plugins
                .in_flight_plugins
                .get(bid)
                .is_some_and(|j| req_seq == 0 || j.request_seq == req_seq)
        {
            self.plugins.in_flight_plugins.remove(bid);
            self.bump_plugin_output_rev(bid);
        }

        let short_name = localize_plugin_name(&plugin_id, self.prefs.locale);
        if server_applied
            && matches!(
                result,
                PluginResult::ReplaceContent { .. } | PluginResult::InsertBlock { .. }
            )
        {
            if let Some(ref bid) = block_id {
                self.plugins.tier1_plugin_outputs.remove(bid);
                self.plugins.plugin_errors.remove(bid);
                self.bump_plugin_output_rev(bid);
            }
            let msg = match result {
                PluginResult::ReplaceContent { .. } => {
                    if is_zh {
                        format!("已应用「{short_name}」更新")
                    } else {
                        format!("Applied update from {short_name}")
                    }
                }
                _ => {
                    if is_zh {
                        format!("「{short_name}」已插入新块")
                    } else {
                        format!("{short_name} inserted a new block")
                    }
                }
            };
            self.push_toast(msg, window, cx);
            return;
        }

        if matches!(result, PluginResult::Noop) {
            let msg = if is_zh {
                format!("{short_name}：无变更输出")
            } else {
                format!("{short_name}: no output")
            };
            self.push_toast(msg, window, cx);
            return;
        }

        if let Some(bid) = block_id {
            self.plugins.plugin_errors.remove(&bid);
            if self.overlays.reader.block_id.as_deref() == Some(bid.as_str()) {
                self.overlays.reader.plugin_output = Some((plugin_id.clone(), result.clone()));
            }
            self.plugins
                .tier1_plugin_outputs
                .insert(bid.clone(), (plugin_id, result));
            self.bump_plugin_output_rev(&bid);
            return;
        }

        // Workspace-global (`block_id: None`) outputs: surface Views on Reader or active block instead of dropping.
        match &result {
            PluginResult::Toast { message, .. } => {
                self.push_toast(message.clone(), window, cx);
            }
            PluginResult::View { title, .. } => {
                let localized_title = localize_view_title(&plugin_id, title, self.prefs.locale);
                if self.is_reader_open() {
                    self.overlays.reader.plugin_output = Some((plugin_id, result));
                } else if let Some(bid) = self.target_block_for_palette().map(|e| e.confirmed.id.clone()) {
                    self.plugins.plugin_errors.remove(&bid);
                    self.plugins
                        .tier1_plugin_outputs
                        .insert(bid.clone(), (plugin_id, result));
                    self.bump_plugin_output_rev(&bid);
                } else {
                    self.push_toast(localized_title, window, cx);
                }
            }
            _ => {
                let msg = if is_zh {
                    format!("「{short_name}」执行完成")
                } else {
                    format!("{short_name} finished")
                };
                self.push_toast(msg, window, cx);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_tier1_plugin_err(
        &mut self,
        req_seq: u64,
        block_id: Option<String>,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        message: String,
        needs_config: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if req_seq != 0 && self.plugins.cancelled_plugin_reqs.remove(&req_seq) {
            return;
        }
        if let Some(bid) = block_id {
            if self
                .plugins
                .in_flight_plugins
                .get(&bid)
                .is_some_and(|j| req_seq == 0 || j.request_seq == req_seq)
            {
                self.plugins.in_flight_plugins.remove(&bid);
            }
            self.plugins.plugin_errors.insert(
                bid.clone(),
                InlinePluginError {
                    plugin_id,
                    slot,
                    action_id: action,
                    message,
                    needs_config,
                },
            );
            self.bump_plugin_output_rev(&bid);
        } else {
            let short = localize_plugin_name(&plugin_id, self.prefs.locale);
            let formatted = if matches!(self.prefs.locale, Locale::ZhCn) {
                format!("{short} 执行失败：{message}")
            } else {
                format!("{short} failed: {message}")
            };
            self.push_typed_toast(crate::platform_shell::HudTone::Error, formatted, window, cx);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn handle_tier2_plugin_err(
        &mut self,
        req_seq: u64,
        vault_gen: u64,
        block_id: String,
        plugin_id: String,
        slot: PluginSlot,
        action: String,
        message: String,
        needs_config: bool,
    ) {
        if req_seq != 0 && self.plugins.cancelled_plugin_reqs.remove(&req_seq) {
            return;
        }
        if self.vault.is_locked() || vault_gen != self.vault.generation() {
            return;
        }
        if self
            .plugins
            .in_flight_plugins
            .get(&block_id)
            .is_some_and(|j| req_seq == 0 || j.request_seq == req_seq)
        {
            self.plugins.in_flight_plugins.remove(&block_id);
        }
        self.plugins.plugin_errors.insert(
            block_id.clone(),
            InlinePluginError {
                plugin_id,
                slot,
                action_id: action,
                message,
                needs_config,
            },
        );
        self.bump_plugin_output_rev(&block_id);
    }

    pub(super) fn current_overflow_submenu_actions(&self) -> Option<(String, Vec<BlockPluginMenuAction>)> {
        let block_id = self.menus.overflow_menu_block_id.clone()?;
        let entry = self.sync.block(&block_id)?;
        let menu_data = build_block_plugin_menu_groups(
            self.prefs.locale,
            &entry.confirmed.lang,
            entry.is_locked(),
            !self.vault.is_locked(),
            &self.drawers.plugin_manager.catalog,
        );
        let actions = ordered_overflow_submenu_actions(&menu_data, &self.menus.overflow_plugin_filter_query);
        Some((block_id, actions))
    }

    pub(super) fn step_overflow_submenu_selection(&mut self, dir: isize) {
        let Some((_, actions)) = self.current_overflow_submenu_actions() else {
            return;
        };
        let len = actions.len();
        if len == 0 {
            self.menus.overflow_plugin_selected_index = 0;
            return;
        }
        let mut idx = self.menus.overflow_plugin_selected_index.min(len - 1);
        for _ in 0..len {
            idx = if dir >= 0 {
                (idx + 1) % len
            } else if idx == 0 {
                len - 1
            } else {
                idx - 1
            };
            if actions[idx].disabled_reason.is_none() {
                self.menus.overflow_plugin_selected_index = idx;
                let scroll_ix = overflow_submenu_child_index(&actions, idx);
                self.menus
                    .overflow_plugins_scroll_handle
                    .scroll_to_item(scroll_ix);
                return;
            }
        }
        self.menus.overflow_plugin_selected_index = idx;
    }

    pub(super) fn clamp_overflow_submenu_selection(&mut self) {
        let Some((_, actions)) = self.current_overflow_submenu_actions() else {
            self.menus.overflow_plugin_selected_index = 0;
            return;
        };
        if actions.is_empty() {
            self.menus.overflow_plugin_selected_index = 0;
            return;
        }
        let idx = self.menus.overflow_plugin_selected_index;
        if idx >= actions.len() || actions[idx].disabled_reason.is_some() {
            self.menus.overflow_plugin_selected_index = actions
                .iter()
                .position(|a| a.disabled_reason.is_none())
                .unwrap_or(0);
        }
    }

    pub(super) fn execute_selected_overflow_submenu_action(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.clamp_overflow_submenu_selection();
        let Some((block_id, actions)) = self.current_overflow_submenu_actions() else {
            return false;
        };
        let Some(act) = actions.get(self.menus.overflow_plugin_selected_index) else {
            return false;
        };
        if act.disabled_reason.is_some() {
            return false;
        }
        let (pid, slot, act_id, is_tier2) = (
            act.plugin_id.clone(),
            act.slot,
            act.action_id.clone(),
            act.is_tier2,
        );
        self.clear_overflow_menu_state();
        self.inputs
            .overflow_plugin_filter_input
            .update(cx, |st, cx| st.set_value("", window, cx));
        self.invoke_plugin_for_block(&block_id, &pid, slot, &act_id, is_tier2, window, cx);
        cx.notify();
        true
    }
}

fn self_cancel_req(
    this: &mut DaemonWorkbenchView,
    target: &str,
    req_seq: u64,
    cx: &mut Context<DaemonWorkbenchView>,
) {
    this.plugins.cancelled_plugin_reqs.insert(req_seq);
    this.plugins.pending_plugin_invoke.remove(target);
    this.bump_plugin_output_rev(target);
    cx.notify();
}

fn overflow_submenu_child_index(actions: &[BlockPluginMenuAction], target_flat_idx: usize) -> usize {
    let has_ctx = actions.iter().any(|a| a.is_lang_specific);
    let has_global = actions.iter().any(|a| !a.is_lang_specific);
    let show_sections = has_ctx && has_global;
    let mut child_idx = 0usize;
    let mut cur_section: Option<bool> = None;
    let mut last_pid: Option<&str> = None;
    for (pos, act) in actions.iter().enumerate() {
        if cur_section != Some(act.is_lang_specific) {
            cur_section = Some(act.is_lang_specific);
            last_pid = None;
            if show_sections {
                child_idx += 1;
            }
        }
        if last_pid != Some(act.plugin_id.as_str()) {
            last_pid = Some(act.plugin_id.as_str());
            child_idx += 1;
        }
        if pos == target_flat_idx {
            return child_idx;
        }
        child_idx += 1;
    }
    child_idx
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::TestAppContext;
    use gpui_kit::base::Root;
    use gpui_kit::test::TestWindowExt;
    use mynote_core::plugin::DeclarativeView;

    fn sample_block_dto(id: &str, lang: &str, content: &str, is_locked: bool) -> BlockDto {
        BlockDto {
            id: id.to_string(),
            buffer_id: "buf-1".to_string(),
            buffer_name: Some("Main".to_string()),
            position: "a0".to_string(),
            lang: lang.to_string(),
            is_locked,
            has_unlocked_concurrent_version: false,
            public_hint: None,
            head_op_ids: vec!["op-1".to_string()],
            display_op_id: Some("op-1".to_string()),
            has_conflict: false,
            content: (!is_locked).then(|| content.to_string()),
            versions: vec![],
            updated_at_ms: 1,
        }
    }

    fn seed_workbench_with_plugin_catalog(
        this: &mut DaemonWorkbenchView,
        window: &mut Window,
        cx: &mut Context<DaemonWorkbenchView>,
    ) {
        let report: crate::protocol::PluginDiscoveryReportDto = serde_json::from_value(serde_json::json!({
            "plugins_dir": "/tmp/plugins",
            "plugins": [
                {
                    "id": "bi-translate",
                    "name": "LLM Translate",
                    "version": "0.1.0",
                    "runtime": "exec",
                    "tier2_capable": false,
                    "slots": ["inspector", "transform"],
                    "options": [
                        { "key": "base_url", "label": "Base URL", "type": "string", "default": "https://api.openai.com/v1" },
                        { "key": "model", "label": "Model", "type": "string", "default": "gpt-4o-mini" },
                        { "key": "stream", "label": "Stream", "type": "boolean", "default": false }
                    ],
                    "contributes": {
                        "inspectors": [
                            { "id": "preview-bi-diff", "title": "Preview Diff", "languages": ["markdown"] }
                        ],
                        "transforms": [
                            { "id": "interleave-translate", "title": "Translate", "languages": ["markdown"] }
                        ]
                    }
                },
                {
                    "id": "calc",
                    "name": "Calc",
                    "version": "0.1.0",
                    "runtime": "wasm",
                    "tier2_capable": true,
                    "slots": ["command"],
                    "contributes": {
                        "commands": [
                            { "id": "eval-table", "title": "Eval Table", "languages": ["calc", "markdown"] }
                        ]
                    }
                }
            ],
            "errors": []
        }))
        .unwrap();

        let (conn_gen, _) = this.sync.on_daemon_reconnected();
        let _ = this.sync.on_ws_frame(
            conn_gen,
            crate::protocol::LocalWsFrame::BuffersChanged {
                upserted: vec![crate::protocol::BufferDto {
                    id: "buf-1".to_string(),
                    name: "Main".to_string(),
                    position: "a0".to_string(),
                    block_count: Some(2),
                    updated_at_ms: 1,
                }],
                deleted_ids: vec![],
            },
        );
        let (_, req_seq) = this.sync.begin_buffer_load("buf-1".to_string());
        let fx = this
            .sync
            .apply_buffer_blocks(
                conn_gen,
                "buf-1",
                req_seq,
                vec![
                    sample_block_dto("blk-md", "md", "hello world", false),
                    sample_block_dto("blk-json", "json", "{\"a\":1}", false),
                ],
            )
            .expect("apply buffer blocks");
        this.apply_sync_effects(fx, window, cx);
        this.drawers.plugin_manager.apply_discovery_report(&report);
        this.drawers.plugin_manager.select_plugin("bi-translate");
        this.sync_plugin_option_inputs_preserving_drafts(true, window, cx);
    }

    #[gpui_kit::test]
    fn plugin_lifecycle_error_recovery_draft_preservation_and_escape_stack_work(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        let dir = std::env::temp_dir().join(format!(
            "mn-plugin-wb-ux-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let view_slot: Rc<std::cell::RefCell<Option<Entity<DaemonWorkbenchView>>>> =
            Rc::new(std::cell::RefCell::new(None));
        let slot_init = view_slot.clone();
        let handle = cx.open_window(size(px(1080.), px(760.)), |window, cx| {
            let v = cx.new(|cx| DaemonWorkbenchView::new_desktop(dir.clone(), false, window, cx));
            *slot_init.borrow_mut() = Some(v.clone());
            Root::new(v, window, cx)
        });
        let view = view_slot.borrow().clone().expect("view created");

        cx.update_window(handle.into(), |_, window, cx| {
            view.update(cx, |this, cx| {
                seed_workbench_with_plugin_catalog(this, window, cx);

                // 1) Action validation: accepts `md` block for `markdown` plugin, rejects `json` block.
                this.blocks.focused_block_id = Some("blk-md".to_string());
                assert_eq!(
                    this.validate_plugin_action_for_modal(
                        "bi-translate",
                        PluginSlot::Inspector,
                        "preview-bi-diff",
                        None
                    ),
                    Ok(Some("blk-md".to_string()))
                );
                this.blocks.focused_block_id = Some("blk-json".to_string());
                assert!(
                    this.validate_plugin_action_for_modal(
                        "bi-translate",
                        PluginSlot::Inspector,
                        "preview-bi-diff",
                        None
                    )
                    .is_err()
                );

                // 2) PluginOptionsSaveErr resets saving_options spinner & sets error_message;
                //    PluginMutated clears error_message & sets status_message.
                this.drawers.plugin_manager.saving_options = true;
                this.handle_bg_event(
                    BgEvent::PluginOptionsSaveErr {
                        plugin_id: "bi-translate".into(),
                        message: "Invalid temperature".into(),
                    },
                    window,
                    cx,
                );
                assert!(!this.drawers.plugin_manager.saving_options);
                assert_eq!(
                    this.drawers.plugin_manager.error_message.as_deref(),
                    Some("Invalid temperature")
                );
                this.handle_bg_event(
                    BgEvent::PluginMutated {
                        notice: "saved".into(),
                        reload_catalog: false,
                    },
                    window,
                    cx,
                );
                assert!(!this.drawers.plugin_manager.saving_options);
                assert!(this.drawers.plugin_manager.error_message.is_none());
                assert!(this.drawers.plugin_manager.status_message.is_some());

                // 3) Saved plugin options populate untouched InputStates on PluginOptionsOk while
                //    preserving locally edited fields, and stale responses for other plugins do not clobber.
                let base_url_inp = this
                    .inputs
                    .plugin_option_inputs
                    .get("base_url")
                    .cloned()
                    .expect("base_url option input");
                let model_inp = this
                    .inputs
                    .plugin_option_inputs
                    .get("model")
                    .cloned()
                    .expect("model option input");
                assert_eq!(
                    base_url_inp.read(cx).value().as_ref(),
                    "https://api.openai.com/v1"
                );
                assert_eq!(model_inp.read(cx).value().as_ref(), "gpt-4o-mini");

                // User edits `model` locally while leaving `base_url` untouched.
                model_inp.update(cx, |st, cx| st.set_value("gpt-4.1-mini", window, cx));
                this.merge_option_inputs_into_draft(cx);
                assert_eq!(
                    this.drawers.plugin_manager.draft_values.get("model"),
                    Some(&serde_json::Value::String("gpt-4.1-mini".to_string()))
                );

                // Server saved options arrive: untouched `base_url` MUST update to server value,
                // while locally edited `model` MUST stay preserved!
                this.handle_bg_event(
                    BgEvent::PluginOptionsOk {
                        plugin_id: "bi-translate".into(),
                        raw: serde_json::json!({
                            "values": {
                                "base_url": "https://proxy.corp.local/v1",
                                "model": "deepseek-chat",
                                "stream": true
                            }
                        }),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    base_url_inp.read(cx).value().as_ref(),
                    "https://proxy.corp.local/v1"
                );
                assert_eq!(model_inp.read(cx).value().as_ref(), "gpt-4.1-mini");

                // Stale PluginOptionsOk for a non-selected plugin must NOT clobber current inputs.
                this.handle_bg_event(
                    BgEvent::PluginOptionsOk {
                        plugin_id: "calc".into(),
                        raw: serde_json::json!({
                            "values": { "base_url": "https://wrong.example" }
                        }),
                    },
                    window,
                    cx,
                );
                assert_eq!(
                    base_url_inp.read(cx).value().as_ref(),
                    "https://proxy.corp.local/v1"
                );
                assert_eq!(model_inp.read(cx).value().as_ref(), "gpt-4.1-mini");

                // Once server echoes the user's edited value, `last_synced_option_values` catches up
                // so a subsequent remote update can refresh `model` again.
                this.handle_bg_event(
                    BgEvent::PluginOptionsOk {
                        plugin_id: "bi-translate".into(),
                        raw: serde_json::json!({
                            "values": {
                                "base_url": "https://proxy.corp.local/v1",
                                "model": "gpt-4.1-mini"
                            }
                        }),
                    },
                    window,
                    cx,
                );
                this.handle_bg_event(
                    BgEvent::PluginOptionsOk {
                        plugin_id: "bi-translate".into(),
                        raw: serde_json::json!({
                            "values": {
                                "base_url": "https://proxy.corp.local/v1",
                                "model": "claude-3-7-sonnet"
                            }
                        }),
                    },
                    window,
                    cx,
                );
                assert_eq!(model_inp.read(cx).value().as_ref(), "claude-3-7-sonnet");

                // 3b) Cancelled Tier2PluginDone drops its late result cleanly.
                this.plugins.cancelled_plugin_reqs.insert(77);
                this.handle_bg_event(
                    BgEvent::Tier2PluginDone {
                        req_seq: 77,
                        outcome: crate::tier2_plugin_host::Tier2PluginOutcome {
                            vault_gen: this.vault.generation(),
                            block_id: Some("blk-md".into()),
                            plugin_id: "calc".into(),
                            result: PluginResult::Gutter { annotations: vec![] },
                            fuel_consumed: 0,
                            final_memory_bytes: 0,
                            worker_thread_id: std::thread::current().id(),
                        },
                    },
                    window,
                    cx,
                );
                assert!(!this.plugins.cancelled_plugin_reqs.contains(&77));
                assert!(this.vault.plugin_output("blk-md").is_none());

                // 4) In-flight guard + Tier1PluginErr + Noop toast + block_id:None View attachment.
                this.blocks.focused_block_id = Some("blk-md".to_string());
                this.invoke_plugin_for_block(
                    "blk-md",
                    "bi-translate",
                    PluginSlot::Inspector,
                    "preview-bi-diff",
                    false,
                    window,
                    cx,
                );
                assert!(this.plugins.in_flight_plugins.contains_key("blk-md"));
                assert!(this.has_block_plugin_footer("blk-md", false));
                let active_seq = this.plugins.in_flight_plugins["blk-md"].request_seq;

                // Duplicate invocation while in-flight is ignored.
                this.invoke_plugin_for_block(
                    "blk-md",
                    "bi-translate",
                    PluginSlot::Inspector,
                    "preview-bi-diff",
                    false,
                    window,
                    cx,
                );
                assert_eq!(this.plugins.in_flight_plugins["blk-md"].request_seq, active_seq);

                // Tier1PluginErr clears in_flight_plugins and attaches inline error strip with needs_config.
                this.handle_bg_event(
                    BgEvent::Tier1PluginErr {
                        req_seq: active_seq,
                        block_id: Some("blk-md".into()),
                        plugin_id: "bi-translate".into(),
                        slot: PluginSlot::Inspector,
                        action: "preview-bi-diff".into(),
                        message: "Missing api_key".into(),
                        needs_config: true,
                    },
                    window,
                    cx,
                );
                assert!(!this.plugins.in_flight_plugins.contains_key("blk-md"));
                assert!(this.plugins.plugin_errors["blk-md"].needs_config);
                assert!(this.has_block_plugin_footer("blk-md", false));

                // First Esc dismisses the focused block's plugin error strip WITHOUT blurring focused_block_id!
                this.handle_dismiss_top_overlay(window, cx);
                assert!(!this.plugins.plugin_errors.contains_key("blk-md"));
                assert_eq!(this.blocks.focused_block_id.as_deref(), Some("blk-md"));

                // PluginResult::Noop does NOT pin a bar onto the block card.
                this.handle_bg_event(
                    BgEvent::Tier1PluginDone {
                        req_seq: 0,
                        block_id: Some("blk-md".into()),
                        plugin_id: "bi-translate".into(),
                        result: PluginResult::Noop,
                        server_applied: false,
                    },
                    window,
                    cx,
                );
                assert!(!this.plugins.tier1_plugin_outputs.contains_key("blk-md"));

                // Global (`block_id: None`) PluginResult::View attaches to focused block so user sees it!
                this.handle_bg_event(
                    BgEvent::Tier1PluginDone {
                        req_seq: 0,
                        block_id: None,
                        plugin_id: "piclist".into(),
                        result: PluginResult::View {
                            title: "PicList Server Status".into(),
                            view: DeclarativeView::Kv { items: vec![] },
                        },
                        server_applied: false,
                    },
                    window,
                    cx,
                );
                assert!(this.plugins.tier1_plugin_outputs.contains_key("blk-md"));

                // Esc dismisses the attached View first, THEN second Esc blurs focused_block_id.
                this.handle_dismiss_top_overlay(window, cx);
                assert!(!this.plugins.tier1_plugin_outputs.contains_key("blk-md"));
                assert_eq!(this.blocks.focused_block_id.as_deref(), Some("blk-md"));
                this.handle_dismiss_top_overlay(window, cx);
                assert_eq!(this.blocks.focused_block_id, None);

                // 6) BlockDeleted & switch_buffer clear all plugin state cleanly.
                this.plugins.tier1_plugin_outputs.insert(
                    "blk-json".into(),
                    ("calc".into(), PluginResult::Gutter { annotations: vec![] }),
                );
                this.plugins.diff_raw_overrides.insert("blk-json".into(), true);
                this.plugins.expanded_outputs.insert("blk-json".into(), true);
                this.handle_bg_event(
                    BgEvent::BlockDeleted {
                        block_id: "blk-json".into(),
                    },
                    window,
                    cx,
                );
                assert!(!this.plugins.tier1_plugin_outputs.contains_key("blk-json"));
                assert!(!this.plugins.diff_raw_overrides.contains_key("blk-json"));
                assert!(!this.plugins.expanded_outputs.contains_key("blk-json"));

                this.plugins.tier1_plugin_outputs.insert(
                    "blk-md".into(),
                    ("calc".into(), PluginResult::Gutter { annotations: vec![] }),
                );
                this.switch_buffer("buf-2".into(), cx);
                assert!(this.plugins.tier1_plugin_outputs.is_empty());
            });
            window.render_frame(cx);
        })
        .unwrap();

        let _ = std::fs::remove_dir_all(&dir);
    }
}
