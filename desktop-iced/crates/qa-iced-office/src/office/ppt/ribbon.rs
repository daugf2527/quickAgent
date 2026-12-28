//! PPT Studio 4-Tab Modern Ribbon (开始 | 插入 | 设计 | 放映).

use crate::state::{
    AlignOnSlide, AppRuntime, Message, PPT_FONT_SIZES, PptAlign, PptLayout, PptMessage,
    PptRibbonTab, PptTheme, PptViewMode, ZOrderOp,
};
use crate::theme::{Palette, flat_button, flat_surface, rgba};
use crate::views::ui::paper_pick_list;
use crate::views::{semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text};
use iced::{Alignment, Border, Color, Element, Length};

use super::chip_btn;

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

fn sep<'a>(p: Palette) -> Element<'a, Message> {
    container(space().width(Length::Fixed(1.0)).height(Length::Fixed(16.0)))
        .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.24), 1.0.into()))
        .into()
}

pub(super) fn view_ribbon<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let mut tab_strip = row![].spacing(4).align_y(Alignment::Center).width(Length::Fill);
    for tab in PptRibbonTab::ALL {
        let active = ppt.ribbon_tab == tab;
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
                    text(tab.label())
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
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 7.0.into()))
            .on_press(Message::Ppt(SetRibbonTab(tab))),
        );
    }

    let ai_btn = button(
        text("✦ AI 优化本页")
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
    .on_press(Message::Ppt(TriggerAiPolish("排版与文案优化")));

    tab_strip = tab_strip
        .push(space::horizontal())
        .push(chip_btn("参考线", ppt.show_guides, p, Message::Ppt(ToggleGuides)))
        .push(pill_group(
            row![
                seg_btn("−", false, p, Message::Ppt(AdjustZoomDelta(-15))),
                seg_btn("75%", ppt.zoom_pct == 75, p, Message::Ppt(SetZoom(75))),
                seg_btn("100%", ppt.zoom_pct == 100, p, Message::Ppt(SetZoom(100))),
                seg_btn("125%", ppt.zoom_pct == 125, p, Message::Ppt(SetZoom(125))),
                seg_btn("+", false, p, Message::Ppt(AdjustZoomDelta(15))),
            ]
            .spacing(1)
            .into(),
            p,
        ))
        .push(chip_btn("备注", ppt.show_notes, p, Message::Ppt(ToggleNotesDrawer)))
        .push(ai_btn);

    let body: Element<'a, Message> = match ppt.ribbon_tab {
        PptRibbonTab::Home => view_ribbon_home(app, p),
        PptRibbonTab::Insert => view_ribbon_insert(p),
        PptRibbonTab::Design => view_ribbon_design(app, p),
        PptRibbonTab::SlideShow => view_ribbon_slideshow(app, p),
    };

    container(
        column![
            tab_strip,
            container(space().width(Length::Fill).height(Length::Fixed(1.0)))
                .style(move |_| flat_surface(rgba(p.ink_4).scale_alpha(0.16), 0.0.into())),
            body,
        ]
        .spacing(6)
        .width(Length::Fill),
    )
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

fn view_ribbon_home<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let sel = ppt.selected_shape();
    let cur_bold = sel.is_some_and(|s| s.bold);
    let cur_italic = sel.is_some_and(|s| s.italic);
    let cur_under = sel.is_some_and(|s| s.underline);
    let cur_bullets = sel.is_some_and(|s| s.bullets);
    let cur_align = sel.map(|s| s.align).unwrap_or(PptAlign::Left);
    let cur_size = sel.map(|s| s.size.round() as u16).unwrap_or(24);
    let nearest_size = PPT_FONT_SIZES
        .iter()
        .copied()
        .min_by_key(|&v| v.abs_diff(cur_size))
        .unwrap_or(24);

    let history_grp = pill_group(
        row![
            button(
                text("撤销")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if ppt.can_undo() { ink2 } else { ink3 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe(ppt.can_undo().then_some(Message::Ppt(Undo))),
            button(
                text("重做")
                    .size(11.0)
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if ppt.can_redo() { ink2 } else { ink3 }),
            )
            .padding([3, 6])
            .style(flat_button(Color::TRANSPARENT, p.bg_tint_hover, ink1, 6.0.into()))
            .on_press_maybe(ppt.can_redo().then_some(Message::Ppt(Redo))),
            seg_btn("复制元素", false, p, Message::Ppt(DuplicateSelectedShape)),
            seg_btn(
                if ppt.format_painter.is_some() { "✓ 格式刷" } else { "格式刷" },
                ppt.format_painter.is_some(),
                p,
                Message::Ppt(ToggleFormatPainter),
            ),
            seg_btn("删除", false, p, Message::Ppt(DeleteSelectedShape)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let text_grp = pill_group(
        row![
            seg_btn("A+", false, p, Message::Ppt(StepFontSize(1))),
            seg_btn("A-", false, p, Message::Ppt(StepFontSize(-1))),
            seg_btn("B", cur_bold, p, Message::Ppt(ToggleBold)),
            seg_btn("I", cur_italic, p, Message::Ppt(ToggleItalic)),
            seg_btn("U", cur_under, p, Message::Ppt(ToggleUnderline)),
            seg_btn("• 列表", cur_bullets, p, Message::Ppt(ToggleBullets)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let align_grp = pill_group(
        row![
            seg_btn("左", cur_align == PptAlign::Left, p, Message::Ppt(SetAlign(PptAlign::Left))),
            seg_btn("中", cur_align == PptAlign::Center, p, Message::Ppt(SetAlign(PptAlign::Center))),
            seg_btn("右", cur_align == PptAlign::Right, p, Message::Ppt(SetAlign(PptAlign::Right))),
        ]
        .spacing(1)
        .into(),
        p,
    );

    let arrange_grp = pill_group(
        row![
            seg_btn("置顶", false, p, Message::Ppt(ReorderShape(ZOrderOp::BringToFront))),
            seg_btn("置底", false, p, Message::Ppt(ReorderShape(ZOrderOp::SendToBack))),
            seg_btn("水平居中", false, p, Message::Ppt(AlignShape(AlignOnSlide::CenterH))),
            seg_btn("垂直居中", false, p, Message::Ppt(AlignShape(AlignOnSlide::CenterV))),
            seg_btn("水平均分", false, p, Message::Ppt(DistributeShapesH)),
            seg_btn("垂直均分", false, p, Message::Ppt(DistributeShapesV)),
        ]
        .spacing(1)
        .into(),
        p,
    );

    row![
        history_grp,
        paper_pick_list(
            PPT_FONT_SIZES,
            Some(nearest_size),
            |v| Message::Ppt(SetFontSize(v as f32)),
            p,
        )
        .text_size(11.0)
        .padding([3, 7])
        .width(Length::Fixed(58.0)),
        text_grp,
        align_grp,
        sep(p),
        arrange_grp,
    ]
    .spacing(5)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_insert<'a>(p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ink3 = rgba(p.ink_3);
    row![
        text("形状与内容").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(
            row![
                seg_btn("+ 文本", false, p, Message::Ppt(AddTextBox)),
                seg_btn("+ 卡片", false, p, Message::Ppt(AddCardBlock)),
                seg_btn("+ 圆角", false, p, Message::Ppt(AddRoundCard)),
                seg_btn("+ 椭圆", false, p, Message::Ppt(AddOvalBadge)),
                seg_btn("+ 箭头", false, p, Message::Ppt(AddArrowBadge)),
                seg_btn("+ 线", false, p, Message::Ppt(AddDividerLine)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        pill_group(
            row![
                seg_btn("+ 表格", false, p, Message::Ppt(AddTable)),
                seg_btn("+ 图片", false, p, Message::Ppt(PickInsertImage)),
            ]
            .spacing(2)
            .into(),
            p,
        ),
        sep(p),
        pill_group(
            row![
                seg_btn("+ 新建页", false, p, Message::Ppt(AddSlide)),
                seg_btn("复制当前页", false, p, Message::Ppt(DuplicateSlide)),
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

fn view_ribbon_design<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink3 = rgba(p.ink_3);

    let themes = pill_group(
        row![
            seg_btn(PptTheme::PurePaper.label(), false, p, Message::Ppt(ApplyTheme(PptTheme::PurePaper))),
            seg_btn(PptTheme::BusinessBlue.label(), false, p, Message::Ppt(ApplyTheme(PptTheme::BusinessBlue))),
            seg_btn(PptTheme::WarmSand.label(), false, p, Message::Ppt(ApplyTheme(PptTheme::WarmSand))),
            seg_btn(PptTheme::MidnightTech.label(), false, p, Message::Ppt(ApplyTheme(PptTheme::MidnightTech))),
        ]
        .spacing(2)
        .into(),
        p,
    );

    let mut layout_row = row![].spacing(2);
    for layout in PptLayout::ALL.iter().copied().take(5) {
        layout_row = layout_row.push(seg_btn(
            layout.label(),
            false,
            p,
            Message::Ppt(AddSlideWithLayout(layout)),
        ));
    }

    row![
        text("主题").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        themes,
        sep(p),
        text("新建版式").size(10.5).color(ink3).shaping(text::Shaping::Advanced),
        pill_group(layout_row.into(), p),
        sep(p),
        chip_btn(
            if ppt.deck.show_slide_numbers { "✓ 页码" } else { "页码" },
            ppt.deck.show_slide_numbers,
            p,
            Message::Ppt(ToggleSlideNumbers),
        ),
    ]
    .spacing(6)
    .align_y(Alignment::Center)
    .width(Length::Fill)
    .wrap()
    .into()
}

fn view_ribbon_slideshow<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let next_mode = if ppt.view_mode == PptViewMode::Grid {
        PptViewMode::Stage
    } else {
        PptViewMode::Grid
    };
    row![
        chip_btn("▶ 从头放映", false, p, Message::Ppt(StartPresentFromFirst)),
        chip_btn("▶ 从当前页放映", ppt.presenting, p, Message::Ppt(TogglePresent)),
        chip_btn(
            if ppt.view_mode == PptViewMode::Grid { "返回画布" } else { "网格总览" },
            ppt.view_mode == PptViewMode::Grid,
            p,
            Message::Ppt(SetViewMode(next_mode)),
        ),
        chip_btn("演讲者备注", ppt.show_notes, p, Message::Ppt(ToggleNotesDrawer)),
        sep(p),
        pill_group(
            row![
                seg_btn("导出 MD", false, p, Message::Ppt(ExportMarkdown)),
                seg_btn("导出 HTML", false, p, Message::Ppt(ExportHtml)),
                seg_btn("定位文件", false, p, Message::Ppt(RevealInFolder)),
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
