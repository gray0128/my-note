use super::*;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CommandPaletteAction {
    NewBlock,
    NewBuffer,
    OpenBufferSwitcher,
    ToggleFindBar,
    ToggleSidebar,
    ToggleClipboard,
    OpenHistory,
    OpenTrash,
    OpenDevices,
    OpenPlugins,
    ShareFocusedBlock,
    OpenSharesManager,
    OpenShortcuts,
    ToggleVault,
    FormatFocusedBlock,
    CopyFocusedBlock,
    CopyFocusedBlockId,
    CycleViewMode,
    ToggleBlockSplitMode,
    SetBlockModeSource,
    SetBlockModeSplit,
    SetBlockModePreview,
    CycleLineNumbers,
    ToggleCollapseBlock,
    CollapseAllBlocks,
    ExpandAllBlocks,
    FoldAllBlock,
    UnfoldAllBlock,
    FoldBlockLevel(usize),
    ToggleReaderMode,
    ToggleQuickCapture,
    AddSelectionToDefaultBuffer,
    OpenLanguagePicker,
    MoveBlockToBuffer,
    TriggerSyncNow,
    SwitchTheme(ThemePreference),
    SwitchPalette(ThemePalette),
    ToggleLocale,
    ToggleVimMode,
    InvokePlugin {
        plugin_id: String,
        slot: PluginSlot,
        action_id: String,
        requires_vault: bool,
    },
}

#[derive(Clone, Debug)]
pub struct CommandPaletteEntry {
    pub id: String,
    pub group: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub plugin_tag: Option<String>,
    pub search_keywords: String,
    pub shortcut: Option<String>,
    pub badge: Option<String>,
    pub disabled_reason: Option<String>,
    pub action: CommandPaletteAction,
}

#[derive(Clone, Debug, Default)]
pub struct CommandPaletteState {
    pub query: String,
    pub selected_index: usize,
    pub entries: Vec<CommandPaletteEntry>,
}

impl CommandPaletteState {
    pub fn filtered_entries(&self) -> Vec<(usize, &CommandPaletteEntry)> {
        let q = self.query.trim();
        let mut ranked: Vec<(u32, usize, &CommandPaletteEntry)> = self
            .entries
            .iter()
            .enumerate()
            .filter_map(|(ix, entry)| {
                if q.is_empty() {
                    return Some((1000u32.saturating_sub(ix as u32), ix, entry));
                }
                let title_m = match_buffer_name(&entry.title, q);
                let tag_m = entry
                    .plugin_tag
                    .as_deref()
                    .and_then(|tag| match_buffer_name(tag, q));
                let kw_m = (!entry.search_keywords.is_empty())
                    .then(|| match_buffer_name(&entry.search_keywords, q))
                    .flatten();
                let group_m = match_buffer_name(&entry.group, q);
                let sub_m = entry.subtitle.as_deref().and_then(|s| match_buffer_name(s, q));
                let best = [
                    title_m.map(|m| m.score + 50),
                    tag_m.map(|m| m.score + 30),
                    kw_m.map(|m| m.score + 20),
                    sub_m.map(|m| m.score + 10),
                    group_m.map(|m| m.score),
                ]
                .into_iter()
                .flatten()
                .max()?;
                Some((best, ix, entry))
            })
            .collect();
        if !q.is_empty() {
            ranked.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        ranked.into_iter().map(|(_, ix, entry)| (ix, entry)).collect()
    }

    pub fn clamp_selection(&mut self) {
        let filtered = self.filtered_entries();
        let len = filtered.len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        if self.selected_index >= len || filtered[self.selected_index].1.disabled_reason.is_some() {
            self.selected_index = filtered
                .iter()
                .position(|(_, e)| e.disabled_reason.is_none())
                .unwrap_or(0);
        }
    }

    pub fn step_selection(&mut self, dir: isize) {
        let filtered = self.filtered_entries();
        let len = filtered.len();
        if len == 0 {
            self.selected_index = 0;
            return;
        }
        let mut idx = self.selected_index.min(len - 1);
        for _ in 0..len {
            idx = if dir >= 0 {
                (idx + 1) % len
            } else if idx == 0 {
                len - 1
            } else {
                idx - 1
            };
            if filtered[idx].1.disabled_reason.is_none() {
                self.selected_index = idx;
                return;
            }
        }
        self.selected_index = idx;
    }

    /// Compute the exact child index inside `#command-palette-scroll` for `selected_index`,
    /// accounting for group header dividers inserted before each new group.
    pub fn selected_list_child_index(&self) -> Option<usize> {
        let filtered = self.filtered_entries();
        if filtered.is_empty() || self.selected_index >= filtered.len() {
            return None;
        }
        let mut child_idx = 0usize;
        let mut last_group: Option<&str> = None;
        for (pos, (_, entry)) in filtered.into_iter().enumerate() {
            if last_group != Some(entry.group.as_str()) {
                last_group = Some(entry.group.as_str());
                child_idx += 1;
            }
            if pos == self.selected_index {
                return Some(child_idx);
            }
            child_idx += 1;
        }
        None
    }

    pub fn scroll_selected_into_view(&self, handle: &gpui_kit::ScrollHandle) {
        if let Some(child_idx) = self.selected_list_child_index() {
            handle.scroll_to_item(child_idx);
        }
    }
}

pub(crate) const COMMAND_TOOLTIP_SHOW_DELAY: Duration = Duration::from_millis(220);
pub(crate) const COMMAND_TOOLTIP_MAX_WIDTH: f32 = 300.0;

struct CommandDescriptionTooltip {
    title: SharedString,
    description: SharedString,
    disabled_reason: Option<SharedString>,
}

impl Render for CommandDescriptionTooltip {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let has_title = !self.title.trim().is_empty();
        let has_desc = !self.description.trim().is_empty();
        let disabled_reason = self
            .disabled_reason
            .as_ref()
            .filter(|r| !r.trim().is_empty() && r.as_ref() != self.description.as_ref())
            .cloned();

        div().child(
            gpui_kit::base::Tooltip::new("cmd-desc-tooltip")
                .m_2()
                .max_w(px(COMMAND_TOOLTIP_MAX_WIDTH))
                .flex()
                .flex_col()
                .px_2p5()
                .py_2()
                .rounded(px(9.0))
                .bg(pal.glass_surface)
                .shadow(shadow_popover(&pal))
                .font_family(cx.theme().font_family.clone())
                .text_xs()
                .child(
                    div()
                        .debug_selector(|| "cmd-desc-tooltip".to_string())
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .when(has_title, |el| {
                            el.child(
                                div()
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text)
                                    .child(self.title.clone()),
                            )
                        })
                        .when(has_desc, |el| {
                            el.child(
                                div()
                                    .text_color(pal.text_secondary)
                                    .child(self.description.clone()),
                            )
                        })
                        .when_some(disabled_reason, |el, reason| {
                            el.child(div().pt(px(1.0)).text_color(pal.amber).child(reason))
                        }),
                ),
        )
    }
}

pub(crate) fn build_command_description_tooltip(
    title: SharedString,
    description: SharedString,
    disabled_reason: Option<SharedString>,
    _window: &mut Window,
    cx: &mut App,
) -> AnyView {
    cx.new(|_| CommandDescriptionTooltip {
        title,
        description,
        disabled_reason,
    })
    .into()
}

#[derive(Clone, Debug, Default)]
pub struct BufferSwitcherState {
    pub query: String,
    pub selected_index: usize,
}

impl BufferSwitcherState {
    pub fn rank_buffers<'a>(&self, buffers: &'a [BufferDto]) -> Vec<(usize, &'a BufferDto)> {
        let q = self.query.trim();
        let mut matches: Vec<(u32, usize, &'a BufferDto)> = buffers
            .iter()
            .enumerate()
            .filter_map(|(ix, buf)| {
                if q.is_empty() {
                    return Some((1000u32.saturating_sub(ix as u32), ix, buf));
                }
                match_buffer_name(&buf.name, q).map(|m| (m.score, ix, buf))
            })
            .collect();
        if !q.is_empty() {
            matches.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        }
        matches.into_iter().map(|(_, ix, buf)| (ix, buf)).collect()
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FindMatch {
    pub block_id: String,
    pub byte_start: usize,
    pub byte_end: usize,
}

#[derive(Clone, Debug, Default)]
pub struct FindBarState {
    pub open: bool,
    pub replace_open: bool,
    pub case_sensitive: bool,
    pub query: String,
    pub replace_text: String,
    pub matches: Vec<FindMatch>,
    pub current_idx: usize,
    pub has_jumped: bool,
}

impl FindBarState {
    /// Scrub search queries and cached byte-offsets when Vault locks.
    pub fn scrub_on_vault_lock(&mut self) {
        self.query.clear();
        self.replace_text.clear();
        self.matches.clear();
        self.current_idx = 0;
        self.has_jumped = false;
        self.open = false;
        self.replace_open = false;
    }

    pub fn recompute<'a>(&mut self, blocks: impl IntoIterator<Item = (&'a str, &'a str)>) {
        self.matches.clear();
        self.has_jumped = false;
        let needle = self.query.as_str();
        if needle.is_empty() {
            self.current_idx = 0;
            return;
        }
        if self.case_sensitive {
            for (bid, text) in blocks {
                let mut start = 0;
                while let Some(pos) = text[start..].find(needle) {
                    let abs = start + pos;
                    self.matches.push(FindMatch {
                        block_id: bid.to_string(),
                        byte_start: abs,
                        byte_end: abs + needle.len(),
                    });
                    start = abs + needle.len().max(1);
                }
            }
        } else {
            let needle_lower = needle.to_lowercase();
            for (bid, text) in blocks {
                // Build a char-aligned map from lowered byte indices back to original byte indices
                // so multi-byte case expansions (e.g. 'İ' -> "i\u{307}") never slice mid-char.
                let mut text_lower = String::with_capacity(text.len());
                let mut orig_start_by_lower_byte: Vec<usize> = Vec::with_capacity(text.len() + 1);
                let mut orig_end_by_lower_byte: Vec<usize> = Vec::with_capacity(text.len() + 1);
                for (orig_idx, ch) in text.char_indices() {
                    let orig_end = orig_idx + ch.len_utf8();
                    for lch in ch.to_lowercase() {
                        let start_len = text_lower.len();
                        text_lower.push(lch);
                        for _ in start_len..text_lower.len() {
                            orig_start_by_lower_byte.push(orig_idx);
                            orig_end_by_lower_byte.push(orig_end);
                        }
                    }
                }
                let mut start = 0;
                while let Some(pos) = text_lower[start..].find(&needle_lower) {
                    let abs = start + pos;
                    let end = abs + needle_lower.len();
                    if abs < orig_start_by_lower_byte.len()
                        && end > abs
                        && end <= orig_end_by_lower_byte.len()
                    {
                        let orig_start = orig_start_by_lower_byte[abs];
                        let orig_end = orig_end_by_lower_byte[end - 1];
                        self.matches.push(FindMatch {
                            block_id: bid.to_string(),
                            byte_start: orig_start,
                            byte_end: orig_end,
                        });
                    }
                    let step = needle_lower.len().max(1);
                    let mut next = abs + step;
                    while next < text_lower.len() && !text_lower.is_char_boundary(next) {
                        next += 1;
                    }
                    start = next;
                    if start >= text_lower.len() {
                        break;
                    }
                }
            }
        }
        if self.matches.is_empty() || self.current_idx >= self.matches.len() {
            self.current_idx = 0;
        }
    }

    pub fn step_next(&mut self) -> Option<&FindMatch> {
        if self.matches.is_empty() {
            return None;
        }
        if !self.has_jumped {
            self.has_jumped = true;
            if self.current_idx >= self.matches.len() {
                self.current_idx = 0;
            }
            return self.matches.get(self.current_idx);
        }
        self.current_idx = (self.current_idx + 1) % self.matches.len();
        self.matches.get(self.current_idx)
    }

    pub fn step_prev(&mut self) -> Option<&FindMatch> {
        if self.matches.is_empty() {
            return None;
        }
        if !self.has_jumped {
            self.has_jumped = true;
            self.current_idx = self.matches.len() - 1;
            return self.matches.get(self.current_idx);
        }
        self.current_idx = if self.current_idx == 0 {
            self.matches.len() - 1
        } else {
            self.current_idx - 1
        };
        self.matches.get(self.current_idx)
    }
}

#[derive(Clone, Default)]
pub struct CommandPaletteActions {
    pub query_input: Option<Entity<InputState>>,
    pub scroll_handle: Option<gpui_kit::ScrollHandle>,
    pub plugin_count: usize,
    pub on_open_plugins: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_execute: Option<Rc<dyn Fn(CommandPaletteAction, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct BufferSwitcherActions {
    pub query_input: Option<Entity<InputState>>,
    pub on_select_buffer: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_create_buffer: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_rename_buffer: Option<Rc<dyn Fn(String, String, &mut Window, &mut App)>>,
    pub on_move_buffer: Option<Rc<dyn Fn(String, isize, &mut Window, &mut App)>>,
    pub on_delete_buffer: Option<Rc<dyn Fn(String, String, usize, &mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

#[derive(Clone, Default)]
pub struct FindBarActions {
    pub find_input: Option<Entity<InputState>>,
    pub replace_input: Option<Entity<InputState>>,
    pub on_prev: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_next: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_case: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_replace: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_replace_all: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
}

pub fn render_command_palette_modal(
    state: &CommandPaletteState,
    locale: Locale,
    actions: CommandPaletteActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let filtered = state.filtered_entries();

    let mut body = div().flex().flex_col().w_full();

    // Header search row
    let open_plugins_cb = actions.on_open_plugins.clone();
    let plugin_count = actions.plugin_count;
    let search_row = div()
        .flex()
        .items_center()
        .gap_2()
        .px_3()
        .py_2()
        .border_b_1()
        .border_color(pal.border_subtle)
        .child(div().text_sm().text_color(pal.text_muted).child(IconName::Search))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .when_some(actions.query_input.clone(), |el, input| {
                    el.child(Input::new(&input).appearance(false).cleanable(true))
                })
                .when(actions.query_input.is_none(), |el| {
                    el.child(
                        div()
                            .text_sm()
                            .text_color(pal.text_muted)
                            .child(s.cmd_filter_placeholder),
                    )
                }),
        )
        .when_some(open_plugins_cb, |el, cb| {
            let count_str = plugin_count.to_string();
            let label = format_placeholders(s.overlay_plugin_manager_count, &[("count", &count_str)]);
            el.child(
                UiButton::new("cmd-open-plugins")
                    .secondary()
                    .compact()
                    .label(label)
                    .on_click(move |_, window, cx| {
                        cb(window, cx);
                    }),
            )
        })
        .child(ui_keycap("Esc", &pal));
    body = body.child(search_row);

    let mut list = div()
        .id("command-palette-scroll")
        .flex()
        .flex_col()
        .max_h(px(364.0))
        .px_2()
        .pt_2()
        .pb_3()
        .pr_3()
        .gap(px(2.0));

    let q_trimmed = state.query.trim();
    if filtered.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_6()
                .text_sm()
                .text_color(pal.text_muted)
                .child(s.cmd_empty_filter),
        );
    } else {
        let mut last_group: Option<&str> = None;
        for (pos, (orig_ix, entry)) in filtered.into_iter().enumerate() {
            if last_group != Some(entry.group.as_str()) {
                last_group = Some(entry.group.as_str());
                list = list.child(
                    div()
                        .px_2()
                        .pt_2()
                        .pb_1()
                        .text_xs()
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(entry.group.clone()),
                );
            }
            let selected = pos == state.selected_index;
            let disabled = entry.disabled_reason.is_some();
            let act_clone = entry.action.clone();
            let on_exec = actions.on_execute.clone();
            let is_vault_safe_badge = entry
                .badge
                .as_deref()
                .is_some_and(|b| b == s.plugins_runtime_vault_safe);

            let title_segments = if q_trimmed.is_empty() {
                vec![crate::buffer_match::HighlightSegment {
                    text: entry.title.clone(),
                    highlighted: false,
                }]
            } else if let Some(m) = match_buffer_name(&entry.title, q_trimmed) {
                split_highlight_segments(&entry.title, &m.ranges)
            } else {
                vec![crate::buffer_match::HighlightSegment {
                    text: entry.title.clone(),
                    highlighted: false,
                }]
            };
            let mut title_el = div()
                .flex()
                .items_center()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap();
            for seg in title_segments {
                title_el = title_el.child(
                    div()
                        .text_sm()
                        .font_weight(if seg.highlighted || selected {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if disabled {
                            pal.text_muted
                        } else if seg.highlighted {
                            pal.accent
                        } else {
                            pal.text
                        })
                        .child(seg.text),
                );
            }

            let row_debug_id = entry.id.clone();
            let row = div()
                .id(("cmd-row", orig_ix))
                .debug_selector(move || format!("cmd-row:{row_debug_id}"))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .when(selected, |el| el.bg(pal.bg_active))
                .when(
                    entry.subtitle.is_some() || entry.disabled_reason.is_some(),
                    |el| {
                        let tip_title: SharedString = entry.title.clone().into();
                        let tip_desc: SharedString = entry.subtitle.clone().unwrap_or_default().into();
                        let tip_disabled: Option<SharedString> =
                            entry.disabled_reason.clone().map(Into::into);
                        el.tooltip_show_delay(COMMAND_TOOLTIP_SHOW_DELAY)
                            .tooltip(move |window, cx| {
                                build_command_description_tooltip(
                                    tip_title.clone(),
                                    tip_desc.clone(),
                                    tip_disabled.clone(),
                                    window,
                                    cx,
                                )
                            })
                    },
                )
                .when(!disabled, |el| {
                    el.cursor_pointer()
                        .when(!selected, |r| r.hover(|h| h.bg(pal.bg_hover)))
                        .active(|a| a.bg(pal.bg_active))
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = on_exec {
                                cb(act_clone.clone(), window, cx);
                            }
                        })
                })
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .min_w_0()
                                .child(title_el)
                                .when_some(entry.plugin_tag.clone(), |el, tag| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.bg_elev)
                                            .border_1()
                                            .border_color(pal.border_subtle)
                                            .text_xs()
                                            .text_color(pal.text_secondary)
                                            .child(tag),
                                    )
                                })
                                .when_some(entry.badge.clone(), |el, badge| {
                                    el.child(
                                        div()
                                            .flex_shrink_0()
                                            .px(px(6.0))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(if is_vault_safe_badge {
                                                pal.amber_soft
                                            } else {
                                                pal.bg_inset
                                            })
                                            .text_xs()
                                            .text_color(if is_vault_safe_badge {
                                                pal.amber
                                            } else {
                                                pal.text_muted
                                            })
                                            .child(badge),
                                    )
                                }),
                        )
                        .when(
                            entry.subtitle.is_some() || entry.disabled_reason.is_some(),
                            |el| {
                                el.child(
                                    div()
                                        .w_full()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .min_w_0()
                                        .when_some(entry.subtitle.clone(), |row, sub| {
                                            row.child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .overflow_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .text_xs()
                                                    .text_color(pal.text_muted)
                                                    .child(sub),
                                            )
                                        })
                                        .when_some(entry.disabled_reason.clone(), |row, reason| {
                                            row.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_xs()
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.amber)
                                                    .child(reason),
                                            )
                                        }),
                                )
                            },
                        ),
                )
                .child(
                    div()
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .gap_2()
                        .when_some(entry.shortcut.clone(), |el, sc| el.child(ui_keycap(sc, &pal))),
                );
            list = list.child(row);
        }
    }

    let list_el: AnyElement = if let Some(ref handle) = actions.scroll_handle {
        list.overflow_y_scroll()
            .track_scroll(handle)
            .vertical_scrollbar(handle)
            .into_any_element()
    } else {
        list.overflow_y_scrollbar().into_any_element()
    };

    body = body.child(list_el).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .child(s.overlay_cmd_footer),
    );
    render_modal_backdrop(
        "modal-command-palette",
        640.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_buffer_switcher_modal(
    state: &BufferSwitcherState,
    buffers: &[BufferDto],
    active_buffer_id: Option<&str>,
    locale: Locale,
    actions: BufferSwitcherActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let ranked = state.rank_buffers(buffers);
    let total_buffers = buffers.len();

    let mut body = div().flex().flex_col().w_full();

    // Search header
    body = body.child(
        div()
            .flex()
            .items_center()
            .gap_2()
            .px_3()
            .py_2()
            .border_b_1()
            .border_color(pal.border_subtle)
            .child(
                div()
                    .text_sm()
                    .text_color(pal.text_muted)
                    .child(IconName::BookOpen),
            )
            .child(
                div()
                    .flex_1()
                    .when_some(actions.query_input.clone(), |el, input| {
                        el.child(Input::new(&input).appearance(false).cleanable(true))
                    })
                    .when(actions.query_input.is_none(), |el| {
                        el.child(
                            div()
                                .text_sm()
                                .text_color(pal.text_muted)
                                .child(s.sidebar_filter_placeholder),
                        )
                    }),
            )
            .child(ui_keycap("Esc", &pal)),
    );

    let mut list = div()
        .id("buffer-switcher-scroll")
        .flex()
        .flex_col()
        .max_h(px(360.0))
        .overflow_y_scrollbar()
        .p_2()
        .gap(px(2.0));

    let q_trimmed = state.query.trim();
    if ranked.is_empty() && q_trimmed.is_empty() {
        list = list.child(
            div()
                .px_3()
                .py_6()
                .text_sm()
                .text_color(pal.text_muted)
                .child(s.sidebar_empty_filter),
        );
    } else {
        for (pos, (_ix, buf)) in ranked.iter().enumerate() {
            let is_active = active_buffer_id == Some(buf.id.as_str());
            let selected = pos == state.selected_index;
            let segments = if q_trimmed.is_empty() {
                vec![crate::buffer_match::HighlightSegment {
                    text: buf.name.clone(),
                    highlighted: false,
                }]
            } else if let Some(m) = match_buffer_name(&buf.name, q_trimmed) {
                split_highlight_segments(&buf.name, &m.ranges)
            } else {
                vec![crate::buffer_match::HighlightSegment {
                    text: buf.name.clone(),
                    highlighted: false,
                }]
            };
            let count = buf.block_count.unwrap_or(0);
            let count_label = if count == 1 {
                s.sidebar_block_count_one.to_string()
            } else {
                format_count(s.sidebar_block_count, count)
            };

            let bid_select = buf.id.clone();
            let bid_rename = buf.id.clone();
            let name_rename = buf.name.clone();
            let bid_up = buf.id.clone();
            let bid_dn = buf.id.clone();
            let bid_del = buf.id.clone();
            let name_del = buf.name.clone();
            let on_select = actions.on_select_buffer.clone();
            let on_rename = actions.on_rename_buffer.clone();
            let on_move_up = actions.on_move_buffer.clone();
            let on_move_dn = actions.on_move_buffer.clone();
            let on_del = actions.on_delete_buffer.clone();
            let can_reorder = q_trimmed.is_empty() && total_buffers > 1;
            let is_first = pos == 0;
            let is_last = pos + 1 >= ranked.len();

            let mut name_row = div().flex().items_center().min_w_0();
            for seg in segments {
                name_row = name_row.child(
                    div()
                        .text_sm()
                        .font_weight(if seg.highlighted || is_active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::NORMAL
                        })
                        .text_color(if seg.highlighted { pal.accent } else { pal.text })
                        .child(seg.text),
                );
            }

            let row = div()
                .id(("buf-switch-row", pos))
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap_2()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .cursor_pointer()
                .when(selected, |el| el.bg(pal.bg_active))
                .when(!selected, |el| el.hover(|h| h.bg(pal.bg_hover)))
                .active(|a| a.bg(pal.bg_active))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_select {
                        cb(bid_select.clone(), window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .min_w_0()
                        .child(name_row)
                        .when(is_active, |el| {
                            el.child(
                                div()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.bg_inset)
                                    .text_xs()
                                    .text_color(pal.accent)
                                    .child(s.sidebar_current),
                            )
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
                                .text_color(pal.text_muted)
                                .font_features(tnum_features())
                                .child(count_label),
                        )
                        .when(can_reorder, |el| {
                            el.child(
                                UiButton::new(("buf-sw-up", pos))
                                    .ghost()
                                    .compact()
                                    .disabled(is_first)
                                    .icon(IconName::ArrowUp)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_move_up {
                                            cb(bid_up.clone(), -1, window, cx);
                                        }
                                    }),
                            )
                            .child(
                                UiButton::new(("buf-sw-dn", pos))
                                    .ghost()
                                    .compact()
                                    .disabled(is_last)
                                    .icon(IconName::ArrowDown)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_move_dn {
                                            cb(bid_dn.clone(), 1, window, cx);
                                        }
                                    }),
                            )
                        })
                        .child(
                            UiButton::new(("buf-sw-rename", pos))
                                .ghost()
                                .compact()
                                .icon(IconName::SquarePen)
                                .stop_propagation()
                                .on_click(move |_, window, cx| {
                                    cx.stop_propagation();
                                    if let Some(ref cb) = on_rename {
                                        cb(bid_rename.clone(), name_rename.clone(), window, cx);
                                    }
                                }),
                        )
                        .when(total_buffers > 1, |el| {
                            el.child(
                                UiButton::new(("buf-sw-del", pos))
                                    .danger_ghost()
                                    .compact()
                                    .icon(IconName::Trash)
                                    .stop_propagation()
                                    .on_click(move |_, window, cx| {
                                        cx.stop_propagation();
                                        if let Some(ref cb) = on_del {
                                            cb(bid_del.clone(), name_del.clone(), count, window, cx);
                                        }
                                    }),
                            )
                        }),
                );
            list = list.child(row);
        }
    }

    let show_create_row =
        !q_trimmed.is_empty() && !buffers.iter().any(|b| b.name.eq_ignore_ascii_case(q_trimmed));
    if show_create_row {
        let create_name = q_trimmed.to_string();
        let on_create = actions.on_create_buffer.clone();
        let create_label = format_placeholders(s.sidebar_create_inline, &[("name", q_trimmed)]);
        let create_selected = state.selected_index == ranked.len();
        list = list.child(
            div()
                .id("buf-switch-inline-create")
                .mt_1()
                .px_3()
                .py(px(7.0))
                .rounded(px(8.0))
                .when(create_selected, |el| el.bg(pal.bg_active))
                .when(!create_selected, |el| el.bg(pal.accent_soft))
                .border_1()
                .border_color(if create_selected {
                    pal.border_focus
                } else {
                    pal.accent.alpha(0.24)
                })
                .cursor_pointer()
                .when(!create_selected, |el| el.hover(|h| h.bg(pal.accent_soft_hover)))
                .active(|a| a.bg(pal.accent_soft_active))
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_create {
                        cb(create_name.clone(), window, cx);
                    }
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .text_sm()
                        .text_color(pal.accent)
                        .child(IconName::Plus)
                        .child(create_label),
                ),
        );
    }

    body = body.child(list).child(
        div()
            .w_full()
            .flex()
            .items_center()
            .justify_between()
            .px_3()
            .py_1p5()
            .rounded_b(px(R_MODAL))
            .border_t_1()
            .border_color(pal.border_subtle)
            .bg(pal.bg_elev)
            .text_xs()
            .text_color(pal.text_muted)
            .font_features(tnum_features())
            .child(if locale == Locale::ZhCn {
                format!("共 {total_buffers} 个笔记本")
            } else {
                format!("{total_buffers} notebooks")
            })
            .child(if locale == Locale::ZhCn {
                "↑↓ 选择 · ⌥↑↓ 排序 · F2 重命名 · ↵ 切换"
            } else {
                "↑↓ Select · ⌥↑↓ Reorder · F2 Rename · ↵ Switch"
            }),
    );
    render_modal_backdrop(
        "modal-buffer-switcher",
        540.0,
        actions.on_close,
        body.into_any_element(),
        cx,
    )
}

pub fn render_find_bar(
    state: &FindBarState,
    locale: Locale,
    actions: FindBarActions,
    cx: &App,
) -> AnyElement {
    let pal = EditorialPalette::from_cx(cx);
    let s = t(locale);
    let count_text = if state.query.is_empty() {
        String::new()
    } else if state.matches.is_empty() {
        format_count(s.find_matches, 0)
    } else {
        format!("{} / {}", state.current_idx + 1, state.matches.len())
    };

    let on_prev = actions.on_prev.clone();
    let on_next = actions.on_next.clone();
    let on_case = actions.on_toggle_case.clone();
    let on_toggle_rep = actions.on_toggle_replace.clone();
    let on_rep_all = actions.on_replace_all.clone();
    let on_close = actions.on_close.clone();

    let mut bar = div()
        .id("workbench-find-bar")
        .key_context("FindBar")
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .px_4()
        .py_2()
        .bg(pal.bg_elev)
        .border_b_1()
        .border_color(pal.border_subtle);

    let find_row = div()
        .w_full()
        .max_w(px(960.0))
        .mx_auto()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_2()
        .child(
            div()
                .flex_1()
                .min_w(px(220.0))
                .when_some(actions.find_input.clone(), |el, input| {
                    el.child(Input::new(&input).small().cleanable(true))
                })
                .when(actions.find_input.is_none(), |el| {
                    el.child(
                        div()
                            .text_xs()
                            .text_color(pal.text_muted)
                            .child(s.find_placeholder),
                    )
                }),
        )
        .when(!count_text.is_empty(), |el| {
            el.child(
                div()
                    .text_xs()
                    .text_color(pal.text_muted)
                    .font_features(tnum_features())
                    .child(count_text),
            )
        })
        .child(
            UiButton::new("find-case-toggle")
                .ghost()
                .medium()
                .selected(state.case_sensitive)
                .label("Aa")
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_case {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-prev-btn")
                .ghost()
                .medium()
                .icon(IconName::ArrowUp)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_prev {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-next-btn")
                .ghost()
                .medium()
                .icon(IconName::ArrowDown)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_next {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new("find-toggle-replace")
                .ghost()
                .medium()
                .selected(state.replace_open)
                .label(if locale == Locale::ZhCn {
                    "替换"
                } else {
                    "Replace"
                })
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = on_toggle_rep {
                        cb(window, cx);
                    }
                }),
        )
        .child(ui_close_button(
            "find-close-btn",
            s.common_close,
            move |_, window, cx| {
                if let Some(ref cb) = on_close {
                    cb(window, cx);
                }
            },
        ));
    bar = bar.child(find_row);

    if state.replace_open {
        let replace_row = div()
            .w_full()
            .max_w(px(960.0))
            .mx_auto()
            .flex()
            .items_center()
            .gap_2()
            .child(
                div()
                    .flex_1()
                    .min_w(px(220.0))
                    .when_some(actions.replace_input.clone(), |el, input| {
                        el.child(Input::new(&input).small().cleanable(true))
                    }),
            )
            .child(
                UiButton::new("find-replace-all-btn")
                    .primary()
                    .medium()
                    .label(s.find_replace_all)
                    .disabled(state.matches.is_empty())
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = on_rep_all {
                            cb(window, cx);
                        }
                    }),
            );
        bar = bar.child(replace_row);
    }

    bar.into_any_element()
}
