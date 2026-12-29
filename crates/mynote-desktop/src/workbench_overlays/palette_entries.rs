use super::*;

pub fn build_command_palette_entries(
    locale: Locale,
    focused_lang: Option<&str>,
    focused_block_locked: bool,
    vault_unlocked: bool,
    catalog: &[PluginCatalogItem],
) -> Vec<CommandPaletteEntry> {
    let s = t(locale);
    let builtin =
        |id: &str, title: String, shortcut: Option<&str>, action: CommandPaletteAction| CommandPaletteEntry {
            id: id.into(),
            group: s.cmd_group_builtin.into(),
            title,
            subtitle: None,
            plugin_tag: None,
            search_keywords: String::new(),
            shortcut: shortcut.map(format_shortcut),
            badge: None,
            disabled_reason: None,
            action,
        };
    let builtin_kw = |id: &str, title: String, keywords: &str, action: CommandPaletteAction| {
        let mut entry = builtin(id, title, None, action);
        entry.search_keywords = keywords.into();
        entry
    };
    let entries = vec![
        builtin(
            "cmd-new-block",
            s.topbar_new_block.into(),
            Some("Mod+Enter"),
            CommandPaletteAction::NewBlock,
        ),
        builtin(
            "cmd-new-buffer",
            if locale == Locale::ZhCn {
                "新建笔记本"
            } else {
                "New Notebook"
            }
            .into(),
            Some("Mod+N"),
            CommandPaletteAction::NewBuffer,
        ),
        builtin(
            "cmd-switch-buffer",
            s.shortcuts_item_switch_buffer.into(),
            Some("Mod+P"),
            CommandPaletteAction::OpenBufferSwitcher,
        ),
        builtin(
            "cmd-find",
            s.topbar_find.into(),
            Some("Mod+F"),
            CommandPaletteAction::ToggleFindBar,
        ),
        builtin(
            "cmd-sidebar",
            if locale == Locale::ZhCn {
                "显示 / 隐藏侧边栏"
            } else {
                "Toggle Sidebar"
            }
            .into(),
            Some("Mod+B"),
            CommandPaletteAction::ToggleSidebar,
        ),
        builtin(
            "cmd-clip",
            s.clip_title.into(),
            Some("Mod+\\"),
            CommandPaletteAction::ToggleClipboard,
        ),
        builtin(
            "cmd-history",
            s.block_history.into(),
            None,
            CommandPaletteAction::OpenHistory,
        ),
        builtin(
            "cmd-trash",
            s.trash_title.into(),
            None,
            CommandPaletteAction::OpenTrash,
        ),
        builtin(
            "cmd-devices",
            s.devices_title.into(),
            None,
            CommandPaletteAction::OpenDevices,
        ),
        builtin(
            "cmd-plugins",
            s.plugins_title.into(),
            None,
            CommandPaletteAction::OpenPlugins,
        ),
        builtin(
            "cmd-share-block",
            if locale == Locale::ZhCn {
                "分享当前内容块..."
            } else {
                "Share Focused Block..."
            }
            .into(),
            None,
            CommandPaletteAction::ShareFocusedBlock,
        ),
        builtin(
            "cmd-shares-manager",
            if locale == Locale::ZhCn {
                "管理已分享链接"
            } else {
                "Manage Shared Links"
            }
            .into(),
            None,
            CommandPaletteAction::OpenSharesManager,
        ),
        builtin(
            "cmd-vault",
            if vault_unlocked {
                s.vault_lock_now_btn.into()
            } else {
                s.vault_unlock_action.into()
            },
            Some("Mod+Shift+L"),
            CommandPaletteAction::ToggleVault,
        ),
        builtin(
            "cmd-format",
            s.block_format.into(),
            Some("Mod+Shift+F"),
            CommandPaletteAction::FormatFocusedBlock,
        ),
        builtin(
            "cmd-copy-block",
            s.block_copy.into(),
            Some("Mod+Shift+C"),
            CommandPaletteAction::CopyFocusedBlock,
        ),
        {
            let mut copy_id_entry = builtin_kw(
                "cmd-copy-block-id",
                s.block_copy_id.into(),
                "id ulid block id copy agent locate 唯一 标识 定位 块id",
                CommandPaletteAction::CopyFocusedBlockId,
            );
            copy_id_entry.shortcut = Some(format_shortcut("Mod+Alt+C"));
            copy_id_entry
        },
        builtin(
            "cmd-quick-capture",
            s.shortcuts_item_quick_capture.into(),
            Some("Mod+Shift+N"),
            CommandPaletteAction::ToggleQuickCapture,
        ),
        builtin(
            "cmd-reader-mode",
            s.shortcuts_item_reader_mode.into(),
            Some("Mod+Shift+R"),
            CommandPaletteAction::ToggleReaderMode,
        ),
        builtin(
            "cmd-cycle-view",
            s.shortcuts_item_toggle_markdown.into(),
            Some("Mod+E"),
            CommandPaletteAction::CycleViewMode,
        ),
        builtin(
            "cmd-toggle-split-view",
            s.shortcuts_item_toggle_split.into(),
            Some("Mod+Shift+E"),
            CommandPaletteAction::ToggleBlockSplitMode,
        ),
        builtin(
            "cmd-mode-source",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_source),
            Some("Mod+Alt+1"),
            CommandPaletteAction::SetBlockModeSource,
        ),
        builtin(
            "cmd-mode-split",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_split),
            Some("Mod+Alt+2"),
            CommandPaletteAction::SetBlockModeSplit,
        ),
        builtin(
            "cmd-mode-preview",
            format!("{} · {}", s.shortcuts_item_toggle_markdown, s.block_mode_preview),
            Some("Mod+Alt+3"),
            CommandPaletteAction::SetBlockModePreview,
        ),
        builtin_kw(
            "cmd-cycle-line-numbers",
            s.cmd_cycle_line_numbers.into(),
            "line number 行号 gutter code",
            CommandPaletteAction::CycleLineNumbers,
        ),
        builtin_kw(
            "cmd-toggle-collapse-block",
            format!("{} / {}", s.block_collapse_card, s.block_expand_card),
            "collapse expand fold 收起 展开 折叠 block",
            CommandPaletteAction::ToggleCollapseBlock,
        ),
        {
            let mut e = builtin_kw(
                "cmd-collapse-all-blocks",
                s.topbar_collapse_all_blocks.into(),
                "collapse all blocks fold outline summary 收起 全部 所有 折叠 块",
                CommandPaletteAction::CollapseAllBlocks,
            );
            e.shortcut = Some(format_shortcut("Mod+Alt+["));
            e
        },
        {
            let mut e = builtin_kw(
                "cmd-expand-all-blocks",
                s.topbar_expand_all_blocks.into(),
                "expand all blocks unfold open 展开 全部 所有 块",
                CommandPaletteAction::ExpandAllBlocks,
            );
            e.shortcut = Some(format_shortcut("Mod+Alt+]"));
            e
        },
        builtin_kw(
            "cmd-fold-all",
            s.block_fold_all.into(),
            "fold all collapse 折叠 全部",
            CommandPaletteAction::FoldAllBlock,
        ),
        builtin_kw(
            "cmd-unfold-all",
            s.block_unfold_all.into(),
            "unfold all expand 展开 全部",
            CommandPaletteAction::UnfoldAllBlock,
        ),
        builtin_kw(
            "cmd-fold-level-1",
            s.block_fold_level_1.into(),
            "fold level 1 heading 折叠 一级",
            CommandPaletteAction::FoldBlockLevel(1),
        ),
        builtin_kw(
            "cmd-fold-level-2",
            s.block_fold_level_2.into(),
            "fold level 2 heading 折叠 二级",
            CommandPaletteAction::FoldBlockLevel(2),
        ),
        builtin(
            "cmd-lang-picker",
            s.block_lang_label.into(),
            Some("Mod+L"),
            CommandPaletteAction::OpenLanguagePicker,
        ),
        builtin_kw(
            "cmd-move-block-to-notebook",
            s.cmd_move_block_to_notebook.into(),
            "move notebook buffer 移动 笔记本 所属",
            CommandPaletteAction::MoveBlockToBuffer,
        ),
        builtin(
            "cmd-sync-now",
            s.devices_sync_now.into(),
            None,
            CommandPaletteAction::TriggerSyncNow,
        ),
        builtin(
            "cmd-theme-system",
            format!("{} · {}", s.theme_label, s.theme_system),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::System),
        ),
        builtin(
            "cmd-theme-light",
            format!("{} · {}", s.theme_label, s.theme_light),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::Light),
        ),
        builtin(
            "cmd-theme-dark",
            format!("{} · {}", s.theme_label, s.theme_dark),
            None,
            CommandPaletteAction::SwitchTheme(ThemePreference::Dark),
        ),
        builtin(
            "cmd-palette-warm",
            s.cmd_palette_warm.into(),
            None,
            CommandPaletteAction::SwitchPalette(ThemePalette::EditorialWarm),
        ),
        builtin(
            "cmd-palette-quartz",
            s.cmd_palette_quartz.into(),
            None,
            CommandPaletteAction::SwitchPalette(ThemePalette::QuartzCool),
        ),
        builtin(
            "cmd-locale",
            s.lang_switch_label.into(),
            None,
            CommandPaletteAction::ToggleLocale,
        ),
        builtin(
            "cmd-vim",
            s.topbar_vim.into(),
            None,
            CommandPaletteAction::ToggleVimMode,
        ),
        builtin(
            "cmd-shortcuts",
            s.topbar_shortcuts.into(),
            Some("Mod+/"),
            CommandPaletteAction::OpenShortcuts,
        ),
    ];

    let is_zh = locale == Locale::ZhCn;
    // Rank deduplicated plugin actions by enabled state + focused block language affinity and place them FIRST
    // (matching Web's Command Palette where plugin actions appear immediately above the fold).
    let mut plugin_entries: Vec<(bool, bool, CommandPaletteEntry)> = Vec::new();
    for item in catalog {
        if item.summary.id == "quick-excerpt" {
            continue;
        }
        let is_exec = item.summary.runtime.eq_ignore_ascii_case("exec");
        let is_tier2 = item.summary.tier2_capable && !is_exec;
        let badge = if is_tier2 {
            s.plugins_runtime_vault_safe.to_string()
        } else if is_exec {
            s.plugins_runtime_local_tool.to_string()
        } else {
            s.plugins_runtime_standard_sandbox.to_string()
        };
        let (loc_name, loc_desc) = crate::workbench_panels::localized_plugin_title_and_desc(
            &item.summary.id,
            &item.summary.name,
            item.summary.description.as_deref(),
            is_zh,
        );
        let short_name =
            crate::workbench_panels::localized_plugin_short_name(&item.summary.id, &item.summary.name, is_zh);
        let deduped = crate::workbench_panels::deduplicated_plugin_actions(&item.actions);
        for act in deduped {
            let lang_matches = act.languages.is_empty()
                || focused_lang.is_some_and(|l| {
                    act.languages
                        .iter()
                        .any(|candidate| candidate.eq_ignore_ascii_case(l))
                });
            let is_lang_specific_match = !act.languages.is_empty() && lang_matches;
            let disabled_reason = if focused_block_locked {
                if !vault_unlocked {
                    Some(s.vault_locked.to_string())
                } else if !is_tier2 {
                    Some(s.plugins_runtime_standard_sandbox.to_string())
                } else if !lang_matches {
                    Some(crate::workbench_panels::format_required_languages_hint(
                        &act.languages,
                        is_zh,
                    ))
                } else {
                    None
                }
            } else if !lang_matches {
                Some(crate::workbench_panels::format_required_languages_hint(
                    &act.languages,
                    is_zh,
                ))
            } else if focused_lang.is_none() && act.slot != PluginSlot::Command {
                Some(
                    if is_zh {
                        "需先选中块"
                    } else {
                        "No active block"
                    }
                    .to_string(),
                )
            } else {
                None
            };
            let meta = crate::workbench_panels::localized_plugin_action_meta(
                &item.summary.id,
                act.slot,
                &act.action_id,
                &act.title,
                &act.languages,
                loc_desc.as_deref(),
                is_zh,
            );
            let is_enabled = disabled_reason.is_none();
            let search_keywords = format!(
                "{} {} {} {} {} {} {}",
                item.summary.id,
                loc_name,
                item.summary.name,
                act.action_id,
                act.title,
                act.slot.as_str(),
                act.languages.join(" "),
            );
            plugin_entries.push((
                is_enabled,
                is_lang_specific_match,
                CommandPaletteEntry {
                    id: format!(
                        "plugin-{}-{}-{}",
                        item.summary.id,
                        act.slot.as_str(),
                        act.action_id
                    ),
                    group: s.cmd_group_plugins.into(),
                    title: meta.title,
                    subtitle: Some(meta.description),
                    plugin_tag: Some(format!("{short_name} · {}", meta.slot_label)),
                    search_keywords,
                    shortcut: None,
                    badge: Some(badge.clone()),
                    disabled_reason,
                    action: CommandPaletteAction::InvokePlugin {
                        plugin_id: item.summary.id.clone(),
                        slot: act.slot,
                        action_id: act.action_id.clone(),
                        requires_vault: is_tier2,
                    },
                },
            ));
        }
    }
    plugin_entries.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    let mut final_entries: Vec<CommandPaletteEntry> =
        plugin_entries.into_iter().map(|(_, _, entry)| entry).collect();
    final_entries.extend(entries);
    final_entries
}
