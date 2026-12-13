//! Word Studio Ribbon toolbar, Find & Replace bar, and Bottom Status Bar.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, Message, WordBlockKind, WordFontFamilyOption, WordFontSizeOption,
    WordLineSpacingOption, WordMessage, WordPagePreset,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list};
use crate::views::{mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length};
use rust_docx::ast::{Align, Block};

use super::chip_btn;

pub(super) fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let sel_block = wd.selected_block.and_then(|i| wd.document.blocks.get(i));
    let is_para = matches!(sel_block, Some(Block::Paragraph { .. }));
    let is_h1 = matches!(sel_block, Some(Block::Heading { level: 1, .. }));
    let is_h2 = matches!(sel_block, Some(Block::Heading { level: 2, .. }));
    let is_h3 = matches!(sel_block, Some(Block::Heading { level: 3, .. }));
    let is_ul = matches!(sel_block, Some(Block::ListItem { ordered: false, .. }));
    let is_ol = matches!(sel_block, Some(Block::ListItem { ordered: true, .. }));

    let run = wd.selected_primary_run();
    let is_bold = run.and_then(|r| r.bold).unwrap_or(false);
    let is_italic = run.and_then(|r| r.italic).unwrap_or(false);
    let is_under = run.and_then(|r| r.underline).unwrap_or(false);
    let is_strike = run.and_then(|r| r.strike).unwrap_or(false);
    let cur_pt = run.and_then(|r| r.font_size_pt).unwrap_or(11.0);
    let cur_size_opt = WordFontSizeOption::nearest(cur_pt);
    let cur_family_opt = WordFontFamilyOption::from_ooxml(run.and_then(|r| r.font_family.as_deref()));
    let cur_align = wd.selected_align();
    let block_style = wd.selected_block_style();
    let cur_spacing_opt = WordLineSpacingOption::nearest(block_style.line_spacing);
    let has_first_indent = block_style.first_line_indent_chars.unwrap_or(0.0) > 0.0;
    let painter_on = wd.format_painter.is_some();

    let sep = || {
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.32), 1.0.into()))
    };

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
        let radius = if is_hl { 3.0 } else { 999.0 };
        button(
            container(space().width(Length::Fixed(12.0)).height(Length::Fixed(12.0)))
                .style(move |_| {
                    flat_surface(swatch_color, radius.into()).border(Border {
                        color: if active {
                            rgba(p.brand)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.45)
                        },
                        width: if active { 2.0 } else { 1.0 },
                        radius: radius.into(),
                    })
                }),
        )
        .padding(3)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink2,
            radius.into(),
        ))
        .on_press(msg)
    };

    // Row 1: History, Style Tools (Format Painter / Clear), Block Kinds, Font Family & Size, Text Formatting
    let row1 = row![
        button(
            text("撤销")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if wd.undo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!wd.undo_stack.is_empty()).then_some(Message::Word(Undo))),
        button(
            text("重做")
                .size(11.0)
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if wd.redo_stack.is_empty() { ink3 } else { ink2 }),
        )
        .padding([4, 8])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
        .on_press_maybe((!wd.redo_stack.is_empty()).then_some(Message::Word(Redo))),
        chip_btn(
            if painter_on { "格式刷 ●" } else { "格式刷" },
            painter_on,
            p,
            Message::Word(ToggleFormatPainter),
        ),
        chip_btn("清除格式", false, p, Message::Word(ClearFormatting)),
        sep(),
        chip_btn("正文", is_para, p, Message::Word(ConvertBlock(WordBlockKind::Paragraph))),
        chip_btn("H1", is_h1, p, Message::Word(ConvertBlock(WordBlockKind::Heading1))),
        chip_btn("H2", is_h2, p, Message::Word(ConvertBlock(WordBlockKind::Heading2))),
        chip_btn("H3", is_h3, p, Message::Word(ConvertBlock(WordBlockKind::Heading3))),
        chip_btn("• 列表", is_ul, p, Message::Word(ConvertBlock(WordBlockKind::BulletList))),
        chip_btn("1. 编号", is_ol, p, Message::Word(ConvertBlock(WordBlockKind::OrderedList))),
        sep(),
        paper_pick_list(
            &WordFontFamilyOption::ALL[..],
            Some(cur_family_opt),
            |opt| Message::Word(SetFontFamily(opt)),
            p,
        )
        .width(Length::Fixed(104.0)),
        paper_pick_list(
            &WordFontSizeOption::ALL[..],
            Some(cur_size_opt),
            |opt| Message::Word(SetFontSize(opt)),
            p,
        )
        .width(Length::Fixed(68.0)),
        chip_btn("B", is_bold, p, Message::Word(ToggleBold)),
        chip_btn("I", is_italic, p, Message::Word(ToggleItalic)),
        chip_btn("U", is_under, p, Message::Word(ToggleUnderline)),
        chip_btn("S", is_strike, p, Message::Word(ToggleStrike)),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    // Row 2: Text Color, Highlight Swatches, Alignment (incl. Justify), Line Spacing, Indents, Insert Objects & Table Ops
    let mut row2 = row![
        text("字色")
            .size(10.5)
            .color(ink3)
            .shaping(text::Shaping::Advanced),
        color_swatch(None, rgba(p.ink_1), false),
        color_swatch(Some("#0F766E"), Color::from_rgb8(15, 118, 110), false),
        color_swatch(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216), false),
        color_swatch(Some("#DC2626"), Color::from_rgb8(220, 38, 38), false),
        color_swatch(Some("#B45309"), Color::from_rgb8(180, 83, 9), false),
        sep(),
        text("高亮")
            .size(10.5)
            .color(ink3)
            .shaping(text::Shaping::Advanced),
        color_swatch(None, p.bg_paper, true),
        color_swatch(Some("#FEF08A"), Color::from_rgb8(254, 240, 138), true),
        color_swatch(Some("#BBF7D0"), Color::from_rgb8(187, 247, 208), true),
        color_swatch(Some("#BAE6FD"), Color::from_rgb8(186, 230, 253), true),
        color_swatch(Some("#FBCFE8"), Color::from_rgb8(251, 207, 232), true),
        sep(),
        chip_btn("左", cur_align == Align::Left, p, Message::Word(SetAlign(Align::Left))),
        chip_btn("中", cur_align == Align::Center, p, Message::Word(SetAlign(Align::Center))),
        chip_btn("右", cur_align == Align::Right, p, Message::Word(SetAlign(Align::Right))),
        chip_btn("两端", cur_align == Align::Justify, p, Message::Word(SetAlign(Align::Justify))),
        sep(),
        paper_pick_list(
            &WordLineSpacingOption::ALL[..],
            Some(cur_spacing_opt),
            |opt| Message::Word(SetLineSpacing(opt)),
            p,
        )
        .width(Length::Fixed(94.0)),
        chip_btn("首行缩进", has_first_indent, p, Message::Word(ToggleFirstLineIndent)),
        chip_btn("⇤", false, p, Message::Word(AdjustIndent(-1))),
        chip_btn("⇥", false, p, Message::Word(AdjustIndent(1))),
        sep(),
        chip_btn("+ 图片", false, p, Message::Word(PickInsertImage)),
        chip_btn("+ 表格", false, p, Message::Word(InsertBlock(WordBlockKind::Table))),
        chip_btn("+ 分页", false, p, Message::Word(InsertBlock(WordBlockKind::PageBreak))),
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if matches!(sel_block, Some(Block::Table { .. })) {
        row2 = row2.push(sep());
        for (label, action) in [
            ("＋行", TableAddRow),
            ("−行", TableRemoveRow),
            ("＋列", TableAddCol),
            ("−列", TableRemoveCol),
            ("删表", DeleteTable),
        ] {
            row2 = row2.push(chip_btn(label, false, p, Message::Word(action)));
        }
    }

    container(column![row1.wrap(), row2.wrap()].spacing(5).width(Length::Fill))
        .padding([6, 10])
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 10.0.into()))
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
    let page_preset = WordPagePreset::from_page(&wd.document.page);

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
        text(format!("{words} 词 / {chars} 字符"))
            .size(11.0)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
        text("·").size(11.0).color(ink3),
        text(format!("{page_preset}"))
            .size(10.5)
            .shaping(text::Shaping::Advanced)
            .color(ink3),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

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
        .push(zoom_chip(75))
        .push(zoom_chip(85))
        .push(zoom_chip(100))
        .push(zoom_chip(115))
        .push(zoom_chip(130));

    container(bar)
        .padding([5, 12])
        .width(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_paper, 8.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.22),
                width: 1.0,
                radius: 8.0.into(),
            })
        })
        .into()
}
