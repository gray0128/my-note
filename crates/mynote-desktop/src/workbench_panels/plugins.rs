use super::*;

#[derive(Clone, Debug, Default)]
pub struct PluginManagerState {
    pub locale: crate::prefs::Locale,
    pub plugins_dir: Option<String>,
    pub catalog: Vec<PluginCatalogItem>,
    pub errors: Vec<PluginDiagnosticDto>,
    pub reactor_stats: BTreeMap<String, ReactorPluginStatsDto>,
    pub selected_plugin_id: Option<String>,
    pub search_query: String,
    pub draft_values: BTreeMap<String, serde_json::Value>,
    pub draft_secrets: BTreeMap<String, String>,
    pub unset_keys: Vec<String>,
    pub active_scenario_step: usize,
    pub scenario_preview_result: Option<PluginResult>,
    pub saving_options: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
}

impl PluginManagerState {
    pub fn apply_discovery_report(&mut self, report: &PluginDiscoveryReportDto) {
        self.plugins_dir = report.plugins_dir.clone();
        self.errors = report.errors.clone();
        self.reactor_stats = report.reactor_stats.clone();
        let existing_by_id: BTreeMap<String, PluginCatalogItem> = self
            .catalog
            .drain(..)
            .map(|c| (c.summary.id.clone(), c))
            .collect();
        self.catalog = report
            .plugins
            .iter()
            .cloned()
            .map(|summary| {
                let fresh = PluginCatalogItem::from(summary);
                if let Some(prev) = existing_by_id.get(&fresh.summary.id) {
                    PluginCatalogItem {
                        summary: fresh.summary,
                        options: if !prev.options.is_empty() {
                            prev.options.clone()
                        } else {
                            fresh.options
                        },
                        option_values: prev.option_values.clone(),
                        effective_values: prev.effective_values.clone(),
                        configured_secrets: if !fresh.configured_secrets.is_empty() {
                            fresh.configured_secrets
                        } else {
                            prev.configured_secrets.clone()
                        },
                        actions: fresh.actions,
                        scenarios: fresh.scenarios,
                    }
                } else {
                    fresh
                }
            })
            .collect();
        if self
            .selected_plugin_id
            .as_ref()
            .is_none_or(|sel| !self.catalog.iter().any(|c| &c.summary.id == sel))
        {
            self.selected_plugin_id = self.catalog.first().map(|c| c.summary.id.clone());
        }
    }

    pub fn apply_options_json(&mut self, plugin_id: &str, json: &serde_json::Value) {
        let Some(item) = self.catalog.iter_mut().find(|c| c.summary.id == plugin_id) else {
            return;
        };
        if let Some(schema_arr) = json.get("schema").and_then(|v| v.as_array()) {
            let parsed_opts = schema_arr
                .iter()
                .filter_map(|raw| {
                    let key = raw.get("key")?.as_str()?.to_string();
                    let label = raw
                        .get("label")
                        .and_then(|v| v.as_str())
                        .unwrap_or(&key)
                        .to_string();
                    let kind_str = raw
                        .get("kind")
                        .or_else(|| raw.get("type"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("string");
                    let kind = match kind_str {
                        "number" | "integer" => PluginOptionKind::Number,
                        "boolean" | "bool" => PluginOptionKind::Boolean,
                        "secret" => PluginOptionKind::Secret,
                        _ => PluginOptionKind::String,
                    };
                    Some(PluginOptionSpec {
                        key,
                        label,
                        description: raw
                            .get("description")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string),
                        kind,
                        required: raw.get("required").and_then(|v| v.as_bool()).unwrap_or(false),
                        default_value: raw.get("default").cloned(),
                    })
                })
                .collect::<Vec<_>>();
            if !parsed_opts.is_empty() {
                item.options = parsed_opts;
            }
        }
        if let Some(vals) = json.get("values").and_then(|v| v.as_object()) {
            item.option_values = vals.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        if let Some(eff) = json.get("effective_values").and_then(|v| v.as_object()) {
            item.effective_values = eff.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
        }
        if let Some(sec) = json.get("configured_secrets").and_then(|v| v.as_array()) {
            item.configured_secrets = sec
                .iter()
                .filter_map(|v| v.as_str().map(ToString::to_string))
                .collect();
        }
        if self.selected_plugin_id.as_deref() == Some(plugin_id) {
            self.draft_values = item.option_values.clone();
            self.clear_draft_secrets();
            self.unset_keys.clear();
        }
    }

    pub fn select_plugin(&mut self, plugin_id: &str) {
        self.clear_draft_secrets();
        self.unset_keys.clear();
        self.active_scenario_step = 0;
        self.scenario_preview_result = None;
        self.error_message = None;
        self.selected_plugin_id = Some(plugin_id.to_string());
        if let Some(item) = self.catalog.iter().find(|c| c.summary.id == plugin_id) {
            self.draft_values = item.option_values.clone();
        } else {
            self.draft_values.clear();
        }
    }

    pub fn selected_plugin(&self) -> Option<&PluginCatalogItem> {
        let id = self.selected_plugin_id.as_deref()?;
        self.catalog.iter().find(|c| c.summary.id == id)
    }

    pub fn clear_draft_secrets(&mut self) {
        for val in self.draft_secrets.values_mut() {
            val.zeroize();
        }
        self.draft_secrets.clear();
    }
}

impl Drop for PluginManagerState {
    fn drop(&mut self) {
        self.clear_draft_secrets();
    }
}

#[derive(Clone, Default)]
pub struct PluginManagerActions {
    pub on_select_plugin: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_refresh_catalog: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_bool_option: Option<Rc<dyn Fn(String, String, bool, &mut Window, &mut App)>>,
    pub on_save_options: Option<
        Rc<
            dyn Fn(
                String,
                BTreeMap<String, serde_json::Value>,
                BTreeMap<String, String>,
                Vec<String>,
                &mut Window,
                &mut App,
            ),
        >,
    >,
    pub on_unset_secret: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_execute_action: Option<Rc<dyn Fn(String, PluginSlot, String, &mut Window, &mut App)>>,
    pub on_scenario_step: Option<Rc<dyn Fn(String, usize, PluginScenarioStep, &mut Window, &mut App)>>,
    pub on_copy_dir: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub search_input: Option<Entity<InputState>>,
    pub option_inputs: BTreeMap<String, Entity<InputState>>,
    pub secret_inputs: BTreeMap<String, Entity<InputState>>,
}

#[derive(IntoElement)]
pub(super) struct PluginManagerPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: PluginManagerState,
    pub(super) actions: PluginManagerActions,
    pub(super) mermaid_cache: MermaidTextureCache,
    pub(super) security_audit: MarkdownSecurityAudit,
}

impl RenderOnce for PluginManagerPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let mono_font = cx.theme().mono_font_family.clone();
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let query_lower = state.search_query.trim().to_ascii_lowercase();
        let filtered_catalog: Vec<&PluginCatalogItem> = state
            .catalog
            .iter()
            .filter(|c| {
                if query_lower.is_empty() {
                    return true;
                }
                let (loc_name, loc_desc) = localized_plugin_title_and_desc(
                    &c.summary.id,
                    &c.summary.name,
                    c.summary.description.as_deref(),
                    is_zh,
                );
                c.summary.id.to_ascii_lowercase().contains(&query_lower)
                    || c.summary.name.to_ascii_lowercase().contains(&query_lower)
                    || c.summary
                        .description
                        .as_deref()
                        .unwrap_or("")
                        .to_ascii_lowercase()
                        .contains(&query_lower)
                    || loc_name.to_lowercase().contains(&query_lower)
                    || loc_desc
                        .as_deref()
                        .unwrap_or("")
                        .to_lowercase()
                        .contains(&query_lower)
            })
            .collect();

        let mut header_actions = div().flex().items_center().gap_1p5();
        if let Some(refresh_cb) = actions.on_refresh_catalog.clone() {
            header_actions = header_actions.child(
                UiButton::new(("pm-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.plugins_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("pm-close", id_seed),
                s.common_close,
                move |_, window, cx| close_cb(window, cx),
            ));
        }

        let header = div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .text_base()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.plugins_panel_title),
                    )
                    .child(
                        div()
                            .px_1p5()
                            .py_0p5()
                            .rounded(px(5.0))
                            .bg(pal.bg_inset)
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(format_count(s.plugins_found_chip, state.catalog.len())),
                    ),
            )
            .child(header_actions);

        let dir_row = state.plugins_dir.clone().map(|dir| {
            let copy_cb = actions.on_copy_dir.clone();
            let dir_copy = dir.clone();
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_2p5()
                .py_1()
                .rounded(px(8.0))
                .bg(pal.bg_inset)
                .border_1()
                .border_color(pal.border_subtle)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .font_family(mono_font.clone())
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(dir),
                )
                .child(
                    UiButton::new(("pm-copy-dir", id_seed))
                        .secondary()
                        .compact()
                        .icon(IconName::Copy)
                        .label(s.plugins_copy_dir)
                        .on_click(move |_, window, cx| {
                            cx.write_to_clipboard(ClipboardItem::new_string(dir_copy.clone()));
                            if let Some(ref cb) = copy_cb {
                                cb(dir_copy.clone(), window, cx);
                            }
                        }),
                )
        });

        let errors_banner = if state.errors.is_empty() {
            None
        } else {
            let mut err_col = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_1()
                .p_2p5()
                .rounded(px(8.0))
                .bg(pal.amber_soft)
                .border_1()
                .border_color(pal.vault_border)
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.amber)
                        .child(format_count(s.plugins_diag_heading, state.errors.len())),
                );
            for diag in state.errors.iter().take(4) {
                let who = diag.plugin_id.as_deref().unwrap_or(diag.manifest_path.as_str());
                err_col = err_col.child(
                    div()
                        .text_xs()
                        .text_color(pal.text_secondary)
                        .child(format!("· {who}: {}", diag.message)),
                );
            }
            Some(err_col)
        };

        let search_row = actions
            .search_input
            .as_ref()
            .map(|inp| Input::new(inp).small().cleanable(true));

        let notice_banner = state
            .error_message
            .as_ref()
            .map(|err| {
                div()
                    .w_full()
                    .p_2()
                    .rounded(px(8.0))
                    .bg(pal.red_soft)
                    .border_1()
                    .border_color(pal.red.opacity(0.4))
                    .text_xs()
                    .text_color(pal.red)
                    .child(err.clone())
            })
            .or_else(|| {
                state.status_message.as_ref().map(|msg| {
                    div()
                        .w_full()
                        .p_2()
                        .rounded(px(8.0))
                        .bg(pal.green_soft)
                        .border_1()
                        .border_color(pal.green.opacity(0.4))
                        .text_xs()
                        .text_color(pal.green)
                        .child(msg.clone())
                })
            });

        let mut catalog_col = div()
            .id(("pm-catalog-scroll", id_seed))
            .w(px(256.0))
            .flex_shrink_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_1p5()
            .pr_3()
            .pb_3()
            .border_r_1()
            .border_color(pal.border_subtle)
            .overflow_y_scrollbar();

        if filtered_catalog.is_empty() {
            catalog_col = catalog_col.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.plugins_empty_title))
                        .description(EmptyDescription::new().child(s.plugins_empty_desc)),
                ),
            );
        } else {
            for (idx, item) in filtered_catalog.iter().enumerate() {
                let selected = state.selected_plugin_id.as_deref() == Some(item.summary.id.as_str());
                let select_cb = actions.on_select_plugin.clone();
                let pid = item.summary.id.clone();
                let (display_name, _) = localized_plugin_title_and_desc(
                    &item.summary.id,
                    &item.summary.name,
                    item.summary.description.as_deref(),
                    is_zh,
                );
                let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
                let is_vault_safe = item.summary.tier2_capable && !is_exec;
                let runtime_label = if is_vault_safe {
                    if is_zh { "保险库安全" } else { "Vault Safe" }
                } else if is_exec {
                    if is_zh { "本机进程" } else { "Local Tool" }
                } else if is_zh {
                    "标准沙箱"
                } else {
                    "Sandbox"
                };

                catalog_col = catalog_col.child(
                    div()
                        .id(SharedString::from(format!("pm-item-{id_seed}-{idx}")))
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .p_2p5()
                        .rounded(px(R_INSET))
                        .bg(if selected { pal.bg_active } else { pal.bg_card })
                        .border_1()
                        .border_color(if selected { pal.border_focus } else { pal.border })
                        .shadow(shadow_card_rest(&pal))
                        .cursor_pointer()
                        .hover(move |s| s.bg(if selected { pal.bg_active } else { pal.bg_hover }))
                        .active(|a| a.bg(pal.bg_active))
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = select_cb {
                                cb(pid.clone(), window, cx);
                            }
                        })
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .text_xs()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text)
                                        .child(display_name),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .text_xs()
                                        .text_color(pal.text_muted)
                                        .font_features(tnum_features())
                                        .child(format!("v{}", item.summary.version)),
                                ),
                        )
                        .child(
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_1()
                                .text_xs()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .font_family(mono_font.clone())
                                        .text_color(pal.text_muted)
                                        .child(item.summary.id.clone()),
                                )
                                .child(
                                    div()
                                        .flex_shrink_0()
                                        .px_1p5()
                                        .py_0p5()
                                        .rounded(px(4.0))
                                        .bg(if is_vault_safe {
                                            pal.amber_soft
                                        } else {
                                            pal.bg_inset
                                        })
                                        .text_color(if is_vault_safe {
                                            pal.amber
                                        } else {
                                            pal.text_secondary
                                        })
                                        .child(runtime_label),
                                ),
                        ),
                );
            }
        }

        let detail_scroll_seed = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            id_seed.hash(&mut h);
            state.selected_plugin_id.hash(&mut h);
            h.finish()
        };
        let mut detail_col = div()
            .id(("pm-detail-scroll", detail_scroll_seed))
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_3()
            .pl_2()
            .pr_4()
            .pb_3()
            .overflow_y_scrollbar();

        if let Some(item) = state.selected_plugin() {
            let pid = item.summary.id.clone();
            let (_bi_actions, bi_scenarios, _) = builtin_plugin_metadata(&pid, is_zh);
            let bi_guide = builtin_plugin_guide(&pid, is_zh);
            let (display_name, display_desc) = localized_plugin_title_and_desc(
                &item.summary.id,
                &item.summary.name,
                item.summary.description.as_deref(),
                is_zh,
            );
            let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
            let is_vault_safe = item.summary.tier2_capable && !is_exec;
            let runtime_badge = if is_vault_safe {
                s.plugins_runtime_vault_safe
            } else if is_exec {
                s.plugins_runtime_local_tool
            } else {
                s.plugins_runtime_standard_sandbox
            };
            let mem_note = item
                .summary
                .memory_limit_bytes
                .map(|b| {
                    if is_zh {
                        format!(" · 内存上限 {}", format_bytes(b as u64))
                    } else {
                        format!(" · Memory cap {}", format_bytes(b as u64))
                    }
                })
                .unwrap_or_default();
            let scopes_line = if item.summary.scopes.is_empty() {
                None
            } else if is_zh {
                Some(format!("权限：{}", item.summary.scopes.join(", ")))
            } else {
                Some(format!("Scopes: {}", item.summary.scopes.join(", ")))
            };
            let reactor_line = state.reactor_stats.get(&pid).map(|st| {
                let err_suffix = st
                    .last_error_message
                    .as_deref()
                    .map(|m| {
                        if is_zh {
                            format!(" · 最近异常：{m}")
                        } else {
                            format!(" · Last error: {m}")
                        }
                    })
                    .unwrap_or_default();
                if is_zh {
                    format!(
                        "后台触发：{} 次（限流 {} 次）{}",
                        st.invocations, st.rate_limited, err_suffix
                    )
                } else {
                    format!(
                        "Background runs: {} ({} rate-limited){}",
                        st.invocations, st.rate_limited, err_suffix
                    )
                }
            });

            detail_col = detail_col.child(
                div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .gap_1p5()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(display_name),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(pal.bg_inset)
                                    .font_family(mono_font.clone())
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(item.summary.id.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .font_features(tnum_features())
                                    .child(format!("v{}", item.summary.version)),
                            )
                            .child(
                                div()
                                    .px_1p5()
                                    .py_0p5()
                                    .rounded(px(5.0))
                                    .bg(if is_vault_safe {
                                        pal.amber_soft
                                    } else {
                                        pal.bg_inset
                                    })
                                    .text_xs()
                                    .text_color(if is_vault_safe {
                                        pal.amber
                                    } else {
                                        pal.text_secondary
                                    })
                                    .child(runtime_badge),
                            ),
                    )
                    .when_some(display_desc.clone(), |d, desc| {
                        d.child(div().text_xs().text_color(pal.text_secondary).child(desc))
                    })
                    .child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .font_features(tnum_features())
                            .child(if is_zh {
                                format!(
                                    "能力槽位：{}{}",
                                    item.summary
                                        .slots
                                        .iter()
                                        .map(|sl| slot_label_for(*sl, true))
                                        .collect::<Vec<_>>()
                                        .join("、"),
                                    mem_note
                                )
                            } else {
                                format!(
                                    "Slots: {}{}",
                                    item.summary
                                        .slots
                                        .iter()
                                        .map(|sl| sl.as_str())
                                        .collect::<Vec<_>>()
                                        .join(", "),
                                    mem_note
                                )
                            }),
                    )
                    .when_some(scopes_line, |d, line| {
                        d.child(div().text_xs().text_color(pal.text_muted).child(line))
                    })
                    .when_some(reactor_line, |d, line| {
                        d.child(
                            div()
                                .text_xs()
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(line),
                        )
                    }),
            );

            // Contributed actions (deduplicated, with localized title + hover tooltip description)
            let deduped_actions = deduplicated_plugin_actions(&item.actions);
            if !deduped_actions.is_empty() {
                let mut act_row = div().w_full().flex().flex_wrap().gap_1p5();
                for (a_idx, act) in deduped_actions.iter().enumerate() {
                    let exec_cb = actions.on_execute_action.clone();
                    let act_pid = pid.clone();
                    let slot = act.slot;
                    let act_id = act.action_id.clone();
                    let meta = localized_plugin_action_meta(
                        &pid,
                        slot,
                        &act_id,
                        &act.title,
                        &act.languages,
                        display_desc.as_deref(),
                        is_zh,
                    );
                    act_row = act_row.child(
                        UiButton::new(SharedString::from(format!("pm-act-{id_seed}-{a_idx}")))
                            .secondary()
                            .compact()
                            .label(format!("[{}] {}", meta.slot_label, meta.title))
                            .tooltip(meta.description)
                            .on_click(move |_, window, cx| {
                                if let Some(ref cb) = exec_cb {
                                    cb(act_pid.clone(), slot, act_id.clone(), window, cx);
                                }
                            }),
                    );
                }
                detail_col = detail_col.child(
                    div()
                        .w_full()
                        .flex()
                        .flex_col()
                        .gap_1p5()
                        .child(
                            div()
                                .text_xs()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_secondary)
                                .child(if is_zh { "可执行动作" } else { "Actions" }),
                        )
                        .child(act_row),
                );
            }

            if !bi_guide.is_empty() {
                let mut guide_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .text_xs()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_secondary)
                            .child(if is_zh { "使用说明" } else { "Usage Guide" }),
                    );
                for (g_title, g_body) in bi_guide {
                    guide_box = guide_box.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_0p5()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(g_title),
                            )
                            .child(div().text_xs().text_color(pal.text_muted).child(g_body)),
                    );
                }
                detail_col = detail_col.child(guide_box);
            }

            // Options & Secrets
            let mut opts_section = div()
                .w_full()
                .flex()
                .flex_col()
                .gap_2()
                .p_3()
                .rounded(px(R_INSET))
                .bg(pal.bg_card)
                .border_1()
                .border_color(pal.border)
                .shadow(shadow_card_rest(&pal))
                .child(
                    div()
                        .text_xs()
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_secondary)
                        .child(s.plugins_section_options),
                );

            if item.options.is_empty() {
                opts_section = opts_section.child(
                    div()
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(s.plugins_options_empty),
                );
            } else {
                for (o_idx, opt) in item.options.iter().enumerate() {
                    let key = opt.key.clone();
                    let (opt_label, opt_desc, _) = localized_plugin_option_meta(&pid, opt, is_zh);
                    let req_suffix = if opt.required {
                        if is_zh { " · 必填" } else { " · Required" }
                    } else if is_zh {
                        " · 选填"
                    } else {
                        " · Optional"
                    };
                    let current_val = state
                        .draft_values
                        .get(&key)
                        .or_else(|| item.effective_values.get(&key))
                        .or(opt.default_value.as_ref());

                    let row = match opt.kind {
                        PluginOptionKind::Boolean => {
                            let checked = current_val.and_then(|v| v.as_bool()).unwrap_or(false);
                            let toggle_cb = actions.on_toggle_bool_option.clone();
                            let t_pid = pid.clone();
                            let t_key = key.clone();
                            div()
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_between()
                                .gap_2()
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_0p5()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(opt_label),
                                        )
                                        .when_some(opt_desc, |d, desc| {
                                            d.child(div().text_xs().text_color(pal.text_muted).child(desc))
                                        }),
                                )
                                .child(
                                    div().flex_shrink_0().child(
                                        Switch::new(SharedString::from(format!(
                                            "pm-opt-bool-{id_seed}-{o_idx}"
                                        )))
                                        .small()
                                        .checked(checked)
                                        .on_change(
                                            move |val, window, cx| {
                                                if let Some(ref cb) = toggle_cb {
                                                    cb(t_pid.clone(), t_key.clone(), *val, window, cx);
                                                }
                                            },
                                        ),
                                    ),
                                )
                        }
                        PluginOptionKind::Secret => {
                            let is_configured = item.configured_secrets.iter().any(|k| k == &key);
                            let unset_cb = actions.on_unset_secret.clone();
                            let u_pid = pid.clone();
                            let u_key = key.clone();
                            let sec_input = actions.secret_inputs.get(&key).cloned();

                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(if is_zh {
                                                    format!("{opt_label}{req_suffix} (密钥)")
                                                } else {
                                                    format!("{opt_label}{req_suffix} (Secret)")
                                                }),
                                        )
                                        .child(
                                            div()
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .child(
                                                    div()
                                                        .text_xs()
                                                        .text_color(if is_configured {
                                                            pal.green
                                                        } else {
                                                            pal.text_muted
                                                        })
                                                        .child(if is_configured {
                                                            s.plugins_secret_configured
                                                        } else {
                                                            s.plugins_secret_unset
                                                        }),
                                                )
                                                .when_else(
                                                    is_configured,
                                                    |d| {
                                                        d.child(
                                                            UiButton::new(SharedString::from(format!(
                                                                "pm-unset-{id_seed}-{o_idx}"
                                                            )))
                                                            .danger_ghost()
                                                            .compact()
                                                            .label(s.plugins_clear_secret)
                                                            .on_click(move |_, window, cx| {
                                                                if let Some(ref cb) = unset_cb {
                                                                    cb(
                                                                        u_pid.clone(),
                                                                        u_key.clone(),
                                                                        window,
                                                                        cx,
                                                                    );
                                                                }
                                                            }),
                                                        )
                                                    },
                                                    |d| d,
                                                ),
                                        ),
                                )
                                .when_some(sec_input.as_ref(), |d, inp| {
                                    d.child(Input::new(inp).small().cleanable(true))
                                })
                                .when_some(opt_desc, |d, desc| {
                                    d.child(div().text_xs().text_color(pal.text_muted).child(desc))
                                })
                        }
                        PluginOptionKind::String | PluginOptionKind::Number => {
                            let opt_input = actions.option_inputs.get(&key).cloned();
                            let display_val = current_val
                                .map(|v| match v {
                                    serde_json::Value::String(s) => s.clone(),
                                    serde_json::Value::Null => String::new(),
                                    other => other.to_string(),
                                })
                                .unwrap_or_default();
                            let has_val = !display_val.trim().is_empty();

                            div()
                                .w_full()
                                .flex()
                                .flex_col()
                                .gap_1()
                                .child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text)
                                                .child(format!("{opt_label}{req_suffix}")),
                                        )
                                        .when(has_val, |d| {
                                            d.child(
                                                div()
                                                    .font_family(mono_font.clone())
                                                    .text_xs()
                                                    .text_color(pal.text_muted)
                                                    .font_features(tnum_features())
                                                    .child(if is_zh {
                                                        format!("当前: {display_val}")
                                                    } else {
                                                        format!("Current: {display_val}")
                                                    }),
                                            )
                                        }),
                                )
                                .when_some(opt_input.as_ref(), |d, inp| {
                                    d.child(Input::new(inp).small().cleanable(true))
                                })
                                .when_some(opt_desc, |d, desc| {
                                    d.child(div().text_xs().text_color(pal.text_muted).child(desc))
                                })
                        }
                    };
                    opts_section = opts_section.child(row);
                }

                if let Some(save_cb) = actions.on_save_options.clone() {
                    let s_pid = pid.clone();
                    let draft_vals = state.draft_values.clone();
                    let draft_secs = state.draft_secrets.clone();
                    let unset_keys = state.unset_keys.clone();
                    let opt_inputs = actions.option_inputs.clone();
                    let sec_inputs = actions.secret_inputs.clone();
                    let opt_specs = item.options.clone();
                    let saving = state.saving_options;

                    opts_section = opts_section.child(
                        div().w_full().flex().justify_end().child(
                            UiButton::new(("pm-save-opts", id_seed))
                                .primary()
                                .medium()
                                .loading(saving)
                                .label(if saving {
                                    if is_zh { "保存中..." } else { "Saving..." }
                                } else {
                                    s.plugins_save_options
                                })
                                .on_click(move |_, window, cx| {
                                    let mut vals = draft_vals.clone();
                                    let mut next_unset = unset_keys.clone();
                                    for spec in &opt_specs {
                                        if let Some(inp) = opt_inputs.get(&spec.key) {
                                            let raw = inp.read(cx).value().to_string();
                                            let trimmed = raw.trim();
                                            match spec.kind {
                                                PluginOptionKind::String => {
                                                    vals.insert(
                                                        spec.key.clone(),
                                                        serde_json::Value::String(trimmed.to_string()),
                                                    );
                                                }
                                                PluginOptionKind::Number => {
                                                    if trimmed.is_empty() {
                                                        vals.remove(&spec.key);
                                                        if !next_unset.contains(&spec.key) {
                                                            next_unset.push(spec.key.clone());
                                                        }
                                                    } else {
                                                        next_unset.retain(|k| k != &spec.key);
                                                        let parsed = trimmed
                                                            .parse::<i64>()
                                                            .map(serde_json::Value::from)
                                                            .or_else(|_| {
                                                                trimmed
                                                                    .parse::<f64>()
                                                                    .ok()
                                                                    .and_then(serde_json::Number::from_f64)
                                                                    .map(serde_json::Value::Number)
                                                                    .ok_or(())
                                                            })
                                                            .unwrap_or_else(|_| {
                                                                serde_json::Value::String(raw)
                                                            });
                                                        vals.insert(spec.key.clone(), parsed);
                                                    }
                                                }
                                                _ => {}
                                            }
                                        }
                                    }
                                    let mut secs = draft_secs.clone();
                                    for (k, inp) in &sec_inputs {
                                        let raw = inp.read(cx).value().to_string();
                                        if !raw.is_empty() {
                                            secs.insert(k.clone(), raw);
                                        }
                                    }
                                    save_cb(s_pid.clone(), vals, secs, next_unset, window, cx);
                                }),
                        ),
                    );
                }
            }
            detail_col = detail_col.child(opts_section);

            // 3-step scenario 试玩
            if !item.scenarios.is_empty() {
                let active_step = state
                    .active_scenario_step
                    .min(item.scenarios.len().saturating_sub(1));
                let mut scen_box = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_3()
                    .rounded(px(R_INSET))
                    .bg(pal.bg_card)
                    .border_1()
                    .border_color(pal.border)
                    .shadow(shadow_card_rest(&pal))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_secondary)
                                    .child(s.plugins_demo_title),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .font_features(tnum_features())
                                    .child(if is_zh {
                                        format!("步骤 {} / {}", active_step + 1, item.scenarios.len())
                                    } else {
                                        format!("Step {} / {}", active_step + 1, item.scenarios.len())
                                    }),
                            ),
                    );

                let scen_list: &[PluginScenarioStep] = if !bi_scenarios.is_empty() {
                    &bi_scenarios
                } else {
                    &item.scenarios
                };
                for (s_idx, step) in scen_list.iter().enumerate() {
                    let is_current = s_idx == active_step;
                    let step_cb = actions.on_scenario_step.clone();
                    let s_pid = pid.clone();
                    let step_clone = step.clone();

                    scen_box = scen_box.child(
                        div()
                            .w_full()
                            .flex()
                            .flex_col()
                            .gap_1p5()
                            .p_2p5()
                            .rounded(px(8.0))
                            .bg(if is_current { pal.bg_inset } else { pal.bg_elev })
                            .border_1()
                            .border_color(if is_current {
                                pal.border_focus
                            } else {
                                pal.border_subtle
                            })
                            .child(
                                div()
                                    .w_full()
                                    .flex()
                                    .items_center()
                                    .justify_between()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_xs()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text)
                                            .child(step.title.clone()),
                                    )
                                    .child(
                                        UiButton::new(SharedString::from(format!(
                                            "pm-scen-{id_seed}-{s_idx}"
                                        )))
                                        .tone(if is_current {
                                            ActionTone::Primary
                                        } else {
                                            ActionTone::Secondary
                                        })
                                        .compact()
                                        .label(match s_idx {
                                            0 => s.plugins_demo_step_load,
                                            1 => s.plugins_demo_step_run,
                                            _ => s.plugins_demo_step_exec,
                                        })
                                        .on_click(
                                            move |_, window, cx| {
                                                if let Some(ref cb) = step_cb {
                                                    cb(s_pid.clone(), s_idx, step_clone.clone(), window, cx);
                                                }
                                            },
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(pal.text_muted)
                                    .child(step.description.clone()),
                            )
                            .when_else(
                                is_current,
                                |d| {
                                    d.child(
                                        div()
                                            .w_full()
                                            .p_2()
                                            .rounded(px(6.0))
                                            .bg(pal.bg_card)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .font_family(mono_font.clone())
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(step.sample_content.clone()),
                                    )
                                },
                                |d| d,
                            ),
                    );
                }

                if let Some(ref preview_res) = state.scenario_preview_result {
                    scen_box = scen_box.child(render_declarative_plugin_result(
                        id_seed + 99,
                        &pid,
                        preview_res,
                        self.mermaid_cache,
                        self.security_audit,
                        state.locale,
                    ));
                }

                detail_col = detail_col.child(scen_box);
            }
        } else {
            detail_col = detail_col.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.plugins_select_title))
                        .description(EmptyDescription::new().child(s.plugins_select_desc)),
                ),
            );
        }

        div()
            .debug_selector(|| "plugin-manager-panel".to_string())
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .overflow_hidden()
            .p_4()
            .gap_3()
            .child(header)
            .when_some(dir_row, |d, r| d.child(r))
            .when_some(errors_banner, |d, e| d.child(e))
            .when_some(search_row, |d, s| d.child(s))
            .when_some(notice_banner, |d, n| d.child(n))
            .child(
                div()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .flex()
                    .gap_2p5()
                    .child(catalog_col)
                    .child(detail_col),
            )
            .into_any_element()
    }
}
