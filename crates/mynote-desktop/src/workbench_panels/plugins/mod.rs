//! Plugin Manager state model, actions contract, and top-level panel layout.
//! Submodules keep every file well under 600 prod LOC (`ARCH-16`):
//! - `catalog_list.rs`: modal chrome (header, dir bar, diagnostics, search) + flat sidebar list
//! - `detail_form.rs`: Basic/Advanced progressive-disclosure option form + semantic controls
//! - `detail_header.rs`: detail header card and usage guide card

use std::cell::RefCell;
use std::collections::BTreeSet;

use gpui_kit::component::Icon;
use gpui_kit::{Div, Hsla};

use super::*;
use crate::i18n::CopyStrings;
use crate::protocol::PluginSummaryDto;

mod catalog_list;
mod detail_form;
mod detail_header;

/// Parse a user-entered `PluginOptionKind::Number` string strictly:
/// - Empty / whitespace -> `Ok(None)` (unset key to fall back to default)
/// - Valid integer or finite decimal -> `Ok(Some(serde_json::Value::Number(..)))`
/// - Non-numeric / non-finite input -> `Err(...)` (blocks Save and shows inline validation error)
pub fn parse_numeric_option_input(raw: &str) -> Result<Option<serde_json::Value>, &'static str> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    if let Ok(i) = trimmed.parse::<i64>() {
        return Ok(Some(serde_json::Value::from(i)));
    }
    if let Ok(f) = trimmed.parse::<f64>()
        && f.is_finite()
        && let Some(num) = serde_json::Number::from_f64(f)
    {
        return Ok(Some(serde_json::Value::Number(num)));
    }
    Err("invalid number")
}

/// Shared compact badge primitive to avoid repetitive GPUI builder chains across submodules.
pub(super) fn compact_badge(bg: Hsla, fg: Hsla, radius: f32) -> Div {
    div()
        .px_1p5()
        .py_0p5()
        .rounded(px(radius))
        .bg(bg)
        .text_xs()
        .text_color(fg)
}

pub(super) fn current_live_option_value(
    opt: &PluginOptionSpec,
    state: &PluginManagerState,
    item: &PluginCatalogItem,
    actions: &PluginManagerActions,
    cx: &App,
) -> Option<serde_json::Value> {
    match opt.kind {
        PluginOptionKind::String | PluginOptionKind::Number => actions
            .option_inputs
            .get(&opt.key)
            .map(|inp| serde_json::Value::String(inp.read(cx).value().to_string()))
            .or_else(|| {
                state
                    .draft_values
                    .get(&opt.key)
                    .or_else(|| item.effective_values.get(&opt.key))
                    .or(opt.default_value.as_ref())
                    .cloned()
            }),
        PluginOptionKind::Boolean => state
            .draft_values
            .get(&opt.key)
            .or_else(|| item.effective_values.get(&opt.key))
            .or(opt.default_value.as_ref())
            .cloned(),
        PluginOptionKind::Secret => actions.secret_inputs.get(&opt.key).and_then(|inp| {
            let raw = inp.read(cx).value().to_string();
            (!raw.trim().is_empty()).then_some(serde_json::Value::String(raw))
        }),
    }
}

pub(super) fn live_string_for_control(
    opt: &PluginOptionSpec,
    live_val: Option<&serde_json::Value>,
) -> String {
    live_val
        .or(opt.default_value.as_ref())
        .map(|v| match v {
            serde_json::Value::String(s) => s.clone(),
            serde_json::Value::Null => String::new(),
            other => other.to_string(),
        })
        .unwrap_or_default()
}

pub(super) struct SaveFormSnapshot {
    pub pid: String,
    pub opt_specs: Vec<PluginOptionSpec>,
    pub draft_vals: BTreeMap<String, serde_json::Value>,
    pub draft_secs: BTreeMap<String, String>,
    pub unset_keys: Vec<String>,
    pub opt_inputs: BTreeMap<String, Entity<InputState>>,
    pub sec_inputs: BTreeMap<String, Entity<InputState>>,
    pub is_zh: bool,
}

impl SaveFormSnapshot {
    pub(super) fn collect_validated(
        &self,
        cx: &App,
    ) -> Result<
        (
            BTreeMap<String, serde_json::Value>,
            BTreeMap<String, String>,
            Vec<String>,
        ),
        String,
    > {
        let mut vals = self.draft_vals.clone();
        let mut next_unset = self.unset_keys.clone();
        for spec in &self.opt_specs {
            let Some(inp) = self.opt_inputs.get(&spec.key) else {
                continue;
            };
            let raw = inp.read(cx).value().to_string();
            let trimmed = raw.trim();
            match spec.kind {
                PluginOptionKind::String => {
                    vals.insert(spec.key.clone(), serde_json::Value::String(trimmed.to_string()));
                }
                PluginOptionKind::Number => match parse_numeric_option_input(&raw) {
                    Ok(None) => {
                        vals.remove(&spec.key);
                        if !next_unset.contains(&spec.key) {
                            next_unset.push(spec.key.clone());
                        }
                    }
                    Ok(Some(num_val)) => {
                        next_unset.retain(|k| k != &spec.key);
                        vals.insert(spec.key.clone(), num_val);
                    }
                    Err(_) => {
                        let (lbl, _, _) = localized_plugin_option_meta(&self.pid, spec, self.is_zh);
                        return Err(if self.is_zh {
                            format!("「{lbl}」需要输入有效数字，当前值：{trimmed}")
                        } else {
                            format!("'{lbl}' must be a valid number, got: {trimmed}")
                        });
                    }
                },
                _ => {}
            }
        }
        let mut secs = self.draft_secs.clone();
        for (k, inp) in &self.sec_inputs {
            let raw = inp.read(cx).value().to_string();
            if !raw.is_empty() {
                secs.insert(k.clone(), raw);
            }
        }
        Ok((vals, secs, next_unset))
    }
}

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
    pub saving_options: bool,
    pub status_message: Option<String>,
    pub error_message: Option<String>,
    /// Plugin IDs whose collapsed Advanced options section is currently expanded in-place.
    pub advanced_expanded: Rc<RefCell<BTreeSet<String>>>,
    /// Client-side form validation error set on Save click (e.g. invalid Number field).
    pub validation_error: Rc<RefCell<Option<String>>>,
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
            self.set_validation_error(None);
        }
    }

    pub fn select_plugin(&mut self, plugin_id: &str) {
        self.clear_draft_secrets();
        self.unset_keys.clear();
        self.error_message = None;
        self.set_validation_error(None);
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

    pub fn is_advanced_expanded(&self, plugin_id: &str) -> bool {
        self.advanced_expanded.borrow().contains(plugin_id)
    }

    pub fn toggle_advanced_expanded(&self, plugin_id: &str) -> bool {
        let mut set = self.advanced_expanded.borrow_mut();
        if set.contains(plugin_id) {
            set.remove(plugin_id);
            false
        } else {
            set.insert(plugin_id.to_string());
            true
        }
    }

    pub fn set_validation_error(&self, err: Option<String>) {
        *self.validation_error.borrow_mut() = err;
    }

    pub fn effective_error_message(&self) -> Option<String> {
        self.validation_error
            .borrow()
            .clone()
            .or_else(|| self.error_message.clone())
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
    pub on_copy_dir: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub search_input: Option<Entity<InputState>>,
    pub option_inputs: BTreeMap<String, Entity<InputState>>,
    pub secret_inputs: BTreeMap<String, Entity<InputState>>,
}

/// Unified runtime badge text + vault-safe flag shared by both the catalog sidebar and detail header.
pub(super) fn runtime_badge_label(summary: &PluginSummaryDto, s: &CopyStrings) -> (&'static str, bool) {
    let is_exec = summary.runtime.eq_ignore_ascii_case("exec");
    let is_vault_safe = summary.tier2_capable && !is_exec;
    let label = if is_vault_safe {
        s.plugins_runtime_vault_safe
    } else if is_exec {
        s.plugins_runtime_local_tool
    } else {
        s.plugins_runtime_standard_sandbox
    };
    (label, is_vault_safe)
}

#[derive(IntoElement)]
pub(super) struct PluginManagerPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: PluginManagerState,
    pub(super) actions: PluginManagerActions,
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

        let chrome = catalog_list::render_panel_chrome(id_seed, &state, &actions, &pal, &mono_font, s);
        let catalog_col =
            catalog_list::render_catalog_list(id_seed, &state, &actions, &pal, &mono_font, s, is_zh);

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

        let inline_notice = render_inline_notice_banner(&state, &pal);

        if let Some(item) = state.selected_plugin() {
            let pid = item.summary.id.clone();
            let bi_guide = builtin_plugin_guide(&pid, is_zh);
            let (display_name, display_desc) = localized_plugin_title_and_desc(
                &item.summary.id,
                &item.summary.name,
                item.summary.description.as_deref(),
                is_zh,
            );

            detail_col = detail_col.child(detail_header::render_plugin_header_card(
                id_seed,
                item,
                &state,
                &actions,
                &display_name,
                display_desc.as_deref(),
                &pal,
                &mono_font,
                s,
                is_zh,
            ));

            if let Some(notice) = inline_notice {
                detail_col = detail_col.child(notice);
            }

            // Options & Secrets sit ABOVE Usage Guide so essential config stays above the fold.
            detail_col = detail_col.child(detail_form::render_options_section(
                id_seed, item, &state, &actions, &pal, &mono_font, s, is_zh, cx,
            ));

            if !bi_guide.is_empty() {
                detail_col = detail_col.child(detail_header::render_usage_guide_card(&bi_guide, &pal, is_zh));
            }
        } else {
            if let Some(notice) = inline_notice {
                detail_col = detail_col.child(notice);
            }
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
            .gap_2p5()
            .child(chrome)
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

fn render_inline_notice_banner(state: &PluginManagerState, pal: &EditorialPalette) -> Option<AnyElement> {
    let (msg, bg, fg, icon) = if let Some(err) = state.effective_error_message() {
        (err, pal.red_soft, pal.red, IconName::TriangleAlert)
    } else {
        let ok = state.status_message.clone()?;
        (ok, pal.green_soft, pal.green, IconName::ShieldCheck)
    };
    Some(
        div()
            .w_full()
            .flex()
            .items_center()
            .gap_1p5()
            .px_2p5()
            .py_2()
            .rounded(px(8.0))
            .bg(bg)
            .border_1()
            .border_color(fg.opacity(0.4))
            .text_xs()
            .text_color(fg)
            .child(Icon::new(icon).with_size(px(13.0)).text_color(fg))
            .child(div().flex_1().min_w_0().child(msg))
            .into_any_element(),
    )
}
