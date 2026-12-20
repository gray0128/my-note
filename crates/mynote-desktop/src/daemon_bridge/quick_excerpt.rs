//! PicList image upload payload preparation and Quick Excerpt command execution.

use mynote_core::plugin::{PluginResult, PluginSlot, ToastLevel};

use crate::i18n::{format_placeholders, t};
use crate::platform_shell::HudTone;
use crate::prefs::Locale;
use crate::protocol::{BlockDto, CreateBlockRequest, InvokeTier1PluginRequest, PiclistUploadRequest};
use crate::transport::{LocalDaemonClient, TransportError};

use super::{BgEvent, extract_upgrade_min};

const PICLIST_MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;

pub(super) fn prepare_piclist_bytes_upload(
    block_id: &str,
    lang: &str,
    filename: Option<String>,
    declared_mime: Option<&str>,
    bytes: Vec<u8>,
) -> Result<PiclistUploadRequest, String> {
    use base64::Engine as _;

    if let Some(mime) = declared_mime
        && mime.to_ascii_lowercase().contains("svg")
    {
        return Err("SVG images cannot be uploaded to PicList".to_string());
    }
    if bytes.is_empty() || bytes.len() > PICLIST_MAX_IMAGE_BYTES {
        return Err("Image size exceeds 20 MiB upload limit or is empty".to_string());
    }
    let sniffed_mime = crate::piclist::sniff_piclist_raster_mime(&bytes, filename.as_deref())?;
    let data_b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
    Ok(PiclistUploadRequest {
        block_id: Some(block_id.to_string()),
        lang: Some(lang.to_string()),
        filename,
        mime: Some(sniffed_mime.to_string()),
        data_b64: Some(data_b64),
        from_system_clipboard: false,
    })
}

pub(super) fn prepare_piclist_file_upload(
    block_id: &str,
    lang: &str,
    path: &std::path::Path,
) -> Result<PiclistUploadRequest, String> {
    let meta = std::fs::metadata(path)
        .map_err(|e| format!("Failed reading image metadata ({}): {e}", path.display()))?;
    if !meta.is_file() {
        return Err("Dropped path is not a regular file".to_string());
    }
    if meta.len() == 0 || meta.len() > PICLIST_MAX_IMAGE_BYTES as u64 {
        return Err("Image size exceeds 20 MiB upload limit or is empty".to_string());
    }
    let filename = path.file_name().and_then(|n| n.to_str()).map(ToString::to_string);
    let bytes =
        std::fs::read(path).map_err(|e| format!("Failed reading image file ({}): {e}", path.display()))?;
    prepare_piclist_bytes_upload(block_id, lang, filename, None, bytes)
}

fn format_saved_excerpt_msg(loc: Locale, buffer: &str, lang: Option<&str>) -> String {
    let s = t(loc);
    match lang.map(str::trim).filter(|l| !l.is_empty()) {
        Some(lang_label) => format_placeholders(
            s.excerpt_saved_with_lang_toast,
            &[("buffer", buffer), ("lang", lang_label)],
        ),
        None => format_placeholders(s.excerpt_saved_toast, &[("buffer", buffer)]),
    }
}

fn format_excerpt_transport_err(loc: Locale, err: &TransportError) -> String {
    let s = t(loc);
    let reason = match err {
        TransportError::DaemonUnavailable(_) | TransportError::Network(_) => {
            s.excerpt_service_offline_reason.to_string()
        }
        TransportError::Api { body, .. }
        | TransportError::UpgradeRequired(body)
        | TransportError::HeadMismatch(body) => body.message.clone(),
        TransportError::Forbidden { message, .. } => message.clone(),
        _ => err.to_string(),
    };
    format_placeholders(s.excerpt_failed_toast, &[("reason", &reason)])
}

fn is_plugin_missing_err(err: &TransportError) -> bool {
    matches!(err, TransportError::Api { status: 404, body } if body.code == "PLUGIN_NOT_FOUND" || body.code.is_empty() || body.code == "NOT_FOUND")
        || matches!(err, TransportError::Api { status: 404, .. })
}

fn resolve_excerpt_fallback(raw_text: &str, source_lang: Option<&str>) -> (String, String) {
    let trimmed = raw_text.trim();
    match source_lang {
        Some(l)
            if !matches!(
                l.trim().to_ascii_lowercase().as_str(),
                "" | "text" | "plain" | "markdown" | "md"
            ) =>
        {
            (l.to_string(), trimmed.to_string())
        }
        _ => match crate::reader_capture::parse_quick_capture_input(trimmed) {
            Some(p) => (p.lang, p.body),
            None => ("markdown".to_string(), trimmed.to_string()),
        },
    }
}

fn map_quick_excerpt_plugin_ok(
    raw: serde_json::Value,
    loc: Locale,
    fallback_default_buffer: &str,
    from_background: bool,
) -> (Option<BlockDto>, HudTone, String) {
    let s = t(loc);
    let applied_dto = raw
        .get("block")
        .filter(|v| !v.is_null())
        .and_then(|v| serde_json::from_value::<BlockDto>(v.clone()).ok());
    let result_val = raw.get("result").cloned().unwrap_or(raw);
    match serde_json::from_value::<PluginResult>(result_val) {
        Ok(PluginResult::InsertBlock { buffer, lang, .. }) => {
            let buf_label = applied_dto
                .as_ref()
                .and_then(|d| d.buffer_name.clone())
                .or(buffer)
                .filter(|b| !b.trim().is_empty())
                .unwrap_or_else(|| fallback_default_buffer.to_string());
            let lang_label = applied_dto.as_ref().map(|d| d.lang.clone()).unwrap_or(lang);
            let msg = format_saved_excerpt_msg(loc, &buf_label, Some(&lang_label));
            (applied_dto, HudTone::Success, msg)
        }
        Ok(PluginResult::Toast { level, message }) => {
            let tone = match level {
                ToastLevel::Success => HudTone::Success,
                ToastLevel::Error => HudTone::Error,
                ToastLevel::Info | ToastLevel::Warning => HudTone::Warning,
            };
            let localized_msg = if message.trim() == "No non-empty text selected to add." {
                if from_background {
                    s.excerpt_no_selection_hud.to_string()
                } else {
                    s.excerpt_empty_toast.to_string()
                }
            } else {
                message
            };
            (applied_dto, tone, localized_msg)
        }
        Ok(_) => (
            applied_dto,
            HudTone::Success,
            format_saved_excerpt_msg(loc, fallback_default_buffer, None),
        ),
        Err(parse_err) => (
            applied_dto,
            HudTone::Error,
            format_placeholders(s.excerpt_failed_toast, &[("reason", &parse_err.to_string())]),
        ),
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn execute_quick_excerpt(
    client: &LocalDaemonClient,
    tx: &std::sync::mpsc::Sender<BgEvent>,
    loc: Locale,
    raw_text: String,
    source_lang: Option<String>,
    source_buffer_name: Option<String>,
    fallback_default_buffer: String,
    from_background: bool,
) {
    let mut args = std::collections::BTreeMap::new();
    args.insert(
        "_fallback_default_buffer".to_string(),
        serde_json::Value::String(fallback_default_buffer.clone()),
    );
    args.insert(
        "_selection".to_string(),
        serde_json::Value::String(raw_text.clone()),
    );
    if let Some(src_buf) = source_buffer_name {
        args.insert("_source_buffer".to_string(), serde_json::Value::String(src_buf));
    }

    let req = InvokeTier1PluginRequest {
        slot: Some(PluginSlot::Command),
        action: Some("add-to-default-buffer".to_string()),
        block_id: None,
        expected_heads: Vec::new(),
        args,
        content: Some(raw_text.clone()),
        lang: Some(source_lang.clone().unwrap_or_else(|| "markdown".to_string())),
    };

    match client.invoke_tier1_plugin("quick-excerpt", &req).await {
        Ok(raw) => {
            let (applied_dto, tone, message) =
                map_quick_excerpt_plugin_ok(raw, loc, &fallback_default_buffer, from_background);
            if let Some(dto) = applied_dto {
                let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                    dto,
                    switch_and_focus: false,
                });
            }
            let _ = tx.send(BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            });
        }
        Err(ref err) if is_plugin_missing_err(err) => {
            let (resolved_lang, resolved_body) = resolve_excerpt_fallback(&raw_text, source_lang.as_deref());
            let safe_buf = crate::prefs::DesktopPrefs::sanitize_default_buffer_name(&fallback_default_buffer);
            let create_req =
                CreateBlockRequest::tier1(safe_buf.clone(), resolved_lang.clone(), resolved_body.clone());
            let create_res = match client.create_block(&create_req).await {
                Ok(dto) => Ok(dto),
                Err(TransportError::Api { status: 404, .. }) => match client.create_buffer(&safe_buf).await {
                    Ok(new_buf) => {
                        let retry_req = CreateBlockRequest::tier1(
                            new_buf.id.clone(),
                            resolved_lang.clone(),
                            resolved_body,
                        );
                        let _ = tx.send(BgEvent::BufferCreatedQuiet { buffer: new_buf });
                        client.create_block(&retry_req).await
                    }
                    Err(e) => Err(e),
                },
                Err(other) => Err(other),
            };
            match create_res {
                Ok(dto) => {
                    let buf_label = dto
                        .buffer_name
                        .clone()
                        .filter(|b| !b.trim().is_empty())
                        .unwrap_or(safe_buf);
                    let _ = tx.send(BgEvent::BlockCreatedInBuffer {
                        dto,
                        switch_and_focus: false,
                    });
                    let _ = tx.send(BgEvent::QuickExcerptFinished {
                        tone: HudTone::Success,
                        message: format_saved_excerpt_msg(loc, &buf_label, Some(&resolved_lang)),
                        from_background,
                    });
                }
                Err(fallback_err) => {
                    if fallback_err.is_upgrade_required() {
                        let _ = tx.send(BgEvent::UpgradeRequired {
                            min_version: extract_upgrade_min(&fallback_err),
                        });
                    }
                    let _ = tx.send(BgEvent::QuickExcerptFinished {
                        tone: HudTone::Error,
                        message: format_excerpt_transport_err(loc, &fallback_err),
                        from_background,
                    });
                }
            }
        }
        Err(err) => {
            if err.is_upgrade_required() {
                let _ = tx.send(BgEvent::UpgradeRequired {
                    min_version: extract_upgrade_min(&err),
                });
            }
            let _ = tx.send(BgEvent::QuickExcerptFinished {
                tone: HudTone::Error,
                message: format_excerpt_transport_err(loc, &err),
                from_background,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::protocol::ApiErrorBody;

    #[test]
    fn quick_excerpt_maps_insert_toast_parse_and_transport_errors() {
        let insert_raw = serde_json::json!({
            "result": {
                "kind": "insert_block",
                "buffer": "inbox",
                "lang": "rust",
                "content": "fn ok() {}"
            },
            "block": {
                "id": "blk-1",
                "buffer_id": "buf-inbox",
                "buffer_name": "notes",
                "position": "a0",
                "lang": "rust",
                "is_locked": false,
                "head_op_ids": ["op-1"],
                "updated_at_ms": 1
            }
        });
        let (dto, tone, msg) = map_quick_excerpt_plugin_ok(insert_raw, Locale::ZhCn, "inbox", true);
        assert!(dto.is_some());
        assert_eq!(tone, HudTone::Success);
        assert!(msg.contains("notes") && msg.contains("rust"), "got: {msg}");

        let empty_toast = serde_json::json!({
            "result": {
                "kind": "toast",
                "level": "info",
                "message": "No non-empty text selected to add."
            }
        });
        let (_, tone_bg, msg_bg) =
            map_quick_excerpt_plugin_ok(empty_toast.clone(), Locale::ZhCn, "inbox", true);
        assert_eq!(tone_bg, HudTone::Warning);
        assert_eq!(msg_bg, t(Locale::ZhCn).excerpt_no_selection_hud);
        let (_, tone_fg, msg_fg) = map_quick_excerpt_plugin_ok(empty_toast, Locale::ZhCn, "inbox", false);
        assert_eq!(tone_fg, HudTone::Warning);
        assert_eq!(msg_fg, t(Locale::ZhCn).excerpt_empty_toast);

        let bad_payload = serde_json::json!({ "result": { "kind": "unknown_variant" } });
        let (_, tone_bad, msg_bad) = map_quick_excerpt_plugin_ok(bad_payload, Locale::ZhCn, "inbox", true);
        assert_eq!(tone_bad, HudTone::Error);
        assert!(msg_bad.contains("一键摘录失败"), "got: {msg_bad}");

        let missing_err = TransportError::Api {
            status: 404,
            body: ApiErrorBody {
                code: "PLUGIN_NOT_FOUND".to_string(),
                message: "plugin not found".to_string(),
                hint: None,
                retryable: Some(false),
                details: None,
            },
        };
        assert!(is_plugin_missing_err(&missing_err));

        let err_500 = TransportError::Api {
            status: 500,
            body: ApiErrorBody {
                code: "PLUGIN_EXECUTION_FAILED".to_string(),
                message: "python crashed".to_string(),
                hint: None,
                retryable: Some(false),
                details: None,
            },
        };
        assert!(!is_plugin_missing_err(&err_500));
        let formatted_500 = format_excerpt_transport_err(Locale::ZhCn, &err_500);
        assert!(formatted_500.contains("python crashed"), "got: {formatted_500}");

        let offline = TransportError::DaemonUnavailable("socket missing".to_string());
        let formatted_offline = format_excerpt_transport_err(Locale::ZhCn, &offline);
        assert!(
            formatted_offline.contains(t(Locale::ZhCn).excerpt_service_offline_reason),
            "got: {formatted_offline}"
        );
    }

    #[tokio::test]
    async fn quick_excerpt_unconnected_client_emits_error_event() {
        let dir = std::env::temp_dir().join(format!(
            "mynote-qe-unconnected-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let client = LocalDaemonClient::new(&dir).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        execute_quick_excerpt(
            &client,
            &tx,
            Locale::ZhCn,
            "snippet".to_string(),
            None,
            None,
            "inbox".to_string(),
            true,
        )
        .await;
        let evt = rx.try_recv().expect("must emit QuickExcerptFinished");
        match evt {
            BgEvent::QuickExcerptFinished {
                tone,
                message,
                from_background,
            } => {
                assert_eq!(tone, HudTone::Error);
                assert!(from_background);
                assert!(
                    message.contains("一键摘录失败"),
                    "expected localized failure message, got: {message}"
                );
            }
            _ => panic!("unexpected BgEvent variant"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
