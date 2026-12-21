//! Design Studio Source Inspector backed directly by QuickAgent's shared native code editor core
//! (`qa_iced_ui::numbered_editor::NumberedEditor` + `iced::widget::text_editor` + `iced_highlighter`).
//! Zero custom syntax rendering, zero per-frame reparsing, viewport-virtualized 60fps scrolling.

use crate::numbered_editor::{self, INSET, LINE_HEIGHT, NumberedEditor, code_editor_style};
use crate::preview_syntax;
use crate::state::{DesignMessage, DesignStudioState, Message};
use crate::theme::{Palette, flat_button, flat_surface, paper_scrollbar_style, rgba};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, scrollable, space, text, text_editor};
use iced::{Alignment, Element, Length, Padding};
use iced_highlighter::Highlighter;

/// Pretty-formats compact SVG markup for clipboard copy & file export.
pub fn format_pretty_svg(raw: &str) -> String {
    crate::state::pretty_indent_svg_fast(raw)
}

fn sub_segment<'a>(
    label: &'a str,
    active: bool,
    p: Palette,
    target: bool,
) -> Element<'a, Message> {
    let bg = if active { p.bg_paper } else { iced::Color::TRANSPARENT };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        container(
            text(label)
                .size(10.8)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(fg),
        )
        .width(Length::Fill)
        .align_x(Alignment::Center),
    )
    .width(Length::FillPortion(1))
    .padding([5, 6])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(Message::Design(DesignMessage::SetCodeSubTab(target)))
    .into()
}

fn action_pill<'a>(
    label: &'a str,
    accent: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let bg = if accent { p.brand_soft } else { p.bg_paper };
    let fg = if accent { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label)
            .size(10.2)
            .font(if accent { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([3, 7])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
    .on_press(msg)
    .into()
}

pub(super) fn view_svg_source_panel<'a>(
    st: &'a DesignStudioState,
    p: Palette,
) -> Element<'a, Message> {
    let dark = p.bg_paper.r < 0.5;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let script_label = if st.doc.source_script.is_some() {
        "过程脚本 ●"
    } else {
        "过程脚本"
    };
    let sub_switcher = container(
        row![
            sub_segment(script_label, st.show_source_script_tab, p, true),
            sub_segment("SVG 源码", !st.show_source_script_tab, p, false),
        ]
        .spacing(2)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding(3)
    .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into()));

    // Empty state when user opens `过程脚本` before any procedural script is bound.
    if st.show_source_script_tab && st.doc.source_script.is_none() {
        let empty = container(
            column![
                text("画作即代码（Design-as-Code）")
                    .size(12.0)
                    .font(bold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink1),
                text("将生成当前画作的过程脚本（如 gen_ops.mjs / scene.py）内嵌绑定进 .qdesign 后，未来在任意会话打开此文件，AI 都能直接读源码精准局部修改。")
                    .size(10.8)
                    .line_height(1.5)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
                button(
                    container(
                        text("绑定本地脚本 (.js / .py / .ts)")
                            .size(11.0)
                            .font(semibold_font())
                            .shaping(text::Shaping::Advanced)
                            .color(brand_deep),
                    )
                    .width(Length::Fill)
                    .align_x(Alignment::Center),
                )
                .width(Length::Fill)
                .padding([7, 10])
                .style(flat_button(p.brand_soft, p.bg_tint_hover, ink1, 8.0.into()))
                .on_press(Message::Design(DesignMessage::PickSourceScriptFile)),
            ]
            .spacing(10)
            .width(Length::Fill),
        )
        .width(Length::Fill)
        .padding([14, 12])
        .style(move |_| flat_surface(p.bg_tint_panel, 10.0.into()));

        return column![sub_switcher, empty]
            .spacing(8)
            .width(Length::Fill)
            .height(Length::Fill)
            .into();
    }

    let count = st.source_editor.line_count().max(1);
    let badge_text: String = if st.show_source_script_tab {
        st.doc
            .source_script
            .as_ref()
            .map(|s| s.language.to_ascii_uppercase())
            .unwrap_or_else(|| "CODE".into())
    } else {
        "SVG".into()
    };

    // Compact editor header reusing QuickAgent's native code editor actions.
    let mut actions = row![
        container(
            text(badge_text)
                .size(9.5)
                .font(bold_font())
                .wrapping(text::Wrapping::None)
                .color(brand_deep),
        )
        .padding([2, 6])
        .style(move |_| flat_surface(p.brand_soft, 5.0.into())),
        text(format!("{count} 行"))
            .size(10.0)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .color(ink3),
        space::horizontal(),
        action_pill(
            "主编辑器",
            true,
            p,
            Message::Design(DesignMessage::OpenSourceInMainEditor),
        ),
    ]
    .spacing(4)
    .align_y(Alignment::Center);

    if st.show_source_script_tab {
        actions = actions
            .push(action_pill(
                "复制",
                false,
                p,
                Message::Design(DesignMessage::CopySourceScript),
            ))
            .push(action_pill(
                "导出",
                false,
                p,
                Message::Design(DesignMessage::ExportSourceScript),
            ))
            .push(action_pill(
                "换绑",
                false,
                p,
                Message::Design(DesignMessage::PickSourceScriptFile),
            ));
    } else {
        actions = actions
            .push(action_pill(
                "复制",
                false,
                p,
                Message::Design(DesignMessage::CopySvgSource),
            ))
            .push(action_pill(
                "下载",
                false,
                p,
                Message::Design(DesignMessage::ExportSvgDownload),
            ));
    }

    let header = container(actions)
        .padding([7, 8])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_panel, 0.0.into()));

    // Optional metadata strip (script path or folded raster notice)
    let meta_note: Option<String> = if st.show_source_script_tab {
        st.doc
            .source_script
            .as_ref()
            .and_then(|s| s.path.as_ref().map(|path| format!("来源：{path}")))
    } else if st.source_editor_folded_rasters > 0 {
        Some(format!(
            "已自动折叠 {} 个位图 Base64 数据块以保持流畅（复制/下载仍保留完整内容）",
            st.source_editor_folded_rasters
        ))
    } else {
        None
    };

    // Mount QuickAgent's shared native `NumberedEditor` + `text_editor` + `iced_highlighter` core.
    let gutter = numbered_editor::gutter_width(count);
    let font_sz = 11.0f32;
    let char_w = font_sz * 0.64;
    let editor_w = (st.source_editor_columns as f32 * char_w + gutter + 2.0 * INSET).max(264.0);
    let editor_h = count as f32 * LINE_HEIGHT + 2.0 * INSET;

    let native_editor = text_editor(&st.source_editor)
        .font(mono_font())
        .size(font_sz)
        .line_height(text::LineHeight::Absolute(iced::Pixels(LINE_HEIGHT)))
        .wrapping(text::Wrapping::None)
        .width(editor_w)
        .height(Length::Fixed(editor_h))
        .padding(Padding {
            left: gutter + INSET,
            ..Padding::new(INSET)
        })
        .style(code_editor_style(p))
        .highlight_with::<Highlighter>(
            preview_syntax::settings(&st.source_editor_lang, dark),
            preview_syntax::editor_format,
        )
        .on_action(|a| Message::Design(DesignMessage::SourceEditorAction(a)));

    let numbered = NumberedEditor {
        editor: native_editor.into(),
        count,
        marked: None,
        active_line: None,
        diagnostics: Vec::new(),
        viewport: &st.source_editor_viewport,
        palette: p,
    };

    let scroller = scrollable(numbered.into_element())
        .direction(scrollable::Direction::Both {
            vertical: scrollable::Scrollbar::new().width(6).scroller_width(5),
            horizontal: scrollable::Scrollbar::new().width(6).scroller_width(5),
        })
        .style(paper_scrollbar_style(p))
        .width(Length::Fill)
        .height(Length::Fill);

    let mut card_col = column![header].spacing(0).height(Length::Fill);
    if let Some(note) = meta_note {
        card_col = card_col.push(
            container(
                text(note)
                    .size(9.8)
                    .font(mono_font())
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into())),
        );
    }
    card_col = card_col.push(scroller);

    let editor_card = container(card_col)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_code, 10.0.into()))
        .clip(true);

    column![sub_switcher, editor_card]
        .spacing(8)
        .width(Length::Fill)
        .height(Length::Fill)
        .into()
}
