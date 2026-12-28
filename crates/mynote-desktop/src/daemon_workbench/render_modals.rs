use super::*;

impl DaemonWorkbenchView {
    pub(super) fn render_active_modal_layer(
        &self,
        buffers: &[crate::protocol::BufferDto],
        active_buf: Option<&str>,
        viewport_w: f32,
        pal: &EditorialPalette,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let s = t(self.prefs.locale);
        // Modal / Overlay layer
        let active_modal_layer: Option<AnyElement> = match &self.overlays.active_modal {
            ActiveModal::None => {
                if let Some(clip_id) = self.drawers.clipboard_drawer.lightbox_clip_id.clone() {
                    let e_close = cx.entity().clone();
                    let e_close_btn = cx.entity().clone();
                    let e_copy_btn = cx.entity().clone();
                    let e_save_btn = cx.entity().clone();
                    let copy_clip_id = clip_id.clone();
                    let save_clip_id = clip_id.clone();
                    let item_meta = self
                        .drawers
                        .clipboard_drawer
                        .items
                        .iter()
                        .find(|i| i.clip_id == clip_id)
                        .cloned();
                    let full_img = self.drawers.clipboard_drawer.full_image_cache.get(&clip_id);
                    let is_full_res = full_img.is_some();
                    let display_img = full_img.or_else(|| {
                        item_meta.as_ref().and_then(|i| {
                            self.drawers
                                .clipboard_drawer
                                .thumb_cache
                                .get_or_decode(&i.clip_id, i.thumb_data_url.as_deref())
                        })
                    });
                    let viewport_h = f32::from(window.viewport_size().height).max(480.0);
                    let avail_w = (viewport_w - 96.0).max(320.0);
                    let avail_h = (viewport_h - 160.0).max(240.0);

                    let meta_text = {
                        let dims = display_img
                            .as_ref()
                            .filter(|_| is_full_res)
                            .map(|(_, w, h)| (*w, *h))
                            .or_else(|| item_meta.as_ref().and_then(|i| i.width.zip(i.height)));
                        let bytes_str = item_meta
                            .as_ref()
                            .and_then(|i| i.blob_bytes)
                            .filter(|&b| b > 0)
                            .map(|b| {
                                let bf = b as f64;
                                if bf >= 1024.0 * 1024.0 {
                                    format!("{:.1} MiB", bf / (1024.0 * 1024.0))
                                } else if bf >= 1024.0 {
                                    format!("{:.1} KiB", bf / 1024.0)
                                } else {
                                    format!("{b} B")
                                }
                            });
                        let mut parts = Vec::new();
                        if let Some((w, h)) = dims {
                            parts.push(format!("{w} × {h}"));
                        }
                        if let Some(sz) = bytes_str {
                            parts.push(sz);
                        }
                        if self.drawers.clipboard_drawer.lightbox_loading && !is_full_res {
                            parts.push(s.clip_lightbox_loading.to_string());
                        } else if let Some(ref err) = self.drawers.clipboard_drawer.lightbox_error {
                            parts.push(format_placeholders(
                                s.clip_lightbox_unavailable,
                                &[("err", err.as_str())],
                            ));
                        }
                        if parts.is_empty() {
                            s.clip_lightbox_title.to_string()
                        } else {
                            parts.join(" · ")
                        }
                    };

                    Some(
                        div()
                            .id("clip-lightbox-backdrop")
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .p_6()
                            .bg(pal.scrim)
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                e_close.update(cx, |this, cx| {
                                    this.drawers.clipboard_drawer.lightbox_clip_id = None;
                                    this.drawers.clipboard_drawer.lightbox_loading = false;
                                    this.drawers.clipboard_drawer.lightbox_error = None;
                                    cx.notify();
                                });
                            })
                            .child(
                                ui_modal_surface(920.0, pal)
                                    .flex()
                                    .flex_col()
                                    .gap_2p5()
                                    .p_3()
                                    .child(
                                        div()
                                            .w_full()
                                            .flex()
                                            .items_center()
                                            .justify_between()
                                            .gap_4()
                                            .child(
                                                div()
                                                    .text_xs()
                                                    .font_features(tnum_features())
                                                    .text_color(pal.text_secondary)
                                                    .child(meta_text),
                                            )
                                            .child(
                                                div()
                                                    .flex()
                                                    .items_center()
                                                    .gap_1p5()
                                                    .child(
                                                        UiButton::new("clip-lb-copy")
                                                            .secondary()
                                                            .compact()
                                                            .icon(IconName::Copy)
                                                            .label(s.clip_lightbox_copy)
                                                            .on_click(move |_, _, cx| {
                                                                let cid = copy_clip_id.clone();
                                                                e_copy_btn.update(cx, |this, _| {
                                                                    this.bridge.send(BgCommand::ClipApply {
                                                                        clip_id: cid,
                                                                    });
                                                                });
                                                            }),
                                                    )
                                                    .child(
                                                        UiButton::new("clip-lb-save-as")
                                                            .secondary()
                                                            .compact()
                                                            .icon(IconName::Download)
                                                            .label(s.clip_save_as)
                                                            .on_click(move |_, window, cx| {
                                                                let cid = save_clip_id.clone();
                                                                e_save_btn.update(cx, |this, cx| {
                                                                    this.trigger_clip_save_as(
                                                                        cid, window, cx,
                                                                    );
                                                                });
                                                            }),
                                                    )
                                                    .child(ui_close_button(
                                                        "clip-lb-close",
                                                        s.common_close,
                                                        move |_, _, cx| {
                                                            e_close_btn.update(cx, |this, cx| {
                                                                this.drawers
                                                                    .clipboard_drawer
                                                                    .lightbox_clip_id = None;
                                                                this.drawers
                                                                    .clipboard_drawer
                                                                    .lightbox_loading = false;
                                                                this.drawers
                                                                    .clipboard_drawer
                                                                    .lightbox_error = None;
                                                                cx.notify();
                                                            });
                                                        },
                                                    )),
                                            ),
                                    )
                                    .when_some(display_img, |el, (render_img, w, h)| {
                                        let target_w = if is_full_res {
                                            w.max(1) as f32
                                        } else {
                                            item_meta.as_ref().and_then(|i| i.width).unwrap_or(w).max(1)
                                                as f32
                                        };
                                        let target_h = if is_full_res {
                                            h.max(1) as f32
                                        } else {
                                            item_meta.as_ref().and_then(|i| i.height).unwrap_or(h).max(1)
                                                as f32
                                        };
                                        let scale = (avail_w / target_w).min(avail_h / target_h).min(1.0);
                                        let disp_w = (target_w * scale).round().max(64.0);
                                        let disp_h = (target_h * scale).round().max(48.0);
                                        el.child(
                                            div()
                                                .rounded(px(6.0))
                                                .overflow_hidden()
                                                .bg(pal.bg_inset)
                                                .border_1()
                                                .border_color(pal.image_outline)
                                                .child(gpui_kit::img(render_img).w(px(disp_w)).h(px(disp_h))),
                                        )
                                    }),
                            )
                            .into_any_element(),
                    )
                } else {
                    None
                }
            }
            ActiveModal::QuickCapture => {
                let e_clear = cx.entity().clone();
                let e_hit = cx.entity().clone();
                let e_cap = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_quick_capture_modal(
                    &self.overlays.quick_capture,
                    self.prefs.locale,
                    QuickCaptureActions {
                        input: Some(self.inputs.quick_capture_input.clone()),
                        default_buffer: self.prefs.effective_default_buffer(),
                        on_clear: Some(Rc::new(move |win, cx| {
                            e_clear.update(cx, |this, cx| {
                                this.inputs.quick_capture_input.update(cx, |st, cx| {
                                    st.set_value("", win, cx);
                                    st.focus(win, cx);
                                });
                                this.overlays.quick_capture.scrub();
                                cx.notify();
                            });
                        })),
                        on_select_hit: Some(Rc::new(move |buf_id, blk_id, win, cx| {
                            e_hit.update(cx, |this, cx| {
                                this.jump_from_quick_capture(&buf_id, &blk_id, win, cx);
                            });
                        })),
                        on_capture_new: Some(Rc::new(move |win, cx| {
                            e_cap.update(cx, |this, cx| {
                                this.submit_quick_capture(true, win, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e_cls.update(cx, |this, cx| {
                                this.close_quick_capture(win, cx);
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::CommandPalette => {
                let e_exec = cx.entity().clone();
                let e_close = cx.entity().clone();
                let e_plugins = cx.entity().clone();
                Some(render_command_palette_modal(
                    &self.overlays.command_palette,
                    self.prefs.locale,
                    CommandPaletteActions {
                        query_input: Some(self.inputs.cmd_palette_input.clone()),
                        scroll_handle: Some(self.overlays.command_palette_scroll_handle.clone()),
                        plugin_count: self.drawers.plugin_manager.catalog.len(),
                        on_open_plugins: Some(Rc::new(move |_, cx| {
                            e_plugins.update(cx, |this, cx| {
                                this.open_plugins_modal(cx);
                            });
                        })),
                        on_execute: Some(Rc::new(move |act, win, cx| {
                            e_exec.update(cx, |this, cx| {
                                this.execute_command_palette_action(act, win, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e_close.update(cx, |this, cx| {
                                this.overlays.active_modal = ActiveModal::None;
                                this.restore_editor_focus(win, cx);
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::BufferSwitcher => {
                let e1 = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                Some(render_buffer_switcher_modal(
                    &self.overlays.buffer_switcher,
                    buffers,
                    active_buf,
                    self.prefs.locale,
                    BufferSwitcherActions {
                        query_input: Some(self.inputs.buffer_switcher_input.clone()),
                        on_select_buffer: Some(Rc::new(move |bid, _, cx| {
                            e1.update(cx, |this, cx| {
                                this.overlays.active_modal = ActiveModal::None;
                                this.switch_buffer(bid, cx);
                            });
                        })),
                        on_create_buffer: Some(Rc::new(move |name, _, cx| {
                            e2.update(cx, |this, cx| {
                                this.overlays.active_modal = ActiveModal::None;
                                this.bridge.send(BgCommand::CreateBuffer { name });
                                cx.notify();
                            });
                        })),
                        on_rename_buffer: Some(Rc::new(move |bid, name, win, cx| {
                            e3.update(cx, |this, cx| {
                                this.inputs.buffer_name_input.update(cx, |st, cx| {
                                    st.set_value(name.clone(), win, cx);
                                    st.focus(win, cx);
                                });
                                this.overlays.active_modal = ActiveModal::RenameBuffer {
                                    buffer_id: bid,
                                    current_name: name,
                                };
                                cx.notify();
                            });
                        })),
                        on_move_buffer: Some(Rc::new(move |bid, dir, _, cx| {
                            e4.update(cx, |this, _| {
                                let bufs = this.sync.buffers();
                                if let Some(ix) = bufs.iter().position(|b| b.id == bid) {
                                    let req = if dir < 0 && ix > 0 {
                                        PatchBufferRequest {
                                            name: None,
                                            before_id: Some(bufs[ix - 1].id.clone()),
                                            after_id: None,
                                        }
                                    } else if dir > 0 && ix + 1 < bufs.len() {
                                        PatchBufferRequest {
                                            name: None,
                                            before_id: None,
                                            after_id: Some(bufs[ix + 1].id.clone()),
                                        }
                                    } else {
                                        return;
                                    };
                                    this.bridge.send(BgCommand::PatchBuffer {
                                        buffer_id: bid,
                                        request: req,
                                    });
                                }
                            });
                        })),
                        on_delete_buffer: Some(Rc::new(move |bid, name, count, _, cx| {
                            e5.update(cx, |this, cx| {
                                this.overlays.active_modal = ActiveModal::ConfirmDeleteBuffer {
                                    buffer_id: bid,
                                    name,
                                    block_count: count,
                                };
                                cx.notify();
                            });
                        })),
                        on_close: Some(Rc::new(move |_, cx| {
                            e6.update(cx, |this, cx| {
                                this.overlays.active_modal = ActiveModal::None;
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::Shortcuts => {
                let e_close = cx.entity().clone();
                let e_prefs = cx.entity().clone();
                Some(render_shortcuts_modal(
                    &self.prefs,
                    Some(Rc::new(move |_, cx| {
                        e_prefs.update(cx, |this, cx| {
                            this.open_appearance_popover(cx);
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_close.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::PluginsManager => {
                let panel = render_plugin_manager_panel(
                    500,
                    &self.drawers.plugin_manager,
                    self.build_plugin_manager_actions(cx),
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-plugins-manager",
                    920.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    div().w_full().h(px(600.0)).child(panel).into_any_element(),
                    cx,
                ))
            }
            ActiveModal::DevicesAndSpace => {
                let panel = render_devices_panel(
                    400,
                    &self.drawers.devices_panel,
                    self.build_devices_panel_actions(cx),
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-devices-and-space",
                    680.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    div().w_full().h(px(580.0)).child(panel).into_any_element(),
                    cx,
                ))
            }
            ActiveModal::ShareBlock { block_id } => {
                let is_locked = self.sync.block(block_id).is_some_and(|e| e.is_locked());
                let body = render_share_block_modal(
                    is_locked,
                    &self.drawers.shares_panel,
                    self.build_share_block_actions(block_id.clone(), cx),
                    cx,
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-share-block",
                    560.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.drawers.shares_panel.zeroize_transient_url();
                            this.overlays.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    body,
                    cx,
                ))
            }
            ActiveModal::SharesManager => {
                let panel = render_shares_manager_panel(
                    &self.drawers.shares_panel,
                    self.build_shares_manager_actions(cx),
                    cx,
                );
                let e_close = cx.entity().clone();
                Some(crate::workbench_overlays::render_modal_backdrop(
                    "modal-shares-manager",
                    860.0,
                    Some(Rc::new(move |win, cx| {
                        e_close.update(cx, |this, cx| {
                            this.drawers.shares_panel.zeroize_transient_url();
                            this.overlays.active_modal = ActiveModal::None;
                            this.restore_editor_focus(win, cx);
                            cx.notify();
                        });
                    })),
                    div().w_full().h(px(580.0)).child(panel).into_any_element(),
                    cx,
                ))
            }
            ActiveModal::AppearancePopover => {
                let e1 = cx.entity().clone();
                let e_pal = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e_ln = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                let e7 = cx.entity().clone();
                let e8 = cx.entity().clone();
                let e9 = cx.entity().clone();
                let e10 = cx.entity().clone();
                let e_def_buf = cx.entity().clone();
                let e_rec = cx.entity().clone();
                let e_set_hk = cx.entity().clone();
                let e_copy_cmd = cx.entity().clone();
                Some(render_appearance_popover(
                    &self.prefs,
                    AppearancePopoverActions {
                        default_buffer_input: Some(self.inputs.default_buffer_pref_input.clone()),
                        on_save_default_buffer: Some(Rc::new(move |win, cx| {
                            e_def_buf.update(cx, |this, cx| {
                                this.save_default_buffer_pref(win, cx);
                            });
                        })),
                        on_set_theme: Some(Rc::new(move |pref, win, cx| {
                            e1.update(cx, |this, cx| this.apply_theme_pref(pref, win, cx));
                        })),
                        on_set_palette: Some(Rc::new(move |palette, win, cx| {
                            e_pal.update(cx, |this, cx| this.apply_palette_pref(palette, win, cx));
                        })),
                        on_set_locale: Some(Rc::new(move |loc, win, cx| {
                            e2.update(cx, |this, cx| this.apply_locale_pref(loc, win, cx));
                        })),
                        on_set_line_numbers: Some(Rc::new(move |mode, win, cx| {
                            e_ln.update(cx, |this, cx| this.apply_line_numbers_pref(mode, win, cx));
                        })),
                        on_toggle_vim: Some(Rc::new(move |_, cx| {
                            e3.update(cx, |this, cx| {
                                let next = !this.prefs.vim_enabled;
                                this.prefs.vim_enabled = next;
                                this.prefs.save();
                                this.blocks.vim.set_enabled(next);
                                cx.notify();
                            });
                        })),
                        on_set_hotkey: Some(Rc::new(move |preset, win, cx| {
                            e4.update(cx, |this, cx| {
                                let _ = this.set_global_hotkey_binding(
                                    GlobalHotkeySlot::ToggleWindow,
                                    GlobalHotkeyBinding::from_preset(preset),
                                    win,
                                    cx,
                                );
                            });
                        })),
                        recording_hotkey_slot: self.overlays.recording_hotkey_slot,
                        on_toggle_record_hotkey: Some(Rc::new(move |slot, win, cx| {
                            e_rec.update(cx, |this, cx| {
                                this.begin_or_toggle_hotkey_recording(slot, win, cx);
                            });
                        })),
                        on_set_global_hotkey: Some(Rc::new(move |slot, binding, win, cx| {
                            e_set_hk.update(cx, |this, cx| {
                                let _ = this.set_global_hotkey_binding(slot, binding, win, cx);
                            });
                        })),
                        on_copy_cli_command: Some(Rc::new(move |cmd, win, cx| {
                            e_copy_cmd.update(cx, |this, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(cmd));
                                this.push_toast(t(this.prefs.locale).common_copied.to_string(), win, cx);
                                cx.notify();
                            });
                        })),
                        on_toggle_hide_dock: Some(Rc::new(move |_, cx| {
                            e5.update(cx, |this, cx| {
                                let next = !this.prefs.hide_dock_icon;
                                this.prefs.hide_dock_icon = next;
                                this.prefs.save();
                                cx.set_activation_policy(if next {
                                    gpui_kit::ActivationPolicy::Accessory
                                } else {
                                    gpui_kit::ActivationPolicy::Regular
                                });
                                cx.notify();
                            });
                        })),
                        on_toggle_diagnostics: Some(Rc::new(move |_, cx| {
                            e6.update(cx, |this, cx| {
                                this.prefs.show_diagnostics = !this.prefs.show_diagnostics;
                                this.prefs.save();
                                cx.notify();
                            });
                        })),
                        on_open_shortcuts: Some(Rc::new(move |_, cx| {
                            e7.update(cx, |this, cx| {
                                this.overlays.recording_hotkey_slot = None;
                                this.overlays.active_modal = ActiveModal::Shortcuts;
                                cx.notify();
                            });
                        })),
                        on_open_plugins: Some(Rc::new(move |_, cx| {
                            e8.update(cx, |this, cx| this.open_plugins_modal(cx));
                        })),
                        on_open_devices: Some(Rc::new(move |_, cx| {
                            e9.update(cx, |this, cx| {
                                this.overlays.recording_hotkey_slot = None;
                                this.overlays.active_modal = ActiveModal::None;
                                this.open_drawer(ActiveDrawer::DevicesAndSpace, cx);
                            });
                        })),
                        on_close: Some(Rc::new(move |_, cx| {
                            e10.update(cx, |this, cx| {
                                this.overlays.recording_hotkey_slot = None;
                                this.overlays.active_modal = ActiveModal::None;
                                cx.notify();
                            });
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::VaultDialog => {
                let e1 = cx.entity().clone();
                let e2 = cx.entity().clone();
                let e3 = cx.entity().clone();
                let e4 = cx.entity().clone();
                let e5 = cx.entity().clone();
                let e6 = cx.entity().clone();
                let e7 = cx.entity().clone();
                let e8 = cx.entity().clone();
                let e9 = cx.entity().clone();
                let e10 = cx.entity().clone();
                let e11 = cx.entity().clone();
                let e12 = cx.entity().clone();
                Some(render_vault_dialog(
                    self.vault.is_locked(),
                    self.vault.has_vault_header(),
                    self.overlays.vault_dialog_tab,
                    &self.bridge.vault_panel,
                    &self.conn.blocked_ops,
                    self.prefs.locale,
                    VaultDialogActions {
                        passphrase_input: Some(self.bridge.vault_passphrase_input.clone()),
                        new_passphrase_input: Some(self.inputs.vault_new_pass_input.clone()),
                        confirm_passphrase_input: Some(self.inputs.vault_confirm_pass_input.clone()),
                        recovery_words_input: Some(self.inputs.vault_recovery_input.clone()),
                        on_select_tab: Some(Rc::new(move |tab, _, cx| {
                            e1.update(cx, |this, cx| {
                                this.overlays.vault_dialog_tab = tab;
                                this.bridge.vault_panel.error_message = None;
                                this.bridge.vault_panel.info_message = None;
                                cx.notify();
                            });
                        })),
                        on_biometric_unlock: Some(Rc::new(move |_, cx| {
                            e2.update(cx, |this, cx| {
                                let _ = this.trigger_biometric_unlock(cx);
                            });
                        })),
                        on_passphrase_unlock: Some(Rc::new(move |enable_bio, win, cx| {
                            e3.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge.vault_passphrase_input.read(cx).value().to_string(),
                                );
                                let _ = this
                                    .unlock_vault_with_passphrase_and_biometric(&pass, enable_bio, win, cx);
                            });
                        })),
                        on_toggle_enroll_checkbox: Some(Rc::new(move |checked, _, cx| {
                            e4.update(cx, |this, cx| {
                                this.bridge.vault_panel.enroll_on_passphrase_unlock = checked;
                                cx.notify();
                            });
                        })),
                        on_init_vault: Some(Rc::new(move |win, cx| {
                            e5.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge.vault_passphrase_input.read(cx).value().to_string(),
                                );
                                let confirm = Zeroizing::new(
                                    this.inputs.vault_confirm_pass_input.read(cx).value().to_string(),
                                );
                                if pass.chars().count() < 8 {
                                    this.bridge.vault_panel.error_message =
                                        Some(t(this.prefs.locale).vault_passphrase_too_short.to_string());
                                    cx.notify();
                                    return;
                                }
                                if pass.as_str() != confirm.as_str() {
                                    this.bridge.vault_panel.error_message =
                                        Some(t(this.prefs.locale).vault_err_mismatch.to_string());
                                    cx.notify();
                                    return;
                                }
                                if let Err(err) = this.initialize_vault_header(&pass, cx) {
                                    this.bridge.vault_panel.error_message = Some(err.message().to_string());
                                } else {
                                    this.clear_vault_passphrase_input(win, cx);
                                    this.close_vault_panel(win, cx);
                                }
                                cx.notify();
                            });
                        })),
                        on_change_passphrase: Some(Rc::new(move |win, cx| {
                            e6.update(cx, |this, cx| {
                                let p1 = Zeroizing::new(
                                    this.inputs.vault_new_pass_input.read(cx).value().to_string(),
                                );
                                let p2 = Zeroizing::new(
                                    this.inputs.vault_confirm_pass_input.read(cx).value().to_string(),
                                );
                                if p1.as_str() != p2.as_str() {
                                    this.bridge.vault_panel.error_message =
                                        Some(t(this.prefs.locale).vault_err_mismatch.to_string());
                                    cx.notify();
                                    return;
                                }
                                match this.change_vault_passphrase(&p1, cx) {
                                    Ok(()) => {
                                        this.clear_vault_passphrase_input(win, cx);
                                        this.close_vault_panel(win, cx);
                                    }
                                    Err(err) => {
                                        this.bridge.vault_panel.error_message =
                                            Some(err.message().to_string());
                                    }
                                }
                                cx.notify();
                            });
                        })),
                        on_recover_with_words: Some(Rc::new(move |win, cx| {
                            e7.update(cx, |this, cx| {
                                let words = Zeroizing::new(
                                    this.inputs.vault_recovery_input.read(cx).value().to_string(),
                                );
                                if let Err(err) = this.unlock_vault_with_recovery(&words, win, cx) {
                                    this.bridge.vault_panel.error_message = Some(err.message().to_string());
                                }
                                cx.notify();
                            });
                        })),
                        on_enroll_biometric: Some(Rc::new(move |win, cx| {
                            e8.update(cx, |this, cx| {
                                let pass = Zeroizing::new(
                                    this.bridge.vault_passphrase_input.read(cx).value().to_string(),
                                );
                                let _ = this.enroll_biometric_with_passphrase(&pass, win, cx);
                            });
                        })),
                        on_disable_biometric: Some(Rc::new(move |_, cx| {
                            e9.update(cx, |this, cx| this.disable_biometric_unlock(cx));
                        })),
                        on_lock_now: Some(Rc::new(move |win, cx| {
                            e10.update(cx, |this, cx| {
                                let _ = this.hide_or_lock_atomic(win, cx);
                            });
                        })),
                        on_rekey_blocked_ops: Some(Rc::new(move |_, cx| {
                            e11.update(cx, |this, cx| {
                                for op in this.conn.blocked_ops.clone() {
                                    let Some(ref mnw) = op.mnw1_b64 else {
                                        continue;
                                    };
                                    if let Ok(pt) = this.vault.decrypt_raw_b64(
                                        &op.block_id,
                                        &op.op_id,
                                        &op.old_key_id,
                                        &op.mnb1_b64,
                                        mnw,
                                    ) && let Ok(rekey) =
                                        this.vault.seal_fresh_rekey_payload(&op.block_id, &pt)
                                    {
                                        this.bridge.send(BgCommand::RekeyBlockedOp {
                                            op_id: op.op_id,
                                            request: Tier2RekeyPayload {
                                                op_id: rekey.op_id,
                                                key_id: rekey.key_id,
                                                mnb1_b64: rekey.mnb1_b64,
                                                mnw1_b64: rekey.mnw1_b64,
                                            },
                                        });
                                    }
                                }
                                this.bridge.send(BgCommand::LoadBlockedOps);
                                cx.notify();
                            });
                        })),
                        on_close: Some(Rc::new(move |win, cx| {
                            e12.update(cx, |this, cx| this.close_vault_panel(win, cx));
                        })),
                    },
                    cx,
                ))
            }
            ActiveModal::VaultBlockHint { mode } => {
                let e_sub = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_vault_block_hint_modal(
                    mode,
                    &self.inputs.vault_hint_input,
                    self.prefs.locale,
                    Some(Rc::new(move |win, cx| {
                        e_sub.update(cx, |this, cx| this.submit_vault_block_hint_modal(win, cx));
                    })),
                    Some(Rc::new(move |win, cx| {
                        e_cls.update(cx, |this, cx| this.close_vault_block_hint_modal(win, cx));
                    })),
                    cx,
                ))
            }
            ActiveModal::NewBuffer | ActiveModal::RenameBuffer { .. } => {
                let is_rename = matches!(self.overlays.active_modal, ActiveModal::RenameBuffer { .. });
                let e_sub = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_buffer_name_modal(
                    is_rename,
                    &self.inputs.buffer_name_input,
                    self.prefs.locale,
                    Some(Rc::new(move |win, cx| {
                        e_sub.update(cx, |this, cx| this.submit_buffer_name_modal(win, cx));
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::ConfirmDeleteBuffer {
                buffer_id,
                name,
                block_count,
            } => {
                let bid = buffer_id.clone();
                let e_ok = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_confirm_delete_buffer_modal(
                    name,
                    *block_count,
                    self.prefs.locale,
                    Some(Rc::new(move |_, cx| {
                        let target = bid.clone();
                        e_ok.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            this.bridge.send(BgCommand::DeleteBuffer { buffer_id: target });
                            cx.notify();
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::LanguagePicker { block_id } => {
                let current_lang = self
                    .sync
                    .block(block_id)
                    .map(|b| b.confirmed.lang.clone())
                    .unwrap_or_else(|| "markdown".to_string());
                let bid = block_id.clone();
                let e_sel = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(render_language_picker_modal(
                    &current_lang,
                    self.prefs.locale,
                    Some(Rc::new(move |lang, _, cx| {
                        let target = bid.clone();
                        e_sel.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            if !supports_rich_view_mode(lang) {
                                this.blocks.view_modes.remove(&target);
                            }
                            this.bridge.send(BgCommand::PatchBlockLang {
                                block_id: target,
                                lang: lang.to_string(),
                            });
                            cx.notify();
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
            ActiveModal::MoveBlockToBuffer { block_id } => {
                let current_buf_id = self
                    .sync
                    .block(block_id)
                    .map(|b| b.confirmed.buffer_id.clone())
                    .or_else(|| active_buf.map(ToOwned::to_owned))
                    .unwrap_or_default();
                let bid = block_id.clone();
                let e_sel = cx.entity().clone();
                let e_cls = cx.entity().clone();
                Some(crate::workbench_overlays::render_move_block_to_buffer_modal(
                    buffers,
                    &current_buf_id,
                    self.prefs.locale,
                    Some(Rc::new(move |target_buf_id, _, cx| {
                        let source_bid = bid.clone();
                        e_sel.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            this.move_block_to_buffer(source_bid, target_buf_id, cx);
                        });
                    })),
                    Some(Rc::new(move |_, cx| {
                        e_cls.update(cx, |this, cx| {
                            this.overlays.active_modal = ActiveModal::None;
                            cx.notify();
                        });
                    })),
                    cx,
                ))
            }
        };
        active_modal_layer
    }

    pub(super) fn render_new_block_popover(
        &self,
        mut root_shell: gpui_kit::Stateful<gpui_kit::Div>,
        pal: &EditorialPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::Stateful<gpui_kit::Div> {
        let s = t(self.prefs.locale);
        if self.menus.new_block_menu_open && self.overlays.active_modal == ActiveModal::None {
            let opt_row = |id: &'static str,
                           icon: IconName,
                           icon_bg: gpui_kit::Hsla,
                           icon_fg: gpui_kit::Hsla,
                           title: &'static str,
                           desc: &'static str| {
                div()
                    .id(id)
                    .w_full()
                    .flex()
                    .items_start()
                    .gap_2p5()
                    .px_2p5()
                    .py_2()
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .hover(|h| h.bg(pal.bg_hover))
                    .active(|a| a.bg(pal.bg_active))
                    .child(
                        div()
                            .w(px(26.0))
                            .h(px(26.0))
                            .flex_shrink_0()
                            .rounded(px(7.0))
                            .bg(icon_bg)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(Icon::new(icon).with_size(px(14.0)).text_color(icon_fg)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_xs()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text)
                                    .child(title),
                            )
                            .child(div().text_xs().text_color(pal.text_muted).child(desc)),
                    )
            };
            let popover_card = ui_popover_surface("tb-new-block-popover", R_POPOVER, pal)
                .w(px(256.0))
                .p(px(6.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    opt_row(
                        "new-blk-opt-markdown",
                        IconName::FileText,
                        pal.accent.opacity(0.11),
                        pal.accent,
                        s.new_block_kind_markdown,
                        s.new_block_kind_markdown_desc,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_block_with_lang("markdown", cx);
                    })),
                )
                .child(
                    opt_row(
                        "new-blk-opt-code",
                        IconName::Code,
                        pal.accent.opacity(0.11),
                        pal.accent,
                        s.new_block_kind_code,
                        s.new_block_kind_code_desc,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.create_new_block_with_lang("rust", cx);
                    })),
                )
                .child(
                    opt_row(
                        "new-blk-opt-vault",
                        IconName::Lock,
                        pal.amber_soft,
                        pal.amber,
                        s.new_block_kind_vault,
                        s.new_block_kind_vault_desc,
                    )
                    .on_click(cx.listener(|this, _, window, cx| {
                        let after_id = this.blocks.focused_block_id.clone();
                        this.menus.new_block_menu_open = false;
                        this.begin_new_vault_block(after_id, window, cx);
                    })),
                );

            let anchor_bounds = (*self.menus.new_block_anchor_bounds.borrow())
                .filter(|b| b.size.width > px(0.0) && b.size.height > px(0.0));
            if let Some(bounds) = anchor_bounds {
                root_shell = root_shell
                    .child(
                        div()
                            .id("tb-new-block-popover-backdrop")
                            .absolute()
                            .inset_0()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, _, cx| {
                                    this.menus.new_block_menu_open = false;
                                    cx.notify();
                                }),
                            ),
                    )
                    .child(
                        deferred(
                            Positioner::side(bounds)
                                .placement(Placement::Bottom)
                                .align(Align::End)
                                .offset(px(6.0))
                                .margin(px(8.0))
                                .occlude()
                                .child(popover_card),
                        )
                        .with_priority(POPUP_PRIORITY),
                    );
            } else {
                root_shell = root_shell.child(
                    div()
                        .id("tb-new-block-popover-backdrop")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_start()
                        .justify_end()
                        .pt(px(44.0))
                        .pr(px(108.0))
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(|this, _, _, cx| {
                                this.menus.new_block_menu_open = false;
                                cx.notify();
                            }),
                        )
                        .child(popover_card),
                );
            }
        }
        root_shell
    }
}
