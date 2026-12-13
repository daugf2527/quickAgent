//! WPS-Pro / Linear-grade Floating Selection Mini-Toolbar & Context-Aware Right-Click Menus.

use crate::icons::{UiIcon, ui_icon};
use crate::state::{
    AppRuntime, Message, WordBlockKind, WordContextTarget, WordFloatingKind, WordFloatingMenu,
    WordFontFamilyOption, WordFontSizeOption, WordMessage, WordRibbonTab, WordTableBorderStyle,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::paper_pick_list;
use crate::views::{mono_font, semibold_font, ui_font};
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
    fill: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    let bg = if active { p.bg_paper } else { Color::TRANSPARENT };
    let mut b = button(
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
    .on_press(msg);
    if fill {
        b = b.width(Length::Fill);
    }
    b.into()
}

fn icon_menu_row<'a>(
    icon: UiIcon,
    label: &'static str,
    shortcut: &'static str,
    danger: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let fg = if danger { rgba(p.coral) } else { rgba(p.ink_1) };
    let icon_color = if danger { rgba(p.coral) } else { rgba(p.ink_3) };
    let hover_bg = if danger { p.coral_soft } else { p.bg_tint_hover };

    let mut r = row![
        container(ui_icon(icon, 13.0, icon_color))
            .width(Length::Fixed(20.0))
            .center_x(Length::Fixed(20.0)),
        text(label)
            .size(11.5)
            .font(ui_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
        space::horizontal(),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    if !shortcut.is_empty() {
        r = r.push(
            container(
                text(shortcut)
                    .size(9.5)
                    .font(mono_font())
                    .color(rgba(p.ink_3))
                    .wrapping(text::Wrapping::None),
            )
            .padding([1, 5])
            .style(move |_| flat_surface(p.bg_tint_solid, 4.0.into())),
        );
    }

    button(r)
        .width(Length::Fill)
        .padding([6, 8])
        .style(flat_button(Color::TRANSPARENT, hover_bg, fg, 7.0.into()))
        .on_press(msg)
        .into()
}

fn menu_divider<'a>(p: Palette) -> Element<'a, Message> {
    container(
        container(space().width(Length::Fill).height(Length::Fixed(1.0)))
            .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
    )
    .padding([3, 6])
    .width(Length::Fill)
    .into()
}

fn section_label<'a>(label: &'static str, p: Palette) -> Element<'a, Message> {
    container(
        text(label)
            .size(9.5)
            .font(semibold_font())
            .color(rgba(p.ink_3))
            .shaping(text::Shaping::Advanced),
    )
    .padding([2, 6])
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

    // Row 1: Font pickers + segmented text style capsule + close
    let style_grp = seg_capsule(
        row![
            mini_btn("A+", false, false, p, Message::Word(StepFontSize(1))),
            mini_btn("A-", false, false, p, Message::Word(StepFontSize(-1))),
            mini_btn("B", is_bold, false, p, Message::Word(ToggleBold)),
            mini_btn("I", is_italic, false, p, Message::Word(ToggleItalic)),
            mini_btn("U", is_under, false, p, Message::Word(ToggleUnderline)),
            mini_btn("S", is_strike, false, p, Message::Word(ToggleStrike)),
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

    // Row 2: Text colors + Highlights + Segmented Align
    let align_grp = seg_capsule(
        row![
            mini_btn("左", cur_align == Align::Left, false, p, Message::Word(SetAlign(Align::Left))),
            mini_btn("中", cur_align == Align::Center, false, p, Message::Word(SetAlign(Align::Center))),
            mini_btn("右", cur_align == Align::Right, false, p, Message::Word(SetAlign(Align::Right))),
            mini_btn("两端", cur_align == Align::Justify, false, p, Message::Word(SetAlign(Align::Justify))),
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

    // Row 3: Signature recessed AI Action Strip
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
    use WordMessage::*;
    let wd = &app.word_studio;
    let has_sel = !wd.paper.collapsed();
    let painter_on = wd.format_painter.is_some();
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let card_shell = |body: Element<'a, Message>, width: f32| -> Element<'a, Message> {
        container(body)
            .padding(8)
            .width(Length::Fixed(width))
            .style(move |_| {
                flat_surface(p.bg_paper, 12.0.into())
                    .border(Border {
                        color: rgba(p.ink_4).scale_alpha(0.26),
                        width: 1.0,
                        radius: 12.0.into(),
                    })
                    .shadow(Shadow {
                        color: Color::BLACK.scale_alpha(0.15),
                        offset: Vector::new(0.0, 10.0),
                        blur_radius: 26.0,
                    })
            })
            .into()
    };

    if let WordContextTarget::Table(bidx) = target {
        let cur_border = wd.table_border_style(bidx);
        let grid_btn = |icon: UiIcon, label: &'static str, msg: Message| {
            button(
                row![
                    ui_icon(icon, 11.5, ink3),
                    text(label)
                        .size(11.0)
                        .color(ink1)
                        .wrapping(text::Wrapping::None)
                        .shaping(text::Shaping::Advanced),
                ]
                .spacing(5)
                .align_y(Alignment::Center),
            )
            .width(Length::Fill)
            .padding([5, 8])
            .style(flat_button(p.bg_tint_solid, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(msg)
        };

        let border_bar = seg_capsule(
            row![
                mini_btn(
                    "全边框",
                    cur_border == WordTableBorderStyle::FullGrid,
                    true,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::FullGrid)),
                ),
                mini_btn(
                    "三线表",
                    cur_border == WordTableBorderStyle::ThreeLine,
                    true,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::ThreeLine)),
                ),
                mini_btn(
                    "无边框",
                    cur_border == WordTableBorderStyle::Borderless,
                    true,
                    p,
                    Message::Word(SetTableBorderStyle(WordTableBorderStyle::Borderless)),
                ),
            ]
            .spacing(2)
            .width(Length::Fill)
            .into(),
            p,
        );

        let shade_bar = seg_capsule(
            row![
                mini_btn("浅灰", false, true, p, Message::Word(TableSetCellShading(Some("#F1F5F9".into())))),
                mini_btn("浅绿", false, true, p, Message::Word(TableSetCellShading(Some("#ECFDF5".into())))),
                mini_btn("浅蓝", false, true, p, Message::Word(TableSetCellShading(Some("#EFF6FF".into())))),
                mini_btn("清除", false, true, p, Message::Word(TableSetCellShading(None))),
            ]
            .spacing(2)
            .width(Length::Fill)
            .into(),
            p,
        );

        let body = column![
            section_label("行列插入", p),
            row![
                grid_btn(UiIcon::ArrowUp, "上方插行", Message::Word(TableInsertRowRelative(false))),
                grid_btn(UiIcon::ArrowDown, "下方插行", Message::Word(TableInsertRowRelative(true))),
            ]
            .spacing(5)
            .width(Length::Fill),
            row![
                grid_btn(UiIcon::Plus, "左侧插列", Message::Word(TableInsertColRelative(false))),
                grid_btn(UiIcon::ArrowRight, "右侧插列", Message::Word(TableInsertColRelative(true))),
            ]
            .spacing(5)
            .width(Length::Fill),
            menu_divider(p),
            icon_menu_row(UiIcon::Table, "向右合并单元格", "", false, p, Message::Word(TableToggleMergeRight)),
            icon_menu_row(UiIcon::Layers, "拆分合并单元格", "", false, p, Message::Word(TableSplitCell)),
            menu_divider(p),
            section_label("边框样式", p),
            border_bar,
            section_label("单元格底纹", p),
            shade_bar,
            menu_divider(p),
            icon_menu_row(UiIcon::Trash, "删除当前行", "", true, p, Message::Word(TableRemoveRow)),
            icon_menu_row(UiIcon::Trash, "删除当前列", "", true, p, Message::Word(TableRemoveCol)),
            icon_menu_row(UiIcon::Trash, "删除整个表格", "", true, p, Message::Word(DeleteTable)),
        ]
        .spacing(3)
        .width(Length::Fill);
        return card_shell(body.into(), 252.0);
    }

    if let WordContextTarget::Image(bidx) = target {
        let size_bar = seg_capsule(
            row![
                mini_btn("小 240", false, true, p, Message::Word(SetImageWidth(bidx, 240.0))),
                mini_btn("中 420", false, true, p, Message::Word(SetImageWidth(bidx, 420.0))),
                mini_btn("全宽", false, true, p, Message::Word(SetImageWidth(bidx, 580.0))),
            ]
            .spacing(2)
            .width(Length::Fill)
            .into(),
            p,
        );
        let body = column![
            section_label("图片宽度", p),
            size_bar,
            menu_divider(p),
            icon_menu_row(UiIcon::Plus, "插入新图片…", "", false, p, Message::Word(PickInsertImage)),
            icon_menu_row(UiIcon::Trash, "删除图片", "", true, p, Message::Word(DeleteImage(bidx))),
        ]
        .spacing(3)
        .width(Length::Fill);
        return card_shell(body.into(), 224.0);
    }

    // Text Context Menu: Top 3-column Clipboard Dock with shortcut sub-labels
    let clip_tile = |label: &'static str, key: &'static str, enabled: bool, msg: Message| {
        button(
            column![
                text(label)
                    .size(11.0)
                    .font(semibold_font())
                    .color(if enabled { ink1 } else { ink3 })
                    .shaping(text::Shaping::Advanced),
                text(key)
                    .size(9.0)
                    .font(mono_font())
                    .color(ink3),
            ]
            .spacing(1)
            .align_x(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([5, 4])
        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 6.0.into()))
        .on_press_maybe(enabled.then_some(msg))
    };

    let clipboard_dock = seg_capsule(
        row![
            clip_tile("剪切", "Ctrl+X", has_sel, Message::Word(CutSelection)),
            clip_tile("复制", "Ctrl+C", has_sel, Message::Word(CopySelection)),
            clip_tile("粘贴", "Ctrl+V", true, Message::Word(RequestPaste)),
        ]
        .spacing(3)
        .width(Length::Fill)
        .into(),
        p,
    );

    let ai_card_row = button(
        row![
            container(ui_icon(UiIcon::Bolt, 13.0, brand_deep))
                .width(Length::Fixed(20.0))
                .center_x(Length::Fixed(20.0)),
            text(if has_sel { "AI 润色选中内容" } else { "AI 一键校对文档" })
                .size(11.5)
                .font(semibold_font())
                .color(brand_deep)
                .shaping(text::Shaping::Advanced),
            space::horizontal(),
            ui_icon(UiIcon::ArrowRight, 11.5, brand_deep),
        ]
        .spacing(6)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .width(Length::Fill)
    .padding([6, 8])
    .style(move |_, status| {
        let mut st = flat_button(p.brand_soft, p.bg_tint_hover, brand_deep, 8.0.into())(
            &iced::Theme::Light,
            status,
        );
        st.border = Border {
            color: brand.scale_alpha(0.28),
            width: 1.0,
            radius: 8.0.into(),
        };
        st
    })
    .on_press(Message::Word(if has_sel {
        TriggerAiSelectionAction("润色")
    } else {
        TriggerAiProofread
    }));

    let heading_bar = seg_capsule(
        row![
            mini_btn("正文", false, true, p, Message::Word(ConvertBlock(WordBlockKind::Paragraph))),
            mini_btn("H1", false, true, p, Message::Word(ConvertBlock(WordBlockKind::Heading1))),
            mini_btn("H2", false, true, p, Message::Word(ConvertBlock(WordBlockKind::Heading2))),
            mini_btn("H3", false, true, p, Message::Word(ConvertBlock(WordBlockKind::Heading3))),
            mini_btn("引用", false, true, p, Message::Word(ConvertBlock(WordBlockKind::Quote))),
        ]
        .spacing(2)
        .width(Length::Fill)
        .into(),
        p,
    );

    let has_link = wd
        .selected_primary_run()
        .and_then(|r| r.link.as_deref())
        .is_some_and(|u| !u.trim().is_empty());

    let mut body = column![
        clipboard_dock,
        icon_menu_row(UiIcon::Doc, "仅粘贴纯文本", "Ctrl+Shift+V", false, p, Message::Word(PastePlainText)),
        menu_divider(p),
        ai_card_row,
        section_label("段落样式", p),
        heading_bar,
    ]
    .spacing(3)
    .width(Length::Fill);

    if has_link {
        body = body
            .push(menu_divider(p))
            .push(icon_menu_row(UiIcon::ArrowRight, "打开超链接", "", false, p, Message::Word(OpenActiveLink)))
            .push(icon_menu_row(UiIcon::Close, "清除超链接", "", true, p, Message::Word(ClearHyperlink)));
    }

    body = body
        .push(menu_divider(p))
        .push(icon_menu_row(UiIcon::Layers, "项目符号列表", "", false, p, Message::Word(ConvertBlock(WordBlockKind::BulletList))))
        .push(icon_menu_row(UiIcon::Layers, "编号列表", "", false, p, Message::Word(ConvertBlock(WordBlockKind::OrderedList))))
        .push(icon_menu_row(
            UiIcon::Pencil,
            if painter_on { "关闭格式刷" } else { "格式刷" },
            "",
            false,
            p,
            Message::Word(ToggleFormatPainter),
        ))
        .push(menu_divider(p))
        .push(icon_menu_row(UiIcon::Paperclip, "插入超链接…", "Ctrl+K", false, p, Message::Word(SetRibbonTab(WordRibbonTab::Insert))))
        .push(icon_menu_row(UiIcon::Chat, "插入批注", "", false, p, Message::Word(ToggleReviewPanel)))
        .push(icon_menu_row(UiIcon::Search, "查找与替换", "Ctrl+F", false, p, Message::Word(ToggleFindBar)))
        .push(menu_divider(p))
        .push(icon_menu_row(UiIcon::Trash, "清除格式", "", true, p, Message::Word(ClearFormatting)));

    card_shell(body.into(), 252.0)
}

pub(super) fn view_floating_overlay<'a>(
    app: &'a AppRuntime,
    menu: WordFloatingMenu,
    p: Palette,
) -> Element<'a, Message> {
    let mini = build_mini_toolbar(app, p);
    let max_x = (menu.canvas_w - 414.0).max(8.0);
    let (left, top, content): (f32, f32, Element<'a, Message>) = match menu.kind {
        WordFloatingKind::SelectionBar => {
            let x = (menu.x - 40.0).clamp(8.0, max_x);
            let above_y = menu.y - 118.0;
            let y = if above_y >= 8.0 {
                above_y
            } else {
                (menu.y + 26.0).min((menu.canvas_h - 122.0).max(8.0))
            };
            (x, y, mini)
        }
        WordFloatingKind::ContextMenu => {
            let x = menu.x.clamp(8.0, max_x);
            let ctx = build_context_menu(app, menu.target, p);
            let show_mini = matches!(menu.target, WordContextTarget::Text);
            let total_h = if show_mini { 496.0 } else { 388.0 };
            let y = (menu.y - if show_mini { 114.0 } else { 12.0 })
                .clamp(8.0, (menu.canvas_h - total_h).max(8.0));
            let content = if show_mini {
                column![mini, ctx].spacing(7).align_x(Alignment::Start).into()
            } else {
                ctx
            };
            (x, y, content)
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
