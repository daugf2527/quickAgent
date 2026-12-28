//! Word Studio 5-Tab Modern Ribbon (开始 | 插入 | 页面 | 审阅 | 智能排版), Find Bar, and Status Bar.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, Message, WordBlockKind, WordFontFamilyOption, WordFontSizeOption,
    WordLineSpacingOption, WordMarginPreset, WordMessage, WordPagePreset, WordRibbonTab,
    WordTableBorderStyle, WordViewMode,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};
use rust_docx::ast::{Align, Block};
use rust_docx::ops::PresetStyle;

use super::chip_btn;

/// Subtle segmented capsule group container for related Ribbon controls.
fn pill_group<'a>(content: Element<'a, Message>, p: Palette) -> Element<'a, Message> {
    container(content)
        .padding([2, 3])
        .style(move |_| {
            flat_surface(p.bg_tint_solid, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.16),
                width: 1.0,
                radius: 8.0.into(),
            })
        })
        .into()
}

/// Compact toggle icon/text button inside a segmented Ribbon group.
fn seg_btn<'a>(
    label: impl Into<String>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if active { p.bg_paper } else { Color::TRANSPARENT };
    button(
        text(label.into())
            .size(11.0)
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([3, 7])
    .style(move |_, status| {
        let mut st = flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 6.0.into())(
            &iced::Theme::Light,
            status,
        );
        if active {
            st.border = Border {
                color: rgba(p.brand).scale_alpha(0.35),
                width: 1.0,
                radius: 6.0.into(),
            };
        }
        st
    })
    .on_press(msg)
    .into()
}

pub(super) fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    // Sleek Tab Strip with active bottom accent indicator
    let mut tab_strip = row![].spacing(4).align_y(Alignment::Center).width(Length::Fill);
    for tab in WordRibbonTab::ALL {
        let active = wd.ribbon_tab == tab;
        let badge = if tab == WordRibbonTab::Review {
            let n = wd.pending_ai_revisions.len()
                + wd.document.comments.iter().filter(|c| !c.resolved).count();
            if n > 0 { Some(n) } else { None }
        } else {
            None
        };
        let label = match badge {
            Some(n) => format!("{} ({n})", tab.label()),
            None => tab.label().to_owned(),
        };
        let indicator = container(space().width(Length::Fixed(18.0)).height(Length::Fixed(2.0)))
            .style(move |_| {
                flat_surface(
                    if active { brand } else { Color::TRANSPARENT },
                    999.0.into(),
                )
            });
        tab_strip = tab_strip.push(
            button(
                column![
                    text(label)
                        .size(11.5)
                        .font(if active { semibold_font() } else { ui_font() })
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced)
                        .color(if active { brand_deep } else { ink2 }),
                    indicator,
                ]
                .spacing(3)
                .align_x(Alignment::Center),
            )
            .padding([3, 10])
            .style(flat_button(
                Color::TRANSPARENT,
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::Word(SetRibbonTab(tab))),
        );
    }

    // Secondary tinted outlined AI proofread pill (so Save remains the single solid primary button)
    let ai_proof_btn = button(
        text("✦ AI 校对")
            .size(11.0)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(brand_deep),
    )
    .padding([3, 10])
    .style(move |_, status| {
        let mut st = flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into())(
            &iced::Theme::Light,
            status,
        );
        st.border = Border {
            color: brand.scale_alpha(0.38),
            width: 1.0,
            radius: 999.0.into(),
        };
        st
    })
    .on_press(Message::Word(TriggerAiProofread));

    tab_strip = tab_strip
        .push(space::horizontal())
        .push(pill_group(
            row![
                seg_btn(
                    if wd.show_ruler { "标尺" } else { "标尺" },
                    wd.show_ruler,
                    p,
                    Message::Word(ToggleRuler),
                ),
                seg_btn("¶", wd.show_pilcrow, p, Message::Word(TogglePilcrow)),
            ]
            .spacing(2)
            .into(),
            p,
        ))
        .push(ai_proof_btn);

    let body: Element<'a, Message> = match wd.ribbon_tab {
        WordRibbonTab::Home => view_ribbon_home(app, p),
        WordRibbonTab::Insert => view_ribbon_insert(app, p),
        WordRibbonTab::Page => view_ribbon_page(app, p),
        WordRibbonTab::Review => view_ribbon_review(app, p),
        WordRibbonTab::Smart => view_ribbon_smart(app, p),
    };

    let mut content = column![
        tab_strip,
        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
        body,
    ]
    .spacing(6)
    .width(Length::Fill);

    if let Some(ctx_bar) = view_contextual_table_bar(app, p) {
        content = content
            .push(
                container(space().width(Length::Fill).height(Length::Fixed(1.0)))
                    .style(move |_| flat_surface(rgba(p.brand).scale_alpha(0.22), 0.0.into())),
            )
            .push(ctx_bar);
    }

    container(content)
    .padding([6, 10])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.22),
            width: 1.0,
            radius: 10.0.into(),
        })
    })
    .into()
}

fn sep<'a>(p: Palette) -> Element<'a, Message> {
    container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
        .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.24), 1.0.into()))
        .into()
}

/// Contextual Table Tools strip shown ONLY when a `Block::Table` is selected,
/// keeping the ribbon clean during normal text writing while exposing full WPS-grade
/// table controls (rows/cols, merge/split, vertical align `valign`, keep-together, borders, zebra).
fn view_contextual_table_bar<'a>(
    app: &'a AppRuntime,
    p: Palette,
) -> Option<Element<'a, Message>> {
    use WordMessage::*;
    use rust_docx::ast::VAlign;
    let wd = &app.word_studio;
    let idx = wd.selected_block?;
    let Block::Table {
        rows,
        keep_together,
        ..
    } = wd.document.blocks.get(idx)?
    else {
        return None;
    };
    let cur_valign = wd
        .selected_cell
        .and_then(|(r, c)| rows.get(r).and_then(|row| row.cells.get(c)))
        .map(|cell| cell.valign)
        .unwrap_or(VAlign::Center);
    let cur_border = wd.table_border_style(idx);
    let keep_on = keep_together.unwrap_or(rows.len() <= 14);
    let brand_deep = rgba(p.brand_deep);

    Some(
        container(
            row![
                text("表格工具")
                    .size(11.0)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
                pill_group(
                    row![
                        seg_btn("＋行", false, p, Message::Word(TableAddRow)),
                        seg_btn("−行", false, p, Message::Word(TableRemoveRow)),
                        seg_btn("＋列", false, p, Message::Word(TableAddCol)),
                        seg_btn("−列", false, p, Message::Word(TableRemoveCol)),
                        seg_btn("合并", false, p, Message::Word(TableToggleMergeRight)),
                        seg_btn("拆格", false, p, Message::Word(TableSplitCell)),
                    ]
                    .spacing(1)
                    .into(),
                    p,
                ),
                pill_group(
                    row![
                        seg_btn("顶对齐", cur_valign == VAlign::Top, p, Message::Word(TableSetCellValign(VAlign::Top))),
                        seg_btn("垂直居中", cur_valign == VAlign::Center, p, Message::Word(TableSetCellValign(VAlign::Center))),
                        seg_btn("底对齐", cur_valign == VAlign::Bottom, p, Message::Word(TableSetCellValign(VAlign::Bottom))),
                    ]
                    .spacing(1)
                    .into(),
                    p,
                ),
                pill_group(
                    row![
                        seg_btn("全边框", cur_border == WordTableBorderStyle::FullGrid, p, Message::Word(SetTableBorderStyle(WordTableBorderStyle::FullGrid))),
                        seg_btn("三线表", cur_border == WordTableBorderStyle::ThreeLine, p, Message::Word(SetTableBorderStyle(WordTableBorderStyle::ThreeLine))),
                        seg_btn("无边框", cur_border == WordTableBorderStyle::Borderless, p, Message::Word(SetTableBorderStyle(WordTableBorderStyle::Borderless))),
                        seg_btn("斑马纹", false, p, Message::Word(TableApplyZebra)),
                    ]
                    .spacing(1)
                    .into(),
                    p,
                ),
                chip_btn(
                    if keep_on { "✓ 防跨页" } else { "允许跨页" },
                    keep_on,
                    p,
                    Message::Word(TableToggleKeepTogether),
                ),
                button(
                    text("删除表格")
                        .size(10.5)
                        .font(semibold_font())
                        .shaping(text::Shaping::Advanced)
                        .color(rgba(p.coral)),
                )
                .padding([3, 8])
                .style(flat_button(p.coral_soft, p.bg_tint_hover, rgba(p.coral), 6.0.into()))
                .on_press(Message::Word(DeleteTable)),
            ]
            .spacing(6)
            .align_y(Alignment::Center)
            .width(Length::Fill)
            .wrap(),
        )
        .padding([4, 8])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.brand_soft, 7.0.into()))
        .into(),
    )
}

fn view_ribbon_home<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let sel_block = wd.selected_block.and_then(|i| wd.document.blocks.get(i));
    let block_style = wd.selected_block_style();
    let is_quote = matches!(sel_block, Some(Block::Paragraph { .. }))
        && block_style.border_left.is_some();
    let is_para = matches!(sel_block, Some(Block::Paragraph { .. })) && !is_quote;
    let is_h1 = matches!(sel_block, Some(Block::Heading { level: 1, .. }));
    let is_h2 = matches!(sel_block, Some(Block::Heading { level: 2, .. }));
    let is_h3 = matches!(sel_block, Some(Block::Heading { level: 3, .. }));
    let is_h4 = matches!(sel_block, Some(Block::Heading { level: 4, .. }));
    let is_ul = matches!(sel_block, Some(Block::ListItem { ordered: false, .. }));
    let is_ol = matches!(sel_block, Some(Block::ListItem { ordered: true, .. }));

    let run = wd.selected_primary_run();
    let is_bold = run.and_then(|r| r.bold).unwrap_or(false);
    let is_italic = run.and_then(|r| r.italic).unwrap_or(false);
    let is_under = run.and_then(|r| r.underline).unwrap_or(false);
    let is_strike = run.and_then(|r| r.strike).unwrap_or(false);
    let is_sup = run.and_then(|r| r.vert_align.as_deref()) == Some("superscript");
    let is_sub = run.and_then(|r| r.vert_align.as_deref()) == Some("subscript");
    let cur_pt = run.and_then(|r| r.font_size_pt).unwrap_or(11.0);
    let cur_size_opt = WordFontSizeOption::nearest(cur_pt);
    let cur_family_opt = WordFontFamilyOption::from_ooxml(run.and_then(|r| r.font_family.as_deref()));
    let cur_align = wd.selected_align();
    let cur_spacing_opt = WordLineSpacingOption::nearest(block_style.line_spacing);
    let has_first_indent = block_style.first_line_indent_chars.unwrap_or(0.0) > 0.0;
    let has_shading = block_style.shading.is_some();
    let has_box = block_style.border_box.is_some();
    let painter_on = wd.format_painter.is_some();

    let color_swatch = |hex: Option<&'static str>, swatch_color: Color, is_hl: bool| {
        let active = if is_hl {
            run.and_then(|r| r.highlight.as_deref()) == hex
        } else {
            run.and_then(|r| r.color.as_deref()) == hex
        };
        let msg = if is_hl {
            Message::Word(SetHighlight(hex.map(str::to_owned)))
        } else {
            Message::Word(SetTextColor(hex.map(str::to_owned)))
        };
        let radius = if is_hl { 3.5 } else { 999.0 };
        button(
            container(space().width(Length::Fixed(11.0)).height(Length::Fixed(11.0)))
                .style(move |_| {
                    flat_surface(swatch_color, radius.into()).border(Border {
                        color: if active {
                            rgba(p.brand)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.40)
                        },
                        width: if active { 2.0 } else { 1.0 },
                        radius: radius.into(),
                    })
                }),
        )
        .padding(2)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            radius.into(),
        ))
        .on_press(msg)
    };

    // WYSIWYG Style Gallery Card inside a subtle framed group
    let style_card = |title: &'static str, preview_size: f32, bold_preview: bool, accent_bar: bool, active: bool, kind: WordBlockKind| {
        let mut inner = row![].spacing(4).align_y(Alignment::Center);
        if accent_bar {
            inner = inner.push(
                container(space().width(Length::Fixed(2.5)).height(Length::Fixed(12.0)))
                    .style(move |_| flat_surface(rgba(p.brand), 2.0.into())),
            );
        }
        inner = inner.push(
            text(title)
                .size(preview_size)
                .font(if bold_preview { bold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink1 }),
        );
        button(inner)
            .padding([3, 7])
            .style(move |_, status| {
                let mut st = flat_button(
                    if active { p.bg_paper } else { Color::TRANSPARENT },
                    p.bg_tint_hover,
                    ink1,
                    6.0.into(),
                )(&iced::Theme::Light, status);
                if active {
                    st.border = Border {
                        color: rgba(p.brand).scale_alpha(0.45),
                        width: 1.0,
                        radius: 6.0.into(),
                    };
                }
                st
            })
            .on_press(Message::Word(ConvertBlock(kind)))
    };

    let history_grp = pill_group(
        row![
            button(
                text("撤销")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if wd.undo_stack.is_empty() { ink3 } else { ink2 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe((!wd.undo_stack.is_empty()).then_some(Message::Word(Undo))),
            button(
                text("重做")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if wd.redo_stack.is_empty() { ink3 } else { ink2 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe((!wd.redo_stack.is_empty()).then_some(Message::Word(Redo))),
            seg_btn(
                if painter_on { "格式刷 ●" } else { "格式刷" },
                painter_on,
                p,
                Message::Word(ToggleFormatPainter),
            ),
            seg_btn("清除", false, p, Message::Word(ClearFormatting)),
        ]
        .spacing(1)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    let format_grp = pill_group(
        row![
            seg_btn("A+", false, p, Message::Word(StepFontSize(1))),
            seg_btn("A-", false, p, Message::Word(StepFontSize(-1))),
            seg_btn("B", is_bold, p, Message::Word(ToggleBold)),
            seg_btn("I", is_italic, p, Message::Word(ToggleItalic)),
            seg_btn("U", is_under, p, Message::Word(ToggleUnderline)),
            seg_btn("S", is_strike, p, Message::Word(ToggleStrike)),
            seg_btn("x²", is_sup, p, Message::Word(ToggleSuperscript)),
            seg_btn("x₂", is_sub, p, Message::Word(ToggleSubscript)),
        ]
        .spacing(1)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    let style_gallery = pill_group(
        row![
            style_card("正文", 10.5, false, false, is_para, WordBlockKind::Paragraph),
            style_card("H1", 12.0, true, false, is_h1, WordBlockKind::Heading1),
            style_card("H2", 11.5, true, false, is_h2, WordBlockKind::Heading2),
            style_card("H3", 11.0, true, false, is_h3, WordBlockKind::Heading3),
            style_card("H4", 10.5, true, false, is_h4, WordBlockKind::Heading4),
            style_card("引用", 10.5, false, true, is_quote, WordBlockKind::Quote),
        ]
        .spacing(2)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    // Row 1: History + Font Pickers + Text Style Group + Style Gallery
    let row1 = row![
        history_grp,
        paper_pick_list(
            &WordFontFamilyOption::ALL[..],
            Some(cur_family_opt),
            |opt| Message::Word(SetFontFamily(opt)),
            p,
        )
        .width(Length::Fixed(86.0)),
        paper_pick_list(
            &WordFontSizeOption::ALL[..],
            Some(cur_size_opt),
            |opt| Message::Word(SetFontSize(opt)),
            p,
        )
        .width(Length::Fixed(84.0)),
        format_grp,
        style_gallery,
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let align_grp = pill_group(
        row![
            seg_btn("左", cur_align == Align::Left, p, Message::Word(SetAlign(Align::Left))),
            seg_btn("中", cur_align == Align::Center, p, Message::Word(SetAlign(Align::Center))),
            seg_btn("右", cur_align == Align::Right, p, Message::Word(SetAlign(Align::Right))),
            seg_btn("两端", cur_align == Align::Justify, p, Message::Word(SetAlign(Align::Justify))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let list_grp = pill_group(
        row![
            seg_btn("• 列表", is_ul, p, Message::Word(ConvertBlock(WordBlockKind::BulletList))),
            seg_btn("1. 编号", is_ol, p, Message::Word(ConvertBlock(WordBlockKind::OrderedList))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let para_grp = pill_group(
        row![
            seg_btn(
                "段距",
                block_style.space_after_pt.unwrap_or(0.0) >= 8.0,
                p,
                Message::Word(if block_style.space_after_pt.unwrap_or(0.0) >= 8.0 {
                    SetSpaceBeforeAfter(None, None)
                } else {
                    SetSpaceBeforeAfter(Some(6.0), Some(10.0))
                }),
            ),
            seg_btn("首行", has_first_indent, p, Message::Word(ToggleFirstLineIndent)),
            seg_btn("⇤", false, p, Message::Word(AdjustIndent(-1))),
            seg_btn("⇥", false, p, Message::Word(AdjustIndent(1))),
            seg_btn(
                "底纹",
                has_shading,
                p,
                Message::Word(SetParagraphShading(if has_shading {
                    None
                } else {
                    Some("#F1F5F9".into())
                })),
            ),
            seg_btn("边框", has_box, p, Message::Word(ToggleBoxBorder)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    // Row 2: Color Swatches + Align + List + Line Spacing + Paragraph Group
    let row2 = row![
        text("字色").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        color_swatch(None, ink1, false),
        color_swatch(Some("#0F766E"), Color::from_rgb8(15, 118, 110), false),
        color_swatch(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216), false),
        color_swatch(Some("#DC2626"), Color::from_rgb8(220, 38, 38), false),
        color_swatch(Some("#B45309"), Color::from_rgb8(180, 83, 9), false),
        sep(p),
        text("高亮").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        color_swatch(None, p.bg_paper, true),
        color_swatch(Some("#FEF08A"), Color::from_rgb8(254, 240, 138), true),
        color_swatch(Some("#BBF7D0"), Color::from_rgb8(187, 247, 208), true),
        color_swatch(Some("#BAE6FD"), Color::from_rgb8(186, 230, 253), true),
        sep(p),
        align_grp,
        list_grp,
        paper_pick_list(
            &WordLineSpacingOption::ALL[..],
            Some(cur_spacing_opt),
            |opt| Message::Word(SetLineSpacing(opt)),
            p,
        )
        .width(Length::Fixed(86.0)),
        para_grp,
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    column![row1.wrap(), row2.wrap()]
        .spacing(6)
        .width(Length::Fill)
        .into()
}

fn view_ribbon_insert<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink3 = rgba(p.ink_3);
    let sel_block = wd.selected_block.and_then(|i| wd.document.blocks.get(i));

    let row1 = row![
        pill_group(
            row![
                seg_btn("+ 表格", false, p, Message::Word(InsertBlock(WordBlockKind::Table))),
                seg_btn("+ 图片", false, p, Message::Word(PickInsertImage)),
                seg_btn("+ 分页符", false, p, Message::Word(InsertBlock(WordBlockKind::PageBreak))),
                seg_btn("+ 分割线", false, p, Message::Word(InsertDivider)),
                seg_btn("+ 引用块", false, p, Message::Word(InsertQuoteBlock)),
                seg_btn("+ 代码块", false, p, Message::Word(InsertCodeBlock)),
                seg_btn("+ 日期", false, p, Message::Word(InsertCurrentDate)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        chip_btn("一键生成目录", false, p, Message::Word(InsertToc)),
        chip_btn("+ 动态目录块", false, p, Message::Word(InsertTocBlock)),
        sep(p),
        text("超链接").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        text_input("https://example.com", &wd.link_url_draft)
            .size(11.5)
            .padding([4, 8])
            .width(Length::Fixed(164.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Word(LinkUrlDraftChanged(s)))
            .on_submit(Message::Word(ApplyHyperlink)),
        chip_btn("设为链接", false, p, Message::Word(ApplyHyperlink)),
        chip_btn("清除", false, p, Message::Word(ClearHyperlink)),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let cur_tbl_border = wd
        .selected_block
        .map(|i| wd.table_border_style(i))
        .unwrap_or_default();

    let mut row2 = row![
        text("表格").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("＋行", false, p, Message::Word(TableAddRow)),
                seg_btn("−行", false, p, Message::Word(TableRemoveRow)),
                seg_btn("＋列", false, p, Message::Word(TableAddCol)),
                seg_btn("−列", false, p, Message::Word(TableRemoveCol)),
                seg_btn("合并右格", false, p, Message::Word(TableToggleMergeRight)),
                seg_btn("拆格", false, p, Message::Word(TableSplitCell)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        pill_group(
            row![
                seg_btn(
                    "全边框",
                    cur_tbl_border == WordTableBorderStyle::FullGrid,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::FullGrid)),
                ),
                seg_btn(
                    "三线表",
                    cur_tbl_border == WordTableBorderStyle::ThreeLine,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::ThreeLine)),
                ),
                seg_btn(
                    "无边框",
                    cur_tbl_border == WordTableBorderStyle::Borderless,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::Borderless)),
                ),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        pill_group(
            row![
                seg_btn("浅灰底纹", false, p, Message::Word(TableSetCellShading(Some("#F1F5F9".into())))),
                seg_btn("浅蓝底纹", false, p, Message::Word(TableSetCellShading(Some("#DBEAFE".into())))),
                seg_btn("清底纹", false, p, Message::Word(TableSetCellShading(None))),
            ]
            .spacing(2)
            .into(),
            p,
        ),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if matches!(sel_block, Some(Block::Table { .. })) {
        row2 = row2.push(chip_btn("删除表格", false, p, Message::Word(DeleteTable)));
    }

    column![row1.wrap(), row2.wrap()]
        .spacing(6)
        .width(Length::Fill)
        .into()
}

fn view_ribbon_page<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink3 = rgba(p.ink_3);
    let page = &wd.document.page;
    let page_preset = WordPagePreset::from_page(page);
    let margin_preset = WordMarginPreset::from_margins(&page.margins_mm);
    let is_landscape = page.width_mm > page.height_mm;

    let bg_chip = |label: &'static str, hex: Option<&'static str>| {
        let active = page.background_color.as_deref() == hex;
        seg_btn(label, active, p, Message::Word(SetPageBackground(hex.map(str::to_owned))))
    };

    let row1 = row![
        text("纸张").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        paper_pick_list(
            &WordPagePreset::ALL[..],
            Some(page_preset),
            |preset| Message::Word(SetPagePreset(preset)),
            p,
        )
        .width(Length::Fixed(164.0)),
        chip_btn(
            if is_landscape { "横向 ↔" } else { "纵向 ↕" },
            is_landscape,
            p,
            Message::Word(ToggleOrientation),
        ),
        sep(p),
        text("边距").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        paper_pick_list(
            &WordMarginPreset::ALL[..],
            Some(margin_preset),
            |preset| Message::Word(SetMarginPreset(preset)),
            p,
        )
        .width(Length::Fixed(140.0)),
        sep(p),
        text("底色").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                bg_chip("纯白", None),
                bg_chip("护眼绿", Some("#F0FDF4")),
                bg_chip("羊皮纸", Some("#FEFCE8")),
                bg_chip("淡蓝", Some("#EFF6FF")),
            ]
            .spacing(2)
            .into(),
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let row2 = row![
        text("水印").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        text_input("输入水印文字…", &wd.watermark_draft)
            .size(11.5)
            .padding([4, 8])
            .width(Length::Fixed(138.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Word(WatermarkDraftChanged(s)))
            .on_submit(Message::Word(ApplyWatermark(
                (!wd.watermark_draft.trim().is_empty()).then(|| wd.watermark_draft.clone()),
            ))),
        pill_group(
            row![
                seg_btn(
                    "应用",
                    page.watermark_text.is_some(),
                    p,
                    Message::Word(ApplyWatermark(
                        (!wd.watermark_draft.trim().is_empty()).then(|| wd.watermark_draft.clone()),
                    )),
                ),
                seg_btn("内部机密", page.watermark_text.as_deref() == Some("内部机密"), p, Message::Word(ApplyWatermark(Some("内部机密".into())))),
                seg_btn("草稿", page.watermark_text.as_deref() == Some("草稿"), p, Message::Word(ApplyWatermark(Some("草稿".into())))),
                seg_btn("清除", false, p, Message::Word(ApplyWatermark(None))),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        chip_btn(
            if page.show_page_numbers { "✓ 页码" } else { "页码" },
            page.show_page_numbers,
            p,
            Message::Word(TogglePageNumbers),
        ),
        chip_btn("页眉/页脚", wd.inspector_open, p, Message::Word(ToggleInspector)),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    column![row1.wrap(), row2.wrap()]
        .spacing(6)
        .width(Length::Fill)
        .into()
}

fn view_ribbon_review<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink3 = rgba(p.ink_3);
    let rev_n = wd.pending_ai_revisions.len();
    let cmt_n = wd.document.comments.len();

    row![
        chip_btn(
            format!("审阅面板 ({rev_n} 修订 / {cmt_n} 批注)"),
            wd.review_panel_open,
            p,
            Message::Word(ToggleReviewPanel),
        ),
        sep(p),
        text_input("给当前段落写批注…", &wd.comment_draft)
            .size(11.5)
            .padding([4, 8])
            .width(Length::Fixed(210.0))
            .style(paper_input_style(p))
            .on_input(|s| Message::Word(CommentDraftChanged(s)))
            .on_submit(Message::Word(AddComment)),
        chip_btn("+ 添加批注", false, p, Message::Word(AddComment)),
        sep(p),
        pill_group(
            row![
                seg_btn("接受全部 AI 修订", false, p, Message::Word(AcceptAllAiRevisions)),
                seg_btn("拒绝全部 AI 修订", false, p, Message::Word(RejectAllAiRevisions)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        text(format!("{} 词 · {} 字符 · {} 段", wd.word_count(), wd.char_count(), wd.document.blocks.len()))
            .size(10.5)
            .color(ink3)
            .shaping(text::Shaping::Advanced),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_smart<'a>(_app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);

    let preset_card = |title: &'static str, desc: &'static str, style: PresetStyle| {
        button(
            column![
                text(title)
                    .size(11.5)
                    .font(semibold_font())
                    .color(ink1)
                    .shaping(text::Shaping::Advanced),
                text(desc)
                    .size(10.0)
                    .color(ink3)
                    .shaping(text::Shaping::Advanced),
            ]
            .spacing(2),
        )
        .padding([5, 11])
        .style(move |_, status| {
            let mut st = flat_button(p.bg_tint_solid, p.brand_soft, ink1, 8.0.into())(
                &iced::Theme::Light,
                status,
            );
            st.border = Border {
                color: rgba(p.ink_4).scale_alpha(0.20),
                width: 1.0,
                radius: 8.0.into(),
            };
            st
        })
        .on_press(Message::Word(ApplyPresetStyle(style)))
    };

    row![
        preset_card("国标公文体", "二号宋体居中 · 三号黑体 · 仿宋首行缩进2字符", PresetStyle::OfficialDoc),
        preset_card("学术论文体", "小二黑体 · 四号标题 · 小四宋体 1.5 倍行距", PresetStyle::AcademicPaper),
        preset_card("现代技术文档", "微软雅黑 · 清晰层级间距 · 研发方案规范", PresetStyle::ModernTech),
        sep(p),
        pill_group(
            row![
                seg_btn("一键生成目录", false, p, Message::Word(InsertToc)),
                seg_btn("动态目录块", false, p, Message::Word(InsertTocBlock)),
                seg_btn("导出 PDF (Typst)", false, p, Message::Word(ExportTypesetPdf)),
                seg_btn("导出 MD", false, p, Message::Word(ExportMarkdown)),
                seg_btn("导出 HTML", false, p, Message::Word(ExportHtml)),
                seg_btn("定位文件", false, p, Message::Word(RevealFile)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

pub(super) fn view_find_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let matches = wd.find_matches();
    let total = matches.len();
    let ink2 = rgba(p.ink_2);
    let brand_deep = rgba(p.brand_deep);

    let badge_text = if wd.find_query.is_empty() {
        "0 处".to_owned()
    } else if total == 0 {
        "0 / 0".to_owned()
    } else {
        format!("{} / {}", wd.find_active_index.min(total - 1) + 1, total)
    };

    container(
        row![
            text("查找")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("输入查找词…", &wd.find_query)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(164.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(FindQueryChanged(s)))
                .on_submit(Message::Word(FindStep(1))),
            container(
                text(badge_text)
                    .size(10.5)
                    .font(mono_font())
                    .color(if total > 0 { brand_deep } else { rgba(p.ink_3) }),
            )
            .padding([3, 8])
            .style(move |_| {
                flat_surface(
                    if total > 0 { p.brand_soft } else { p.bg_paper },
                    999.0.into(),
                )
            }),
            chip_btn("上一个", false, p, Message::Word(FindStep(-1))),
            chip_btn("下一个", false, p, Message::Word(FindStep(1))),
            text("替换为")
                .size(11.5)
                .font(semibold_font())
                .color(ink2)
                .shaping(text::Shaping::Advanced),
            text_input("替换内容…", &wd.replace_text)
                .size(12.0)
                .padding([5, 9])
                .width(Length::Fixed(154.0))
                .style(paper_input_style(p))
                .on_input(|s| Message::Word(ReplaceTextChanged(s)))
                .on_submit(Message::Word(ReplaceCurrent)),
            chip_btn("区分大小写", wd.find_case_sensitive, p, Message::Word(ToggleCaseSensitive)),
            button(
                text("替换当前")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(ink2),
            )
            .padding([5, 9])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
            .on_press_maybe((total > 0).then_some(Message::Word(ReplaceCurrent))),
            button(
                text("全部替换")
                    .size(11.0)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(p.brand_ink),
            )
            .padding([5, 10])
            .style(flat_button(rgba(p.brand), brand_deep, p.brand_ink, 7.0.into()))
            .on_press_maybe((!wd.find_query.is_empty()).then_some(Message::Word(RunReplaceAll))),
            space::horizontal(),
            button(ui_icon(UiIcon::Close, 13.0, rgba(p.ink_3)))
                .padding(5)
                .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, rgba(p.ink_1), 6.0.into()))
                .on_press(Message::Word(ToggleFindBar)),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([7, 12])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.bg_paper, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 10.0.into(),
        })
    })
    .into()
}

pub(super) fn view_status_bar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let page_now = wd.current_page_index();
    let page_total = wd.estimated_page_count();
    let words = wd.word_count();
    let chars = wd.char_count();
    let sel_chars = wd.selected_char_count();
    let page_preset = WordPagePreset::from_page(&wd.document.page);
    let rev_n = wd.pending_ai_revisions.len();
    let cmt_n = wd.document.comments.iter().filter(|c| !c.resolved).count();

    let count_label = if sel_chars > 0 {
        format!("已选 {sel_chars} / {chars} 字符")
    } else {
        format!("{words} 词 / {chars} 字符")
    };

    let mode_chip = |mode: WordViewMode| {
        let active = wd.view_mode == mode;
        button(
            text(mode.label())
                .size(10.5)
                .font(if active { semibold_font() } else { ui_font() })
                .shaping(text::Shaping::Advanced)
                .color(if active { brand_deep } else { ink3 }),
        )
        .padding([2, 6])
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            5.0.into(),
        ))
        .on_press(Message::Word(SetViewMode(mode)))
    };

    let zoom_chip = |pct: u16| {
        let active = wd.zoom_pct == pct;
        button(
            text(format!("{pct}%"))
                .size(10.5)
                .font(if active { semibold_font() } else { ui_font() })
                .color(if active { brand_deep } else { ink3 }),
        )
        .padding([2, 6])
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            5.0.into(),
        ))
        .on_press(Message::Word(SetZoom(pct)))
    };

    let mut bar = row![
        text(format!("第 {page_now} / {page_total} 页"))
            .size(11.0)
            .font(mono_font())
            .color(ink2),
        text("·").size(11.0).color(ink3),
        text(count_label)
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(if sel_chars > 0 { brand_deep } else { ink3 }),
        text("·").size(11.0).color(ink3),
        text(format!("{page_preset}"))
            .size(10.5)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if rev_n > 0 || cmt_n > 0 {
        bar = bar.push(
            button(
                text(format!("审阅: {rev_n} 修订 / {cmt_n} 批注"))
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([2, 8])
            .style(flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 999.0.into()))
            .on_press(Message::Word(ToggleReviewPanel)),
        );
    }

    if wd.format_painter.is_some() {
        bar = bar.push(
            container(
                text("格式刷已就绪：点击或拖选目标文本即可应用")
                    .size(10.5)
                    .font(semibold_font())
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([2, 8])
            .style(move |_| flat_surface(p.brand_soft, 999.0.into())),
        );
    }

    bar = bar
        .push(space::horizontal())
        .push(mode_chip(WordViewMode::Page))
        .push(mode_chip(WordViewMode::Continuous))
        .push(mode_chip(WordViewMode::Reading))
        .push(sep(p))
        .push(seg_btn("−", false, p, Message::Word(AdjustZoomDelta(-10))))
        .push(zoom_chip(75))
        .push(zoom_chip(85))
        .push(zoom_chip(100))
        .push(zoom_chip(115))
        .push(zoom_chip(130))
        .push(seg_btn("+", false, p, Message::Word(AdjustZoomDelta(10))));

    container(bar)
        .padding(iced::Padding {
            top: 4.0,
            right: 58.0,
            bottom: 4.0,
            left: 12.0,
        })
        .width(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_paper, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.20),
                width: 1.0,
                radius: 8.0.into(),
            })
        })
        .into()
}
