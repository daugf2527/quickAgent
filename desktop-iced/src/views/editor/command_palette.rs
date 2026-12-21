//! Unified VS Code Quick Open & Command Palette (`Ctrl+P` / `Ctrl+Shift+P` / `F1` / `@` / `:`).

use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::workspace_basename;
use crate::state::{
    AppRuntime, CommandPaletteEntry, EditorMessage, Message, PaletteMode,
};
use crate::theme::{Palette, borderless_input, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, mouse_area, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Shadow, Vector};

pub const PALETTE_COMMANDS: &[CommandPaletteEntry] = &[
    CommandPaletteEntry { id: "file.save", label: "保存当前文件", category: "文件", shortcut: "Ctrl+S" },
    CommandPaletteEntry { id: "file.save_all", label: "全部保存", category: "文件", shortcut: "Ctrl+K S" },
    CommandPaletteEntry { id: "file.new", label: "在工作区新建文件", category: "文件", shortcut: "" },
    CommandPaletteEntry { id: "file.auto_save", label: "切换自动保存 (Auto Save)", category: "文件", shortcut: "" },
    CommandPaletteEntry { id: "tab.close", label: "关闭当前标签页", category: "视图", shortcut: "Ctrl+W" },
    CommandPaletteEntry { id: "tab.close_others", label: "关闭其他标签页", category: "视图", shortcut: "" },
    CommandPaletteEntry { id: "tab.close_saved", label: "关闭已保存的标签页", category: "视图", shortcut: "" },
    CommandPaletteEntry { id: "tab.close_all", label: "关闭全部标签页", category: "视图", shortcut: "" },
    CommandPaletteEntry { id: "tab.reopen", label: "重新打开已关闭的标签页", category: "视图", shortcut: "Ctrl+Shift+T" },
    CommandPaletteEntry { id: "view.split", label: "拆分 / 合并编辑器分屏", category: "视图", shortcut: "Ctrl+\\" },
    CommandPaletteEntry { id: "view.sidebar", label: "切换主侧边栏", category: "视图", shortcut: "Ctrl+B" },
    CommandPaletteEntry { id: "view.bottom", label: "切换底部面板", category: "视图", shortcut: "Ctrl+J" },
    CommandPaletteEntry { id: "view.terminal", label: "切换集成终端 (Terminal)", category: "视图", shortcut: "Ctrl+`" },
    CommandPaletteEntry { id: "view.problems", label: "切换「问题 (Problems)」面板", category: "视图", shortcut: "Ctrl+Shift+M" },
    CommandPaletteEntry { id: "view.ai_panel", label: "切换右侧 AI 对话栏", category: "视图", shortcut: "Ctrl+Alt+B" },
    CommandPaletteEntry { id: "view.search", label: "全局工作区搜索", category: "搜索", shortcut: "Ctrl+Shift+F" },
    CommandPaletteEntry { id: "view.replace_in_files", label: "全局工作区替换", category: "搜索", shortcut: "Ctrl+Shift+H" },
    CommandPaletteEntry { id: "view.scm", label: "源代码管理 (Git 变更)", category: "视图", shortcut: "Ctrl+Shift+G" },
    CommandPaletteEntry { id: "view.word_wrap", label: "切换自动折行 (Word Wrap)", category: "视图", shortcut: "Alt+Z" },
    CommandPaletteEntry { id: "view.zoom_in", label: "放大编辑器字号", category: "视图", shortcut: "Ctrl+=" },
    CommandPaletteEntry { id: "view.zoom_out", label: "缩小编辑器字号", category: "视图", shortcut: "Ctrl+-" },
    CommandPaletteEntry { id: "view.theme", label: "切换明暗主题", category: "首选项", shortcut: "" },
    CommandPaletteEntry { id: "edit.find", label: "在当前文件中查找", category: "编辑", shortcut: "Ctrl+F" },
    CommandPaletteEntry { id: "edit.replace", label: "在当前文件中查找并替换", category: "编辑", shortcut: "Ctrl+H" },
    CommandPaletteEntry { id: "edit.goto_line", label: "跳转到指定行号", category: "导航", shortcut: "Ctrl+G" },
    CommandPaletteEntry { id: "edit.goto_symbol", label: "跳转到当前文件符号 (@)", category: "导航", shortcut: "Ctrl+Shift+O" },
    CommandPaletteEntry { id: "edit.format", label: "格式化当前文档 (LSP)", category: "编辑", shortcut: "Shift+Alt+F" },
    CommandPaletteEntry { id: "edit.fold_all", label: "折叠全部代码块", category: "编辑", shortcut: "" },
    CommandPaletteEntry { id: "edit.unfold_all", label: "展开全部代码块", category: "编辑", shortcut: "" },
    CommandPaletteEntry { id: "edit.indent", label: "切换缩进规格 (空格 4 / 空格 2 / Tab)", category: "编辑", shortcut: "" },
    CommandPaletteEntry { id: "edit.eol", label: "切换行尾序列 (LF / CRLF)", category: "编辑", shortcut: "" },
    CommandPaletteEntry { id: "lsp.restart", label: "重启当前语言 LSP 服务", category: "LSP", shortcut: "" },
    CommandPaletteEntry { id: "lsp.definition", label: "转到符号定义", category: "LSP", shortcut: "F12" },
    CommandPaletteEntry { id: "lsp.references", label: "查找所有引用", category: "LSP", shortcut: "Shift+F12" },
    CommandPaletteEntry { id: "session.pin", label: "置顶 / 取消置顶当前会话", category: "会话", shortcut: "Alt+Shift+P" },
    CommandPaletteEntry { id: "window.pin", label: "切换窗口置顶", category: "窗口", shortcut: "Ctrl+Alt+P" },
];

pub fn filter_palette_commands(query: &str) -> Vec<&'static CommandPaletteEntry> {
    let q = query.trim().to_ascii_lowercase();
    if q.is_empty() {
        return PALETTE_COMMANDS.iter().collect();
    }
    PALETTE_COMMANDS
        .iter()
        .filter(|cmd| {
            cmd.label.to_ascii_lowercase().contains(&q)
                || cmd.category.to_ascii_lowercase().contains(&q)
                || cmd.id.to_ascii_lowercase().contains(&q)
                || cmd.shortcut.to_ascii_lowercase().contains(&q)
        })
        .collect()
}

pub fn view_command_palette_overlay<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    let ed = &app.editor;
    if !ed.quick_open_visible {
        return None;
    }
    let (ink1, ink2, ink3) = (rgba(p.ink_1), rgba(p.ink_2), rgba(p.ink_3));
    let brand_deep = rgba(p.brand_deep);
    let mode = ed.palette_mode();
    let stripped = ed.palette_stripped_query();

    let mut list = column![].spacing(2).width(Length::Fill);
    let total_candidates: usize;

    match mode {
        PaletteMode::Commands => {
            let cmds = filter_palette_commands(stripped);
            total_candidates = cmds.len();
            if cmds.is_empty() {
                list = list.push(
                    container(
                        text("未找到匹配的命令")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([16, 12]),
                );
            } else {
                for (idx, cmd) in cmds.iter().enumerate() {
                    let selected = idx == ed.quick_open_selected;
                    let mut r = row![
                        container(
                            text(cmd.category)
                                .size(9.5)
                                .font(semibold_font())
                                .shaping(text::Shaping::Advanced)
                                .color(if selected { brand_deep } else { ink3 }),
                        )
                        .padding([1, 5])
                        .style(move |_| flat_surface(p.bg_tint_solid, 4.0.into())),
                        text(cmd.label)
                            .size(12.0)
                            .font(if selected { semibold_font() } else { ui_font() })
                            .wrapping(text::Wrapping::None)
                            .shaping(text::Shaping::Advanced)
                            .color(if selected { brand_deep } else { ink1 }),
                        space::horizontal(),
                    ]
                    .spacing(7)
                    .align_y(Alignment::Center)
                    .width(Length::Fill);
                    if !cmd.shortcut.is_empty() {
                        r = r.push(
                            text(cmd.shortcut)
                                .size(10.5)
                                .font(mono_font())
                                .wrapping(text::Wrapping::None)
                                .color(ink3),
                        );
                    }
                    list = list.push(
                        button(r)
                            .width(Length::Fill)
                            .padding([6, 10])
                            .style(flat_button(
                                if selected { p.brand_soft } else { Color::TRANSPARENT },
                                p.bg_tint_hover,
                                ink1,
                                7.0.into(),
                            ))
                            .on_press(Message::Editor(EditorMessage::RunPaletteCommand(
                                cmd.id.to_owned(),
                            ))),
                    );
                }
            }
        }
        PaletteMode::Symbols => {
            let all_syms = app
                .active_preview_tab()
                .map(|t| t.code.outline())
                .unwrap_or_default();
            let q_lower = stripped.to_ascii_lowercase();
            let syms: Vec<_> = all_syms
                .into_iter()
                .filter(|s| q_lower.is_empty() || s.name.to_ascii_lowercase().contains(&q_lower))
                .take(80)
                .collect();
            total_candidates = syms.len();
            if syms.is_empty() {
                list = list.push(
                    container(
                        text("当前文件未匹配到符号大纲")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([16, 12]),
                );
            } else {
                let active_path = app
                    .active_preview_tab()
                    .map(|t| t.path.clone())
                    .unwrap_or_default();
                for (idx, sym) in syms.iter().enumerate() {
                    let selected = idx == ed.quick_open_selected;
                    list = list.push(
                        button(
                            row![
                                container(
                                    text(sym.kind)
                                        .size(9.5)
                                        .font(mono_font())
                                        .color(if selected { brand_deep } else { ink3 }),
                                )
                                .padding([1, 5])
                                .style(move |_| flat_surface(p.bg_tint_solid, 4.0.into())),
                                text(sym.name.clone())
                                    .size(12.0)
                                    .font(if selected { semibold_font() } else { mono_font() })
                                    .wrapping(text::Wrapping::None)
                                    .color(if selected { brand_deep } else { ink1 }),
                                space::horizontal(),
                                text(format!("L{}", sym.line))
                                    .size(10.5)
                                    .font(mono_font())
                                    .color(ink3),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(flat_button(
                            if selected { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::Editor(EditorMessage::JumpToLocation {
                            path: active_path.clone(),
                            line: sym.line,
                        })),
                    );
                }
            }
        }
        PaletteMode::GotoLine => {
            total_candidates = 1;
            let max_l = app
                .active_preview_tab()
                .map(|t| t.code.line_count())
                .unwrap_or(1);
            let hint = if stripped.is_empty() {
                format!("输入行号（1..{max_l}）或 行:列 后按 Enter 跳转")
            } else {
                format!("按 Enter 跳转到第 {stripped} 行（共 {max_l} 行）")
            };
            list = list.push(
                container(
                    text(hint)
                        .size(12.0)
                        .shaping(text::Shaping::Advanced)
                        .color(ink2),
                )
                .padding([14, 12]),
            );
        }
        PaletteMode::Files => {
            total_candidates = ed.quick_open_results.len();
            if ed.quick_open_results.is_empty() {
                list = list.push(
                    container(
                        text("未找到匹配的工作区文件")
                            .size(12.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                    )
                    .padding([16, 12]),
                );
            } else {
                for (idx, path) in ed.quick_open_results.iter().enumerate() {
                    let selected = idx == ed.quick_open_selected;
                    let base = workspace_basename(path);
                    let dir = path.rsplit_once('/').map_or("", |(d, _)| d);
                    list = list.push(
                        button(
                            row![
                                material_file_icon(path, 16.0),
                                text(base)
                                    .size(12.0)
                                    .font(if selected { semibold_font() } else { ui_font() })
                                    .wrapping(text::Wrapping::None)
                                    .color(if selected { brand_deep } else { ink1 }),
                                text(dir)
                                    .size(10.5)
                                    .font(mono_font())
                                    .wrapping(text::Wrapping::None)
                                    .color(ink3),
                                space::horizontal(),
                            ]
                            .spacing(7)
                            .align_y(Alignment::Center)
                            .width(Length::Fill),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(flat_button(
                            if selected { p.brand_soft } else { Color::TRANSPARENT },
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::Editor(EditorMessage::QuickOpenConfirm(Some(
                            path.clone(),
                        )))),
                    );
                }
            }
        }
    }

    let placeholder = match mode {
        PaletteMode::Commands => "输入命令名称搜索（> 命令模式）…",
        PaletteMode::Symbols => "输入符号名跳转当前文件大纲（@ 符号模式）…",
        PaletteMode::GotoLine => "输入 行号 或 行号:列号 跳转（: 行号模式）…",
        PaletteMode::Files => "搜索工作区文件（输入 > 切命令、@ 跳符号、: 跳行号）…",
    };

    let card = container(
        column![
            row![
                ui_icon(UiIcon::Search, 14.0, brand_deep),
                text_input(placeholder, &ed.quick_open_query)
                    .size(13.0)
                    .padding([6, 8])
                    .style(borderless_input(p))
                    .on_input(|v| Message::Editor(EditorMessage::QuickOpenQueryChanged(v)))
                    .on_submit(Message::Editor(EditorMessage::QuickOpenConfirm(None))),
                button(ui_icon(UiIcon::Close, 12.5, ink3))
                    .padding(5)
                    .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
                    .on_press(Message::Editor(EditorMessage::CloseQuickOpen)),
            ]
            .spacing(8)
            .align_y(Alignment::Center),
            container(
                paper_scroll(list, p)
                    .width(Length::Fill)
                    .height(Length::Fixed(330.0)),
            )
            .width(Length::Fill),
            row![
                text("Ctrl+P 文件 · > 命令 · @ 符号 · : 行号 · Esc 关闭")
                    .size(10.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                space::horizontal(),
                text(format!("{total_candidates} 项"))
                    .size(10.5)
                    .font(mono_font())
                    .color(ink3),
            ]
            .align_y(Alignment::Center),
        ]
        .spacing(10),
    )
    .padding(14)
    .width(Length::Fixed(580.0))
    .style(move |_| {
        flat_surface(p.bg_paper, 14.0.into())
            .border(Border {
                color: rgba(p.ink_4).scale_alpha(0.28),
                width: 1.0,
                radius: 14.0.into(),
            })
            .shadow(Shadow {
                color: Color::BLACK.scale_alpha(0.20),
                offset: Vector::new(0.0, 14.0),
                blur_radius: 36.0,
            })
    });

    let backdrop = mouse_area(
        container(
            container(card)
                .padding(iced::Padding {
                    top: 56.0,
                    right: 0.0,
                    bottom: 0.0,
                    left: 0.0,
                })
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .height(Length::Fill)
        .style(|_| flat_surface(Color::BLACK.scale_alpha(0.24), 0.0.into())),
    )
    .on_press(Message::Editor(EditorMessage::CloseQuickOpen));

    Some(backdrop.into())
}
