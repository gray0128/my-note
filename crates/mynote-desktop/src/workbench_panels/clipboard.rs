use super::*;

fn is_svg_bytes_prefix(raw_bytes: &[u8]) -> bool {
    let head = &raw_bytes[..raw_bytes.len().min(1024)];
    let lower = String::from_utf8_lossy(head)
        .trim_start_matches('\u{feff}')
        .trim_start()
        .to_ascii_lowercase();
    lower.starts_with("<svg")
        || lower.starts_with("<!doctype svg")
        || ((lower.starts_with("<?xml") || lower.starts_with("<!--")) && lower.contains("<svg"))
}

fn matches_bitmap_magic(base_mime: &str, bytes: &[u8]) -> bool {
    match base_mime {
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/jpeg" => bytes.len() >= 3 && bytes.starts_with(&[0xFF, 0xD8, 0xFF]),
        "image/webp" => bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP",
        "image/gif" => bytes.len() >= 6 && (&bytes[0..6] == b"GIF87a" || &bytes[0..6] == b"GIF89a"),
        _ => false,
    }
}

fn decode_bgra_render_image(raw_bytes: &[u8]) -> Option<(Arc<RenderImage>, u32, u32)> {
    if raw_bytes.is_empty() || is_svg_bytes_prefix(raw_bytes) {
        return None;
    }
    let dyn_img = image::load_from_memory(raw_bytes).ok()?;
    let rgba = dyn_img.to_rgba8();
    let width = rgba.width();
    let height = rgba.height();
    if width == 0 || height == 0 {
        return None;
    }
    let mut bgra = rgba.into_raw();
    for chunk in bgra.as_chunks_mut::<4>().0 {
        chunk.swap(0, 2);
    }
    let bgra_img = RgbaImage::from_raw(width, height, bgra)?;
    let render_image = Arc::new(RenderImage::new(vec![Frame::new(bgra_img)]));
    Some((render_image, width, height))
}

/// Return a safe, traversal-free suggested filename for exporting a clipboard item.
/// Image items pass the strict lowercase bitmap MIME whitelist (rejecting `image/svg+xml`).
pub fn suggested_clip_filename(clip_id: &str, kind: &str, mime: &str) -> Result<String, &'static str> {
    let ext = if kind == "image" {
        let base_mime = mime.split(';').next().unwrap_or("").trim();
        mynote_core::clip::validate_clip_image_mime(base_mime).map_err(|_| "unsupported clip image MIME")?;
        match base_mime {
            "image/png" => "png",
            "image/jpeg" => "jpg",
            "image/webp" => "webp",
            "image/gif" => "gif",
            _ => return Err("unsupported clip image MIME"),
        }
    } else if kind == "text" {
        "txt"
    } else {
        return Err("unsupported clip kind");
    };

    let safe_id: String = clip_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    let stem = if safe_id.is_empty() { "clip" } else { &safe_id };
    Ok(format!("mynote-clip-{stem}.{ext}"))
}

/// Write an exported clipboard payload atomically to `dest` (`0o600` on Unix), enforcing the
/// lowercase bitmap MIME whitelist, SVG rejection, and exact magic-byte match for image items.
pub fn write_clip_export_file(
    dest: &std::path::Path,
    is_image: bool,
    mime: &str,
    bytes: &[u8],
) -> Result<(), String> {
    if is_image {
        let base_mime = mime.split(';').next().unwrap_or("").trim();
        mynote_core::clip::validate_clip_image_mime(base_mime)
            .map_err(|e| format!("unsupported clip image MIME: {e}"))?;
        if bytes.is_empty() || is_svg_bytes_prefix(bytes) || !matches_bitmap_magic(base_mime, bytes) {
            return Err("refused to save empty, SVG, or mismatched image payload".to_string());
        }
    }
    let parent = dest
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or_else(|| std::path::Path::new("."));
    static SAVE_TMP_COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = SAVE_TMP_COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp = parent.join(format!(
        ".mynote-clip-save-{}-{nanos}-{seq}.tmp",
        std::process::id()
    ));
    let write_res = (|| -> std::io::Result<()> {
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
        let mut file = opts.open(&tmp)?;
        std::io::Write::write_all(&mut file, bytes)?;
        file.sync_all()?;
        drop(file);
        std::fs::rename(&tmp, dest)
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err.to_string());
    }
    Ok(())
}

/// Decode full-resolution clipboard bitmap bytes (`image/{png,jpeg,webp,gif}`) into a GPUI
/// BGRA `RenderImage`. Rejects SVG and non-whitelisted MIME types.
pub fn decode_safe_clip_image_bytes(mime: &str, raw_bytes: &[u8]) -> Option<(Arc<RenderImage>, u32, u32)> {
    let base_mime = mime.split(';').next().unwrap_or("").trim();
    mynote_core::clip::validate_clip_image_mime(base_mime).ok()?;
    decode_bgra_render_image(raw_bytes)
}

/// Decode a strict-bitmap `data:image/{png,jpeg,webp,gif};base64,...` thumbnail into GPUI
/// BGRA `RenderImage`. Rejects SVG and unknown/corrupt payloads.
pub fn decode_safe_clip_thumbnail(data_url: &str) -> Option<(Arc<RenderImage>, u32, u32)> {
    let trimmed = data_url.trim();
    let lower = trimmed.to_ascii_lowercase();
    let prefix_len = if lower.starts_with("data:image/png;base64,") {
        "data:image/png;base64,".len()
    } else if lower.starts_with("data:image/jpeg;base64,") {
        "data:image/jpeg;base64,".len()
    } else if lower.starts_with("data:image/webp;base64,") {
        "data:image/webp;base64,".len()
    } else if lower.starts_with("data:image/gif;base64,") {
        "data:image/gif;base64,".len()
    } else {
        return None;
    };

    let b64_payload = trimmed.get(prefix_len..)?.trim();
    let raw_bytes = B64.decode(b64_payload).ok()?;
    decode_bgra_render_image(&raw_bytes)
}

pub(super) const MAX_FULL_CLIP_IMAGES_CACHED: usize = 8;

#[derive(Clone, Default)]
pub struct ClipFullImageCache {
    inner: Arc<Mutex<(BTreeMap<String, (Arc<RenderImage>, u32, u32)>, VecDeque<String>)>>,
}

impl fmt::Debug for ClipFullImageCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.inner.lock().map(|g| g.0.len()).unwrap_or(0);
        f.debug_struct("ClipFullImageCache")
            .field("entries", &len)
            .finish()
    }
}

impl ClipFullImageCache {
    pub fn get(&self, clip_id: &str) -> Option<(Arc<RenderImage>, u32, u32)> {
        let mut guard = self.inner.lock().ok()?;
        let val = guard.0.get(clip_id).cloned()?;
        guard.1.retain(|id| id != clip_id);
        guard.1.push_back(clip_id.to_string());
        Some(val)
    }

    pub fn insert(&self, clip_id: String, image: Arc<RenderImage>, width: u32, height: u32) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.0.insert(clip_id.clone(), (image, width, height));
            guard.1.retain(|id| id != &clip_id);
            guard.1.push_back(clip_id);
            while guard.1.len() > MAX_FULL_CLIP_IMAGES_CACHED {
                if let Some(evicted) = guard.1.pop_front() {
                    guard.0.remove(&evicted);
                }
            }
        }
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.0.clear();
            guard.1.clear();
        }
    }
}

#[derive(Clone, Default)]
pub struct ClipThumbnailCache {
    inner: Arc<Mutex<BTreeMap<String, Option<(Arc<RenderImage>, u32, u32)>>>>,
}

impl fmt::Debug for ClipThumbnailCache {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let len = self.inner.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_struct("ClipThumbnailCache")
            .field("entries", &len)
            .finish()
    }
}

impl ClipThumbnailCache {
    pub fn get_or_decode(
        &self,
        clip_id: &str,
        data_url: Option<&str>,
    ) -> Option<(Arc<RenderImage>, u32, u32)> {
        let url = data_url?;
        if let Ok(guard) = self.inner.lock()
            && let Some(cached) = guard.get(clip_id)
        {
            return cached.clone();
        }
        let decoded = decode_safe_clip_thumbnail(url);
        if let Ok(mut guard) = self.inner.lock() {
            if guard.len() > 256 {
                guard.clear();
            }
            guard.insert(clip_id.to_string(), decoded.clone());
        }
        decoded
    }

    pub fn clear(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.clear();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ClipCleanupRule {
    #[default]
    OlderThan30Days,
    OlderThan7Days,
    KeepLatest200,
    ImagesOnly,
    All,
}

impl ClipCleanupRule {
    pub fn build_prune_request(self, scope: ClipDeleteScope, dry_run: bool) -> Option<ClipPruneRequest> {
        let mut req = ClipPruneRequest {
            scope: Some(scope),
            dry_run,
            ..Default::default()
        };
        match self {
            Self::OlderThan30Days => req.before_days = Some(30),
            Self::OlderThan7Days => req.before_days = Some(7),
            Self::KeepLatest200 => req.keep_latest = Some(200),
            Self::ImagesOnly => req.kind = Some("image".to_string()),
            Self::All => return None,
        }
        Some(req)
    }
}

#[derive(Clone, Debug, Default)]
pub struct ClipboardDrawerState {
    pub locale: crate::prefs::Locale,
    pub items: Vec<ClipItemDto>,
    pub has_more: bool,
    pub total_count: usize,
    pub filter_kind: Option<String>,
    pub search_query: String,
    pub has_undo: bool,
    pub watch: ClipWatchConfigDto,
    pub rejected_svg_count: u64,
    pub local_blob_bytes: u64,
    pub local_blob_files: usize,
    pub uncached_blob_items: usize,
    pub cloud_quota: Option<CloudClipQuotaDto>,
    pub lightbox_clip_id: Option<String>,
    pub lightbox_loading: bool,
    pub lightbox_error: Option<String>,
    pub cleanup_open: bool,
    pub cleanup_scope: ClipDeleteScope,
    pub cleanup_rule: ClipCleanupRule,
    pub cleanup_preview_text: Option<String>,
    pub cleanup_error: Option<String>,
    pub cleanup_busy: bool,
    pub thumb_cache: ClipThumbnailCache,
    pub full_image_cache: ClipFullImageCache,
}

impl ClipboardDrawerState {
    /// Apply a `/v1/local/clip` response while enforcing the strict bitmap MIME whitelist
    /// (silently rejecting any `image/svg+xml` image entries or SVG thumbnail URLs).
    pub fn apply_page(&mut self, page: ClipListResponse, append: bool) {
        let mut safe_items = Vec::with_capacity(page.items.len());
        for mut item in page.items {
            if item.kind == "image" && mynote_core::clip::validate_clip_image_mime(&item.mime).is_err() {
                self.rejected_svg_count += 1;
                continue;
            }
            if let Some(ref thumb) = item.thumb_data_url
                && thumb.to_ascii_lowercase().starts_with("data:image/svg")
            {
                item.thumb_data_url = None;
                self.rejected_svg_count += 1;
            }
            safe_items.push(item);
        }
        if append {
            for item in safe_items {
                if !self.items.iter().any(|x| x.clip_id == item.clip_id) {
                    self.items.push(item);
                }
            }
        } else {
            self.thumb_cache.clear();
            self.items = safe_items;
        }
        self.has_more = page.has_more;
        self.total_count = page.total_count;
        self.has_undo = page.has_undo;
        self.local_blob_bytes = page.local_blob_bytes;
        self.local_blob_files = page.local_blob_files;
        self.uncached_blob_items = page.uncached_blob_items;
        if page.cloud_quota.is_some() {
            self.cloud_quota = page.cloud_quota;
        }
        self.watch = ClipWatchConfigDto {
            watch_enabled: page.watch_enabled,
            watch_paused: page.watch_paused,
            auto_apply_mirror: page.auto_apply_mirror,
        };
    }

    pub fn next_cursor(&self) -> Option<&str> {
        if self.has_more {
            self.items.last().map(|i| i.clip_id.as_str())
        } else {
            None
        }
    }
}

#[derive(Clone, Default)]
pub struct ClipboardPanelActions {
    pub on_search_change: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_filter_kind: Option<Rc<dyn Fn(Option<String>, &mut Window, &mut App)>>,
    pub on_load_more: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_promote: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_apply_copy: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_save_as: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_delete: Option<Rc<dyn Fn(String, &mut Window, &mut App)>>,
    pub on_undo: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_toggle_watch_enabled: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_toggle_watch_paused: Option<Rc<dyn Fn(bool, &mut Window, &mut App)>>,
    pub on_open_lightbox: Option<Rc<dyn Fn(Option<String>, &mut Window, &mut App)>>,
    pub on_toggle_cleanup: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_select_cleanup_scope: Option<Rc<dyn Fn(ClipDeleteScope, &mut Window, &mut App)>>,
    pub on_select_cleanup_rule: Option<Rc<dyn Fn(ClipCleanupRule, &mut Window, &mut App)>>,
    pub on_cleanup_preview: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_cleanup_execute: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_refresh: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub on_close: Option<Rc<dyn Fn(&mut Window, &mut App)>>,
    pub search_input: Option<Entity<InputState>>,
}

#[derive(IntoElement)]
pub(super) struct ClipboardPanelElement {
    pub(super) id_seed: u64,
    pub(super) state: ClipboardDrawerState,
    pub(super) actions: ClipboardPanelActions,
}

impl RenderOnce for ClipboardPanelElement {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let pal = EditorialPalette::from_cx(cx);
        let id_seed = self.id_seed;
        let state = self.state;
        let actions = self.actions;
        let s = t(state.locale);
        let is_zh = state.locale == crate::prefs::Locale::ZhCn;

        let mut header_actions = div().flex().items_center().gap_1p5();
        if state.has_undo {
            let undo_cb = actions.on_undo.clone();
            header_actions = header_actions
                .child(
                    UiButton::new(("clip-undo", id_seed))
                        .secondary()
                        .compact()
                        .label(if is_zh { "撤销复制" } else { "Undo" })
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = undo_cb {
                                cb(window, cx);
                            }
                        }),
                )
                .child(ui_keycap("⌘Z", &pal));
        }
        {
            let toggle_cleanup_cb = actions.on_toggle_cleanup.clone();
            header_actions = header_actions.child(
                UiButton::new(("clip-cleanup-toggle", id_seed))
                    .tone(if state.cleanup_open {
                        ActionTone::SoftAccent
                    } else {
                        ActionTone::Ghost
                    })
                    .compact()
                    .label(s.clip_cleanup)
                    .on_click(move |_, window, cx| {
                        if let Some(ref cb) = toggle_cleanup_cb {
                            cb(window, cx);
                        }
                    }),
            );
        }
        if let Some(refresh_cb) = actions.on_refresh.clone() {
            header_actions = header_actions.child(
                UiButton::new(("clip-refresh", id_seed))
                    .ghost()
                    .compact()
                    .icon(IconName::RefreshCw)
                    .tooltip(s.common_refresh)
                    .on_click(move |_, window, cx| refresh_cb(window, cx)),
            );
        }
        if let Some(close_cb) = actions.on_close.clone() {
            header_actions = header_actions.child(ui_close_button(
                ("clip-close", id_seed),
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
                            .text_sm()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text)
                            .child(s.clip_drawer_title),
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
                            .child(format_count(s.clip_count_chip, state.total_count)),
                    ),
            )
            .child(header_actions);

        // Watch switches
        let watch_enabled = state.watch.watch_enabled;
        let watch_paused = state.watch.watch_paused;
        let on_watch_en = actions.on_toggle_watch_enabled.clone();
        let on_watch_pause = actions.on_toggle_watch_paused.clone();

        let watch_bar = div()
            .w_full()
            .flex()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap_2()
            .p_2()
            .rounded(px(8.0))
            .bg(pal.bg_inset)
            .border_1()
            .border_color(pal.border_subtle)
            .child(
                Switch::new(("clip-watch-en", id_seed))
                    .small()
                    .checked(watch_enabled)
                    .label(s.clip_watch_auto_label)
                    .on_change(move |checked, window, cx| {
                        if let Some(ref cb) = on_watch_en {
                            cb(*checked, window, cx);
                        }
                    }),
            )
            .child(
                Switch::new(("clip-watch-pause", id_seed))
                    .small()
                    .checked(watch_paused)
                    .disabled(!watch_enabled)
                    .label(s.clip_watch_pause_label)
                    .on_change(move |checked, window, cx| {
                        if let Some(ref cb) = on_watch_pause {
                            cb(*checked, window, cx);
                        }
                    }),
            )
            .when_else(
                !state.watch.auto_apply_mirror.is_empty(),
                |d| {
                    d.child(div().text_xs().text_color(pal.text_muted).child({
                        let mode_label = match state.watch.auto_apply_mirror.as_str() {
                            "silent" | "on" | "true" => s.clip_watch_mode_silent,
                            "off" | "false" => s.clip_watch_mode_off,
                            "inbox-only" | "inbox" => s.clip_watch_mode_inbox,
                            _ => s.clip_watch_mode_on,
                        };
                        format_placeholders(s.clip_watch_auto_write, &[("mode", mode_label)])
                    }))
                },
                |d| d,
            );

        // Search & filter bar (unified segmented lens control)
        let mut filter_track = ui_segmented_track(true, &pal);
        let filters: [(&str, Option<&str>); 3] = [
            (s.clip_filter_all, None),
            (s.clip_filter_text, Some("text")),
            (s.clip_filter_image, Some("image")),
        ];
        for (label, kind_opt) in filters {
            let active = state.filter_kind.as_deref() == kind_opt;
            let cb = actions.on_filter_kind.clone();
            let next_kind = kind_opt.map(ToString::to_string);
            filter_track = filter_track.child(
                ui_segmented_item(
                    SharedString::from(format!("clip-filter-{id_seed}-{label}")),
                    label,
                    active,
                    true,
                    &pal,
                )
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(next_kind.clone(), window, cx);
                    }
                }),
            );
        }
        let filter_row = div().w_full().flex().items_center().child(filter_track);

        let mut search_bar = div().w_full().flex().flex_col().gap_2();
        if let Some(ref search_input) = actions.search_input {
            search_bar = search_bar.child(
                Input::new(search_input).small().cleanable(true).prefix(
                    div()
                        .text_xs()
                        .text_color(pal.text_muted)
                        .child(s.clip_search_prefix),
                ),
            );
        } else if !state.search_query.is_empty() {
            search_bar = search_bar.child(
                div()
                    .px_2()
                    .py_1()
                    .rounded(px(6.0))
                    .bg(pal.bg_inset)
                    .text_xs()
                    .text_color(pal.text_muted)
                    .child(format_placeholders(
                        s.clip_filter_query_label,
                        &[("query", state.search_query.as_str())],
                    )),
            );
        }
        search_bar = search_bar.child(filter_row);

        // Storage & Cloud Quota bar
        let quota_bar = render_clip_quota_bar(&state, &pal);
        let cleanup_panel = state
            .cleanup_open
            .then(|| render_clip_cleanup_panel(id_seed, &state, &actions, &pal));

        let mut list_body = div()
            .id(("clip-scroll", id_seed))
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .gap_2()
            .pr_3()
            .overflow_y_scrollbar();

        if state.items.is_empty() {
            list_body = list_body.child(
                Empty::new().header(
                    EmptyHeader::new()
                        .title(EmptyTitle::new().child(s.clip_empty_title))
                        .description(EmptyDescription::new().child(s.clip_empty_desc)),
                ),
            );
        } else {
            for (idx, item) in state.items.iter().enumerate() {
                let clip_id = item.clip_id.clone();
                let preview = item
                    .text_preview
                    .as_deref()
                    .unwrap_or(if item.kind == "image" {
                        s.clip_bitmap_fallback
                    } else {
                        ""
                    })
                    .to_string();
                let size_text = item
                    .blob_bytes
                    .map(|b| format_bytes(b.max(0) as u64))
                    .unwrap_or_else(|| format!("{} B", preview.len()));

                let thumb_el = if item.kind == "image" {
                    state
                        .full_image_cache
                        .get(&item.clip_id)
                        .or_else(|| {
                            state
                                .thumb_cache
                                .get_or_decode(&item.clip_id, item.thumb_data_url.as_deref())
                        })
                        .map(|(render_img, w, h)| {
                            let scale = (340.0 / w.max(1) as f32).min(136.0 / h.max(1) as f32).min(1.0);
                            let disp_w = ((w as f32) * scale).round().max(32.0);
                            let disp_h = ((h as f32) * scale).round().max(24.0);
                            let open_lb = actions.on_open_lightbox.clone();
                            let lb_id = clip_id.clone();
                            div()
                                .id(SharedString::from(format!("clip-thumb-{id_seed}-{idx}")))
                                .w_full()
                                .py_1()
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .rounded(px(7.0))
                                .bg(pal.bg_inset)
                                .border_1()
                                .border_color(pal.image_outline)
                                .hover(|h| h.border_color(pal.border_focus))
                                .overflow_hidden()
                                .on_click(move |_, window, cx| {
                                    if let Some(ref cb) = open_lb {
                                        cb(Some(lb_id.clone()), window, cx);
                                    }
                                })
                                .child(img(render_img).w(px(disp_w)).h(px(disp_h)))
                        })
                } else {
                    None
                };

                let apply_cb = actions.on_apply_copy.clone();
                let save_as_cb = actions.on_save_as.clone();
                let promote_cb = actions.on_promote.clone();
                let delete_cb = actions.on_delete.clone();
                let id_copy = clip_id.clone();
                let id_save_as = clip_id.clone();
                let id_promote = clip_id.clone();
                let id_delete = clip_id.clone();
                let fallback_text = item.text_preview.clone().unwrap_or_default();

                let card = div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .p_2p5()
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
                            .gap_1()
                            .text_xs()
                            .font_features(tnum_features())
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .child(
                                        div()
                                            .px_1p5()
                                            .py_0p5()
                                            .rounded(px(4.0))
                                            .bg(pal.bg_inset)
                                            .text_color(pal.text_secondary)
                                            .child(if item.kind == "image" {
                                                if is_zh { "图片" } else { "Image" }
                                            } else if is_zh {
                                                "文本"
                                            } else {
                                                "Text"
                                            }),
                                    )
                                    .when_else(
                                        !item.source_mode.is_empty(),
                                        |d| {
                                            d.child(
                                                div()
                                                    .px_1p5()
                                                    .py_0p5()
                                                    .rounded(px(4.0))
                                                    .bg(pal.bg_inset)
                                                    .text_color(pal.text_muted)
                                                    .child(localize_clip_source(&item.source_mode, is_zh)),
                                            )
                                        },
                                        |d| d,
                                    ),
                            )
                            .child(div().text_color(pal.text_muted).child(format!(
                                "{} · {}",
                                format_relative_time_ms(item.created_at_ms, is_zh),
                                size_text
                            ))),
                    )
                    .when_some(thumb_el, |d, el| d.child(el))
                    .when_else(
                        !preview.is_empty(),
                        |d| d.child(div().text_xs().text_color(pal.text_secondary).child(preview)),
                        |d| d,
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_end()
                            .gap_1p5()
                            .child(
                                UiButton::new(SharedString::from(format!("clip-copy-{id_seed}-{idx}")))
                                    .secondary()
                                    .compact()
                                    .label(s.clip_lightbox_copy)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = apply_cb {
                                            cb(id_copy.clone(), window, cx);
                                        } else if !fallback_text.is_empty() {
                                            cx.write_to_clipboard(ClipboardItem::new_string(
                                                fallback_text.clone(),
                                            ));
                                        }
                                    }),
                            )
                            .when_some(save_as_cb, |d, save_cb| {
                                d.child(
                                    UiButton::new(SharedString::from(format!("clip-save-{id_seed}-{idx}")))
                                        .ghost()
                                        .compact()
                                        .label(s.clip_save_as)
                                        .on_click(move |_, window, cx| {
                                            save_cb(id_save_as.clone(), window, cx);
                                        }),
                                )
                            })
                            .child(
                                UiButton::new(SharedString::from(format!("clip-promote-{id_seed}-{idx}")))
                                    .ghost()
                                    .compact()
                                    .label(s.clip_promote)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = promote_cb {
                                            cb(id_promote.clone(), window, cx);
                                        }
                                    }),
                            )
                            .child(
                                UiButton::new(SharedString::from(format!("clip-del-{id_seed}-{idx}")))
                                    .danger_ghost()
                                    .compact()
                                    .label(s.clip_delete)
                                    .on_click(move |_, window, cx| {
                                        if let Some(ref cb) = delete_cb {
                                            cb(id_delete.clone(), window, cx);
                                        }
                                    }),
                            ),
                    );

                list_body = list_body.child(card);
            }

            if let Some(cursor) = state.next_cursor().map(ToString::to_string) {
                let load_more = actions.on_load_more.clone();
                list_body = list_body.child(
                    UiButton::new(("clip-load-more", id_seed))
                        .secondary()
                        .medium()
                        .w_full()
                        .label(s.clip_load_more)
                        .on_click(move |_, window, cx| {
                            if let Some(ref cb) = load_more {
                                cb(cursor.clone(), window, cx);
                            }
                        }),
                );
            }
        }

        div()
            .w_full()
            .h_full()
            .flex()
            .flex_col()
            .bg(pal.bg_elev)
            .p_3()
            .gap_2p5()
            .child(header)
            .child(watch_bar)
            .child(search_bar)
            .child(quota_bar)
            .when_some(cleanup_panel, |d, el| d.child(el))
            .child(list_body)
            .into_any_element()
    }
}

fn render_clip_cleanup_panel(
    id_seed: u64,
    state: &ClipboardDrawerState,
    actions: &ClipboardPanelActions,
    pal: &EditorialPalette,
) -> AnyElement {
    let s = t(state.locale);
    let scopes = [
        (ClipDeleteScope::Local, s.clip_cleanup_scope_local),
        (ClipDeleteScope::Cloud, s.clip_cleanup_scope_cloud),
        (ClipDeleteScope::All, s.clip_cleanup_scope_all),
    ];
    let mut scope_row = div().w_full().flex().flex_wrap().gap_1p5();
    for (idx, (scope, label)) in scopes.into_iter().enumerate() {
        let active = state.cleanup_scope == scope;
        let cb = actions.on_select_cleanup_scope.clone();
        scope_row = scope_row.child(
            UiButton::new(SharedString::from(format!("clip-cleanup-scope-{id_seed}-{idx}")))
                .tone(if active {
                    ActionTone::SoftAccent
                } else {
                    ActionTone::Secondary
                })
                .compact()
                .disabled(state.cleanup_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(scope, window, cx);
                    }
                }),
        );
    }

    let rules = [
        (ClipCleanupRule::OlderThan30Days, s.clip_cleanup_rule_30d),
        (ClipCleanupRule::OlderThan7Days, s.clip_cleanup_rule_7d),
        (ClipCleanupRule::KeepLatest200, s.clip_cleanup_rule_keep_200),
        (ClipCleanupRule::ImagesOnly, s.clip_cleanup_rule_images),
        (ClipCleanupRule::All, s.clip_cleanup_rule_all),
    ];
    let mut rule_row = div()
        .w_full()
        .flex()
        .flex_wrap()
        .gap_1p5()
        .pt_1p5()
        .border_t_1()
        .border_color(pal.border_subtle);
    for (idx, (rule, label)) in rules.into_iter().enumerate() {
        let active = state.cleanup_rule == rule;
        let cb = actions.on_select_cleanup_rule.clone();
        rule_row = rule_row.child(
            UiButton::new(SharedString::from(format!("clip-cleanup-rule-{id_seed}-{idx}")))
                .tone(if active {
                    ActionTone::SoftAccent
                } else {
                    ActionTone::Secondary
                })
                .compact()
                .disabled(state.cleanup_busy)
                .label(label)
                .on_click(move |_, window, cx| {
                    if let Some(ref f) = cb {
                        f(rule, window, cx);
                    }
                }),
        );
    }

    let preview_cb = actions.on_cleanup_preview.clone();
    let run_cb = actions.on_cleanup_execute.clone();
    let actions_row = div()
        .w_full()
        .flex()
        .items_center()
        .justify_end()
        .gap_1p5()
        .pt_1p5()
        .border_t_1()
        .border_color(pal.border_subtle)
        .child(
            UiButton::new(("clip-cleanup-preview", id_seed))
                .secondary()
                .compact()
                .disabled(state.cleanup_busy || state.cleanup_rule == ClipCleanupRule::All)
                .label(s.clip_cleanup_preview)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = preview_cb {
                        cb(window, cx);
                    }
                }),
        )
        .child(
            UiButton::new(("clip-cleanup-run", id_seed))
                .danger_solid()
                .compact()
                .disabled(state.cleanup_busy)
                .label(s.clip_cleanup_execute)
                .on_click(move |_, window, cx| {
                    if let Some(ref cb) = run_cb {
                        cb(window, cx);
                    }
                }),
        );

    div()
        .w_full()
        .flex()
        .flex_col()
        .gap_2()
        .p_2p5()
        .rounded(px(R_INSET))
        .bg(pal.bg_card)
        .border_1()
        .border_color(pal.border)
        .shadow(shadow_card_rest(pal))
        .child(scope_row)
        .child(rule_row)
        .when_some(state.cleanup_preview_text.clone(), |d, txt| {
            d.child(
                div()
                    .text_xs()
                    .text_color(pal.text_secondary)
                    .font_features(tnum_features())
                    .child(txt),
            )
        })
        .when_some(state.cleanup_error.clone(), |d, err| {
            d.child(div().text_xs().text_color(pal.red).child(err))
        })
        .child(actions_row)
        .into_any_element()
}

fn render_clip_quota_bar(state: &ClipboardDrawerState, pal: &EditorialPalette) -> AnyElement {
    let s = t(state.locale);
    let mut bar = div()
        .w_full()
        .flex()
        .flex_col()
        .gap_1()
        .p_2()
        .rounded(px(6.0))
        .bg(pal.bg_inset)
        .border_1()
        .border_color(pal.border_subtle)
        .text_xs()
        .font_features(tnum_features())
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .text_color(pal.text_muted)
                .child(format_placeholders(
                    s.clip_local_cache_summary,
                    &[
                        ("bytes", &format_bytes(state.local_blob_bytes)),
                        ("files", &state.local_blob_files.to_string()),
                    ],
                ))
                .when_else(
                    state.uncached_blob_items > 0,
                    |d| d.child(format_count(s.clip_uncached_count, state.uncached_blob_items)),
                    |d| d,
                ),
        );

    if let Some(ref q) = state.cloud_quota {
        let ratio = if q.limit_bytes > 0 {
            (q.used_bytes as f32 / q.limit_bytes as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let fill_color = if ratio >= 1.0 {
            pal.red
        } else if ratio >= 0.8 {
            pal.amber
        } else {
            pal.accent
        };
        let pct_w = (ratio * 100.0).round();
        bar = bar
            .child(
                div()
                    .w_full()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_color(if ratio >= 0.8 {
                        fill_color
                    } else {
                        pal.text_secondary
                    })
                    .child(format_placeholders(
                        s.clip_cloud_quota_summary,
                        &[
                            ("used", &format_bytes(q.used_bytes)),
                            ("limit", &format_bytes(q.limit_bytes)),
                            ("items", &q.item_count.to_string()),
                            ("max", &q.item_limit.to_string()),
                        ],
                    )),
            )
            .child(
                div()
                    .w_full()
                    .h(px(5.0))
                    .rounded(px(3.0))
                    .bg(pal.border_subtle)
                    .overflow_hidden()
                    .child(
                        div()
                            .h_full()
                            .w(gpui_kit::relative((pct_w / 100.0).clamp(0.0, 1.0)))
                            .bg(fill_color),
                    ),
            );
        if ratio >= 0.8 {
            bar = bar.child(div().text_xs().text_color(fill_color).child(if ratio >= 1.0 {
                s.clip_quota_full
            } else {
                s.clip_quota_warn
            }));
        }
    }

    if state.rejected_svg_count > 0 {
        bar = bar.child(div().text_color(pal.amber).child(format_count(
            s.clip_blocked_svg_notice,
            state.rejected_svg_count as usize,
        )));
    }

    bar.into_any_element()
}
