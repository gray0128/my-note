use super::*;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum PastedImagePayload {
    RasterBytes {
        mime: &'static str,
        filename: &'static str,
        bytes: Vec<u8>,
    },
    RasterFiles(Vec<PathBuf>),
    SystemClipboardImage,
    SvgBlocked,
}

pub(super) fn current_macos_pasteboard_probe() -> crate::piclist::PasteboardImageProbe {
    #[cfg(all(target_os = "macos", not(test)))]
    {
        crate::macos_shell::probe_pasteboard_image_kind()
    }
    #[cfg(any(not(target_os = "macos"), test))]
    {
        crate::piclist::PasteboardImageProbe::None
    }
}

fn path_ext_lower(path: &std::path::Path) -> Option<String> {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
}

fn is_raster_image_path(path: &std::path::Path) -> bool {
    matches!(
        path_ext_lower(path).as_deref(),
        Some("png" | "jpg" | "jpeg" | "webp" | "gif")
    )
}

fn is_svg_image_path(path: &std::path::Path) -> bool {
    matches!(path_ext_lower(path).as_deref(), Some("svg" | "svgz"))
}

pub(super) fn classify_paths_for_piclist(paths: &[PathBuf]) -> Option<PastedImagePayload> {
    if paths.is_empty() {
        return None;
    }
    let mut raster_paths = Vec::new();
    let mut saw_svg = false;
    let mut saw_non_image = false;
    for path in paths {
        if is_raster_image_path(path) {
            raster_paths.push(path.clone());
        } else if is_svg_image_path(path) {
            saw_svg = true;
        } else {
            saw_non_image = true;
        }
    }
    if saw_non_image {
        return None;
    }
    if !raster_paths.is_empty() {
        Some(PastedImagePayload::RasterFiles(raster_paths))
    } else if saw_svg {
        Some(PastedImagePayload::SvgBlocked)
    } else {
        None
    }
}

fn looks_like_image_paste_companion_text(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return true;
    }
    if trimmed.contains('\n') || trimmed.contains('\r') || trimmed.len() > 512 {
        return false;
    }
    let lower = trimmed.to_ascii_lowercase();
    if !trimmed.contains(char::is_whitespace)
        && (lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("file://"))
    {
        return true;
    }
    if lower.starts_with("<img ") || lower.starts_with("<img\t") {
        return true;
    }
    [
        ".png", ".jpg", ".jpeg", ".webp", ".gif", ".bmp", ".tif", ".tiff", ".heic", ".avif",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

pub(super) fn classify_clipboard_for_piclist(
    clip: Option<&ClipboardItem>,
    macos_probe: crate::piclist::PasteboardImageProbe,
) -> Option<PastedImagePayload> {
    if let Some(clip) = clip {
        for entry in clip.entries() {
            if let ClipboardEntry::ExternalPaths(ep) = entry
                && let Some(payload) = classify_paths_for_piclist(&ep.0)
            {
                return Some(payload);
            }
        }
        for entry in clip.entries() {
            if let ClipboardEntry::Image(img) = entry {
                return Some(match img.format {
                    ImageFormat::Svg => PastedImagePayload::SvgBlocked,
                    ImageFormat::Png => PastedImagePayload::RasterBytes {
                        mime: "image/png",
                        filename: "clipboard.png",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Jpeg => PastedImagePayload::RasterBytes {
                        mime: "image/jpeg",
                        filename: "clipboard.jpg",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Webp => PastedImagePayload::RasterBytes {
                        mime: "image/webp",
                        filename: "clipboard.webp",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Gif => PastedImagePayload::RasterBytes {
                        mime: "image/gif",
                        filename: "clipboard.gif",
                        bytes: img.bytes.clone(),
                    },
                    ImageFormat::Tiff | ImageFormat::Bmp | ImageFormat::Ico | ImageFormat::Pnm => {
                        PastedImagePayload::SystemClipboardImage
                    }
                });
            }
        }
    }

    let plain_text = clip.and_then(|c| c.text()).unwrap_or_default();
    match macos_probe {
        crate::piclist::PasteboardImageProbe::RasterExplicit
        | crate::piclist::PasteboardImageProbe::TiffOnly => {
            looks_like_image_paste_companion_text(&plain_text)
                .then_some(PastedImagePayload::SystemClipboardImage)
        }
        crate::piclist::PasteboardImageProbe::SvgOnly => plain_text
            .trim()
            .is_empty()
            .then_some(PastedImagePayload::SvgBlocked),
        crate::piclist::PasteboardImageProbe::None => None,
    }
}

/// Outcome returned when submitting a standalone floating Quick Capture window.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum QuickCaptureFloatingOutcome {
    CapturedToDefaultBuffer,
    JumpToHit { buffer_id: String, block_id: String },
}

/// Standalone, borderless Spotlight-style floating Quick Capture bar rendered inside its own
/// transparent `WindowKind::PopUp` (`NSPanel` on macOS) so it never pulls up the main workbench.
pub struct QuickCaptureFloatingView {
    workbench: Entity<DaemonWorkbenchView>,
    input: Entity<TextareaState>,
    focus_handle: FocusHandle,
    summoned_while_main_hidden: bool,
    on_finish: Rc<dyn Fn(Option<(String, String)>, bool, &mut Window, &mut App)>,
    finished: bool,
    seen_active: Rc<std::cell::Cell<bool>>,
    _subs: Vec<Subscription>,
}

impl QuickCaptureFloatingView {
    pub fn new(
        workbench: Entity<DaemonWorkbenchView>,
        summoned_while_main_hidden: bool,
        on_finish: Rc<dyn Fn(Option<(String, String)>, bool, &mut Window, &mut App)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let locale = workbench.read(cx).prefs().locale;
        let placeholder = t(locale).quick_capture_placeholder;
        let input = cx.new(|cx| {
            let st = TextareaState::new(window, cx)
                .auto_grow(1, 8)
                .placeholder(placeholder);
            st.focus(window, cx);
            st
        });
        let focus_handle = cx.focus_handle();

        workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });

        let mut subs = Vec::new();
        subs.push(cx.observe(&workbench, |_, _, cx| {
            cx.notify();
        }));

        subs.push(cx.subscribe_in(
            &input,
            window,
            |this, inp, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    let q = inp.read(cx).value().to_string();
                    this.workbench.update(cx, |wb, cx| {
                        wb.set_quick_capture_query(q, cx);
                    });
                    cx.notify();
                }
                InputEvent::PressEnter { secondary, .. } if *secondary => {
                    this.submit(true, window, cx);
                }
                _ => {}
            },
        ));

        let seen_active = Rc::new(std::cell::Cell::new(window.is_window_active()));
        let seen_for_obs = seen_active.clone();
        subs.push(cx.observe_window_activation(window, move |this, window, cx| {
            if window.is_window_active() {
                seen_for_obs.set(true);
            } else if seen_for_obs.get() && !this.finished {
                this.dismiss(true, window, cx);
            }
        }));

        Self {
            workbench,
            input,
            focus_handle,
            summoned_while_main_hidden,
            on_finish,
            finished: false,
            seen_active,
            _subs: subs,
        }
    }

    pub fn prepare_for_open(
        &mut self,
        summoned_while_main_hidden: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.finished = false;
        self.summoned_while_main_hidden = summoned_while_main_hidden;
        self.seen_active.set(window.is_window_active());
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        self.input.update(cx, |st, cx| {
            st.set_value("", window, cx);
            st.focus(window, cx);
        });
        cx.notify();
    }

    pub fn mark_hidden_from_shell(&mut self, cx: &mut Context<Self>) {
        self.finished = true;
        self.seen_active.set(false);
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        cx.notify();
    }

    fn dismiss(&mut self, is_focus_loss: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        self.finished = true;
        self.workbench.update(cx, |wb, cx| {
            wb.reset_quick_capture_state(cx);
        });
        let cb = self.on_finish.clone();
        window.defer(cx, move |w, app| {
            cb(None, is_focus_loss, w, app);
        });
    }

    fn submit(&mut self, force_append: bool, window: &mut Window, cx: &mut Context<Self>) {
        if self.finished {
            return;
        }
        let switch_and_focus = !self.summoned_while_main_hidden;
        let outcome = self.workbench.update(cx, |wb, cx| {
            wb.execute_quick_capture_from_floating(force_append, switch_and_focus, cx)
        });
        let Some(outcome) = outcome else {
            return;
        };
        self.finished = true;
        let jump = match outcome {
            QuickCaptureFloatingOutcome::CapturedToDefaultBuffer => None,
            QuickCaptureFloatingOutcome::JumpToHit { buffer_id, block_id } => Some((buffer_id, block_id)),
        };
        let cb = self.on_finish.clone();
        window.defer(cx, move |w, app| {
            cb(jump, false, w, app);
        });
    }
}

impl Render for QuickCaptureFloatingView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (qc_state, locale, default_buffer) = {
            let wb = self.workbench.read(cx);
            (
                wb.quick_capture_state().clone(),
                wb.prefs().locale,
                wb.prefs().effective_default_buffer(),
            )
        };
        let e_clear = cx.entity().clone();
        let e_hit = cx.entity().clone();
        let e_cap = cx.entity().clone();
        let e_cls = cx.entity().clone();

        div()
            .id("qc-floating-shell")
            .track_focus(&self.focus_handle)
            .size_full()
            .capture_action(cx.listener(|this, action: &Enter, window, cx| {
                if this.input.read(cx).is_composing() {
                    return;
                }
                if action.secondary {
                    cx.stop_propagation();
                    this.submit(true, window, cx);
                } else if !action.shift && this.workbench.read(cx).quick_capture_has_selected_hit() {
                    cx.stop_propagation();
                    this.submit(false, window, cx);
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveDown, _, cx| {
                if this.input.read(cx).is_composing() {
                    return;
                }
                let at_bottom_line = this.input.read_with(cx, |st, _| {
                    let total_lines = st.value().split('\n').count().max(1);
                    (st.cursor_position().line as usize) + 1 >= total_lines
                });
                if this
                    .workbench
                    .read(cx)
                    .quick_capture_can_step_down(at_bottom_line)
                {
                    cx.stop_propagation();
                    this.workbench.update(cx, |wb, cx| {
                        wb.move_quick_capture_selection(1, cx);
                    });
                    cx.notify();
                }
            }))
            .capture_action(cx.listener(|this, _: &MoveUp, _, cx| {
                if this.input.read(cx).is_composing() {
                    return;
                }
                if this.workbench.read(cx).quick_capture_has_selected_hit() {
                    cx.stop_propagation();
                    this.workbench.update(cx, |wb, cx| {
                        wb.move_quick_capture_selection(-1, cx);
                    });
                    cx.notify();
                }
            }))
            .capture_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if this.input.read(cx).is_composing() {
                    return;
                }
                let ks = &ev.keystroke;
                let key = ks.key.as_str();
                let m = &ks.modifiers;
                if key == "escape" {
                    cx.stop_propagation();
                    this.dismiss(false, window, cx);
                } else if (key == "enter" || key == "return") && (m.platform || m.control) {
                    cx.stop_propagation();
                    this.submit(true, window, cx);
                }
            }))
            .on_action(cx.listener(|this, _: &DismissTopOverlay, window, cx| {
                this.dismiss(false, window, cx);
            }))
            .on_action(cx.listener(|this, _: &ToggleQuickCapture, window, cx| {
                this.dismiss(false, window, cx);
            }))
            .child(render_quick_capture_floating_card(
                &qc_state,
                locale,
                QuickCaptureActions {
                    input: Some(self.input.clone()),
                    default_buffer,
                    on_clear: Some(Rc::new(move |win, cx| {
                        e_clear.update(cx, |this, cx| {
                            this.input.update(cx, |st, cx| {
                                st.set_value("", win, cx);
                                st.focus(win, cx);
                            });
                            this.workbench.update(cx, |wb, cx| {
                                wb.reset_quick_capture_state(cx);
                            });
                            cx.notify();
                        });
                    })),
                    on_select_hit: Some(Rc::new(move |buf_id, blk_id, win, cx| {
                        e_hit.update(cx, |this, cx| {
                            if this.finished {
                                return;
                            }
                            this.finished = true;
                            this.workbench.update(cx, |wb, cx| {
                                wb.reset_quick_capture_state(cx);
                            });
                            let cb = this.on_finish.clone();
                            let target = Some((buf_id, blk_id));
                            win.defer(cx, move |w, app| {
                                cb(target, false, w, app);
                            });
                        });
                    })),
                    on_capture_new: Some(Rc::new(move |win, cx| {
                        e_cap.update(cx, |this, cx| {
                            this.submit(true, win, cx);
                        });
                    })),
                    on_close: Some(Rc::new(move |win, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.dismiss(false, win, cx);
                        });
                    })),
                },
                cx,
            ))
    }
}

/// Compact non-activating floating HUD view confirming background global quick-excerpt results.
pub struct QuickExcerptHudView {
    tone: crate::platform_shell::HudTone,
    message: String,
}

impl QuickExcerptHudView {
    pub fn new(tone: crate::platform_shell::HudTone, message: String) -> Self {
        Self { tone, message }
    }

    pub fn set_feedback(
        &mut self,
        tone: crate::platform_shell::HudTone,
        msg: String,
        cx: &mut Context<Self>,
    ) {
        self.tone = tone;
        self.message = msg;
        cx.notify();
    }

    pub fn tone(&self) -> crate::platform_shell::HudTone {
        self.tone
    }

    pub fn message(&self) -> &str {
        &self.message
    }
}

impl Render for QuickExcerptHudView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        render_floating_hud_pill(self.tone, &self.message, cx)
    }
}
