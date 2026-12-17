//! WPS-Pro style Floating Selection Mini-Toolbar & Context-Aware Right-Click Menus for Word Studio.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, Message, WordBlockKind, WordContextTarget, WordFloatingKind, WordFloatingMenu,
    WordFontFamilyOption, WordFontSizeOption, WordMessage, WordRibbonTab, WordTableBorderStyle,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::office::menu_icons::{
    OfficeMenuIcon, bottom_dock_card, bottom_dock_tile, dock_vsep, menu_card, menu_divider,
    menu_row, menu_split_row, top_icon_btn,
};
use crate::views::ui::paper_pick_list;
use crate::views::{semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Border, Color, Element, Length, Padding, Shadow, Vector};
use rust_docx::ast::Align;

fn seg_capsule<'a>(content: Element<'a, Message>, p: Palette) -> Element<'a, Message> {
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

fn mini_btn<'a>(
    label: &'static str,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if active { p.bg_paper } else { Color::TRANSPARENT };
    button(
        text(label)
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
                color: rgba(p.brand).scale_alpha(0.38),
                width: 1.0,
                radius: 6.0.into(),
            };
        }
        st
    })
    .on_press(msg)
    .into()
}

fn build_mini_toolbar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use WordMessage::*;
    let wd = &app.word_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let run = wd.selected_primary_run();
    let is_bold = run.and_then(|r| r.bold).unwrap_or(false);
    let is_italic = run.and_then(|r| r.italic).unwrap_or(false);
    let is_under = run.and_then(|r| r.underline).unwrap_or(false);
    let is_strike = run.and_then(|r| r.strike).unwrap_or(false);
    let cur_pt = run.and_then(|r| r.font_size_pt).unwrap_or(11.0);
    let cur_size = WordFontSizeOption::nearest(cur_pt);
    let cur_family = WordFontFamilyOption::from_ooxml(run.and_then(|r| r.font_family.as_deref()));
    let cur_align = wd.selected_align();

    let swatch = |hex: Option<&'static str>, color: Color, is_hl: bool| {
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
                    flat_surface(color, radius.into()).border(Border {
                        color: if active { brand } else { rgba(p.ink_4).scale_alpha(0.38) },
                        width: if active { 2.0 } else { 1.0 },
                        radius: radius.into(),
                    })
                }),
        )
        .padding(2)
        .style(flat_button(
            if active { p.brand_soft } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            radius.into(),
        ))
        .on_press(msg)
    };

    let vsep = || {
        container(space().width(Length::Fixed(1.0)).height(Length::Fixed(14.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.22), 1.0.into()))
    };

    let style_grp = seg_capsule(
        row![
            mini_btn("A+", false, p, Message::Word(StepFontSize(1))),
            mini_btn("A-", false, p, Message::Word(StepFontSize(-1))),
            mini_btn("B", is_bold, p, Message::Word(ToggleBold)),
            mini_btn("I", is_italic, p, Message::Word(ToggleItalic)),
            mini_btn("U", is_under, p, Message::Word(ToggleUnderline)),
            mini_btn("S", is_strike, p, Message::Word(ToggleStrike)),
        ]
        .spacing(1)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    let row1 = row![
        paper_pick_list(
            &WordFontFamilyOption::ALL[..],
            Some(cur_family),
            |opt| Message::Word(SetFontFamily(opt)),
            p,
        )
        .width(Length::Fixed(92.0)),
        paper_pick_list(
            &WordFontSizeOption::ALL[..],
            Some(cur_size),
            |opt| Message::Word(SetFontSize(opt)),
            p,
        )
        .width(Length::Fixed(82.0)),
        style_grp,
        space::horizontal(),
        button(ui_icon(UiIcon::Close, 11.5, ink3))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Word(HideFloatingMenu)),
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let align_grp = seg_capsule(
        row![
            mini_btn("左", cur_align == Align::Left, p, Message::Word(SetAlign(Align::Left))),
            mini_btn("中", cur_align == Align::Center, p, Message::Word(SetAlign(Align::Center))),
            mini_btn("右", cur_align == Align::Right, p, Message::Word(SetAlign(Align::Right))),
            mini_btn("两端", cur_align == Align::Justify, p, Message::Word(SetAlign(Align::Justify))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let row2 = row![
        text("字色").size(10.0).color(ink3).shaping(text::Shaping::Advanced),
        swatch(None, ink1, false),
        swatch(Some("#0F766E"), Color::from_rgb8(15, 118, 110), false),
        swatch(Some("#1D4ED8"), Color::from_rgb8(29, 78, 216), false),
        swatch(Some("#DC2626"), Color::from_rgb8(220, 38, 38), false),
        vsep(),
        text("高亮").size(10.0).color(ink3).shaping(text::Shaping::Advanced),
        swatch(None, p.bg_paper, true),
        swatch(Some("#FEF08A"), Color::from_rgb8(254, 240, 138), true),
        swatch(Some("#BBF7D0"), Color::from_rgb8(187, 247, 208), true),
        swatch(Some("#BAE6FD"), Color::from_rgb8(186, 230, 253), true),
        space::horizontal(),
        align_grp,
    ]
    .spacing(4)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let ai_chip = |label: &'static str, msg: Message| {
        button(
            text(label)
                .size(10.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink2),
        )
        .padding([3, 8])
        .style(move |_, status| {
            let mut st = flat_button(p.bg_paper, p.bg_tint_hover, brand_deep, 6.0.into())(
                &iced::Theme::Light,
                status,
            );
            st.border = Border {
                color: brand.scale_alpha(0.24),
                width: 1.0,
                radius: 6.0.into(),
            };
            st
        })
        .on_press(msg)
    };

    let ai_strip = container(
        row![
            ui_icon(UiIcon::Bolt, 12.0, brand_deep),
            text("AI 助手")
                .size(10.5)
                .font(semibold_font())
                .color(brand_deep)
                .shaping(text::Shaping::Advanced),
            space::horizontal(),
            ai_chip("润色", Message::Word(TriggerAiSelectionAction("润色"))),
            ai_chip("扩写", Message::Word(TriggerAiSelectionAction("扩写"))),
            ai_chip("精简", Message::Word(TriggerAiSelectionAction("精简"))),
            ai_chip("翻译", Message::Word(TriggerAiSelectionAction("翻译"))),
            ai_chip("批注", Message::Word(ToggleReviewPanel)),
        ]
        .spacing(5)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([5, 8])
    .width(Length::Fill)
    .style(move |_| {
        flat_surface(p.brand_soft, 8.0.into()).border(Border {
            color: brand.scale_alpha(0.22),
            width: 1.0,
            radius: 8.0.into(),
        })
    });

    container(column![row1, row2, ai_strip].spacing(6).width(Length::Fill))
        .padding([8, 10])
        .width(Length::Fixed(404.0))
        .style(move |_| {
            flat_surface(p.bg_paper, 12.0.into())
                .border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.26),
                    width: 1.0,
                    radius: 12.0.into(),
                })
                .shadow(Shadow {
                    color: Color::BLACK.scale_alpha(0.13),
                    offset: Vector::new(0.0, 8.0),
                    blur_radius: 24.0,
                })
        })
        .into()
}

fn build_context_menu<'a>(
    app: &'a AppRuntime,
    target: WordContextTarget,
    p: Palette,
) -> Element<'a, Message> {
    use OfficeMenuIcon::*;
    use WordMessage::*;

    let wd = &app.word_studio;
    let has_sel = !wd.paper.collapsed();
    let painter_on = wd.format_painter.is_some();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);

    let close_btn = || {
        button(ui_icon(UiIcon::Close, 11.0, ink3))
            .padding(4)
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press(Message::Word(HideFloatingMenu))
    };

    if let WordContextTarget::Table(_bidx) = target {
        let top_bar = container(
            row![
                top_icon_btn(TableInsertRow, true, p, Message::Word(TableInsertRowRelative(true))),
                top_icon_btn(TableInsertCol, true, p, Message::Word(TableInsertColRelative(true))),
                top_icon_btn(TableMerge, true, p, Message::Word(TableToggleMergeRight)),
                top_icon_btn(Delete, true, p, Message::Word(TableRemoveRow)),
                space::horizontal(),
                close_btn(),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([2, 4]);

        let main_card = menu_card(
            column![
                top_bar,
                menu_divider(p),
                menu_row(TableInsertRow, "上方插入行", "", false, p, Message::Word(TableInsertRowRelative(false))),
                menu_row(TableInsertRow, "下方插入行", "", false, p, Message::Word(TableInsertRowRelative(true))),
                menu_row(TableInsertCol, "左侧插入列", "", false, p, Message::Word(TableInsertColRelative(false))),
                menu_row(TableInsertCol, "右侧插入列", "", false, p, Message::Word(TableInsertColRelative(true))),
                menu_divider(p),
                menu_split_row(
                    TableMerge,
                    "向右合并单元格",
                    Message::Word(TableToggleMergeRight),
                    TableSplit,
                    Message::Word(TableSplitCell),
                    p,
                ),
                menu_row(
                    BorderFrame,
                    "设为学术三线表",
                    "",
                    false,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::ThreeLine)),
                ),
                menu_row(
                    FillBucket,
                    "表头浅灰底纹",
                    "",
                    false,
                    p,
                    Message::Word(TableSetCellShading(Some("#F1F5F9".into()))),
                ),
                menu_divider(p),
                menu_row(Delete, "删除当前行", "", true, p, Message::Word(TableRemoveRow)),
                menu_row(Delete, "删除当前列", "", true, p, Message::Word(TableRemoveCol)),
                menu_row(Delete, "删除整个表格", "", true, p, Message::Word(DeleteTable)),
            ]
            .spacing(1)
            .width(Length::Fill)
            .into(),
            236.0,
            p,
        );

        let dock = bottom_dock_card(
            row![
                bottom_dock_tile(
                    BorderFrame,
                    "全边框",
                    false,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::FullGrid)),
                ),
                bottom_dock_tile(
                    StyleBrush,
                    "三线表",
                    false,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::ThreeLine)),
                ),
                bottom_dock_tile(
                    FillBucket,
                    "浅蓝底纹",
                    false,
                    p,
                    Message::Word(TableSetCellShading(Some("#EFF6FF".into()))),
                ),
                bottom_dock_tile(
                    ClearFormat,
                    "清底纹",
                    false,
                    p,
                    Message::Word(TableSetCellShading(None)),
                ),
            ]
            .spacing(2)
            .align_y(Alignment::Center)
            .into(),
            p,
        );

        return column![main_card, dock]
            .spacing(6)
            .align_x(Alignment::Start)
            .into();
    }

    if let WordContextTarget::Image(bidx) = target {
        let top_bar = container(
            row![
                top_icon_btn(Image, true, p, Message::Word(PickInsertImage)),
                top_icon_btn(Properties, true, p, Message::Word(SetImageWidth(bidx, 420.0))),
                top_icon_btn(Delete, true, p, Message::Word(DeleteImage(bidx))),
                space::horizontal(),
                close_btn(),
            ]
            .spacing(4)
            .align_y(Alignment::Center)
            .width(Length::Fill),
        )
        .padding([2, 4]);

        let main_card = menu_card(
            column![
                top_bar,
                menu_divider(p),
                menu_row(Image, "小尺寸 (240px)", "", false, p, Message::Word(SetImageWidth(bidx, 240.0))),
                menu_row(Image, "标准宽度 (420px)", "", false, p, Message::Word(SetImageWidth(bidx, 420.0))),
                menu_row(Image, "通栏全宽 (580px)", "", false, p, Message::Word(SetImageWidth(bidx, 580.0))),
                menu_divider(p),
                menu_row(Image, "插入新图片…", "", false, p, Message::Word(PickInsertImage)),
                menu_row(Delete, "删除图片", "Del", true, p, Message::Word(DeleteImage(bidx))),
            ]
            .spacing(1)
            .width(Length::Fill)
            .into(),
            224.0,
            p,
        );
        return main_card;
    }

    // Text Context Menu — WPS pure-colorful-icon top bar + one-feature-per-row + bottom detached quick dock
    let top_bar = container(
        row![
            top_icon_btn(Copy, has_sel, p, Message::Word(CopySelection)),
            top_icon_btn(Cut, has_sel, p, Message::Word(CutSelection)),
            top_icon_btn(Paste, true, p, Message::Word(RequestPaste)),
            top_icon_btn(PastePlain, true, p, Message::Word(PastePlainText)),
            space::horizontal(),
            close_btn(),
        ]
        .spacing(4)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .padding([2, 4]);

    let has_link = wd
        .selected_primary_run()
        .and_then(|r| r.link.as_deref())
        .is_some_and(|u| !u.trim().is_empty());

    let mut body = column![
        top_bar,
        menu_divider(p),
        menu_split_row(
            Heading,
            "转为标题 1",
            Message::Word(ConvertBlock(WordBlockKind::Heading1)),
            StyleBrush,
            Message::Word(ConvertBlock(WordBlockKind::Heading2)),
            p,
        ),
        menu_split_row(
            BulletList,
            "项目符号列表",
            Message::Word(ConvertBlock(WordBlockKind::BulletList)),
            NumberList,
            Message::Word(ConvertBlock(WordBlockKind::OrderedList)),
            p,
        ),
        menu_divider(p),
        menu_row(
            FormatPainter,
            if painter_on { "关闭格式刷" } else { "格式刷" },
            "",
            false,
            p,
            Message::Word(ToggleFormatPainter),
        ),
    ]
    .spacing(1)
    .width(Length::Fill);

    if has_link {
        body = body
            .push(menu_row(Link, "打开超链接", "", false, p, Message::Word(OpenActiveLink)))
            .push(menu_row(ClearFormat, "清除超链接", "", true, p, Message::Word(ClearHyperlink)));
    }

    body = body
        .push(menu_row(
            Link,
            "超链接…",
            "Ctrl+K",
            false,
            p,
            Message::Word(SetRibbonTab(WordRibbonTab::Insert)),
        ))
        .push(menu_row(Comment, "插入批注", "", false, p, Message::Word(ToggleReviewPanel)))
        .push(menu_row(Search, "查找与替换", "Ctrl+F", false, p, Message::Word(ToggleFindBar)))
        .push(menu_divider(p))
        .push(menu_row(ClearFormat, "清除格式", "", true, p, Message::Word(ClearFormatting)));

    let main_card = menu_card(body.into(), 238.0, p);

    let dock = bottom_dock_card(
        row![
            bottom_dock_tile(BoldStyle, "加粗", false, p, Message::Word(ToggleBold)),
            bottom_dock_tile(
                StyleBrush,
                "正文",
                false,
                p,
                Message::Word(ConvertBlock(WordBlockKind::Paragraph)),
            ),
            bottom_dock_tile(
                FillBucket,
                "高亮",
                false,
                p,
                Message::Word(SetHighlight(Some("#FEF08A".into()))),
            ),
            bottom_dock_tile(
                FormatPainter,
                "格式刷",
                false,
                p,
                Message::Word(ToggleFormatPainter),
            ),
            dock_vsep(p),
            bottom_dock_tile(
                AiPrism,
                if has_sel { "AI 润色" } else { "AI 校对" },
                true,
                p,
                Message::Word(if has_sel {
                    TriggerAiSelectionAction("润色")
                } else {
                    TriggerAiProofread
                }),
            ),
        ]
        .spacing(2)
        .align_y(Alignment::Center)
        .into(),
        p,
    );

    column![main_card, dock]
        .spacing(6)
        .align_x(Alignment::Start)
        .into()
}

pub(super) fn view_floating_overlay<'a>(
    app: &'a AppRuntime,
    menu: WordFloatingMenu,
    p: Palette,
) -> Element<'a, Message> {
    let max_x_mini = (menu.canvas_w - 414.0).max(8.0);
    let max_x_ctx = (menu.canvas_w - 290.0).max(8.0);
    let (left, top, content): (f32, f32, Element<'a, Message>) = match menu.kind {
        WordFloatingKind::SelectionBar => {
            let mini = build_mini_toolbar(app, p);
            let x = (menu.x - 40.0).clamp(8.0, max_x_mini);
            let above_y = menu.y - 118.0;
            let y = if above_y >= 8.0 {
                above_y
            } else {
                (menu.y + 26.0).min((menu.canvas_h - 122.0).max(8.0))
            };
            (x, y, mini)
        }
        WordFloatingKind::ContextMenu => {
            let x = menu.x.clamp(8.0, max_x_ctx);
            let ctx = build_context_menu(app, menu.target, p);
            let total_h = match menu.target {
                WordContextTarget::Text => 400.0,
                WordContextTarget::Table(_) => 450.0,
                WordContextTarget::Image(_) => 260.0,
            };
            let y = (menu.y - 14.0).clamp(8.0, (menu.canvas_h - total_h).max(8.0));
            (x, y, ctx)
        }
    };

    container(content)
        .width(Length::Fill)
        .height(Length::Fill)
        .padding(Padding {
            top,
            left,
            right: 0.0,
            bottom: 0.0,
        })
        .into()
}
