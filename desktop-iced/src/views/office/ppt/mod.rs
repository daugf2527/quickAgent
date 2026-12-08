//! Pure Paper embedded in-window PPT Studio (`.pptx`).

mod canvas;

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, Message, PPT_BG_SWATCHES, PPT_FILL_SWATCHES, PPT_FONT_SIZES,
    PPT_INK_SWATCHES, PptAlign, PptInspectorTab, PptLeftTab, PptMessage, PptTemplate,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use canvas::{SlideCanvas, rgb};
use iced::widget::{
    button, canvas as canvas_widget, column, container, row, space, text, text_editor, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

fn chip_btn<'a>(
    label: impl Into<String>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let bg = if active { p.brand_soft } else { p.bg_paper };
    let fg = if active { rgba(p.brand_deep) } else { rgba(p.ink_2) };
    button(
        text(label.into())
            .size(11.0)
            .font(if active { semibold_font() } else { ui_font() })
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([4, 8])
    .style(flat_button(bg, p.bg_tint_hover, rgba(p.ink_1), 7.0.into()))
    .on_press(msg)
    .into()
}

fn paper_editor_style(p: Palette) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style {
    move |_, status| {
        let border_color = match status {
            text_editor::Status::Focused { .. } => rgba(p.brand).scale_alpha(0.70),
            text_editor::Status::Hovered => rgba(p.ink_3).scale_alpha(0.36),
            _ => rgba(p.ink_4).scale_alpha(0.26),
        };
        text_editor::Style {
            background: p.bg_paper.into(),
            border: Border {
                color: border_color,
                width: 1.0,
                radius: 8.0.into(),
            },
            placeholder: rgba(p.ink_4),
            value: rgba(p.ink_1),
            selection: rgba(p.brand).scale_alpha(0.24),
        }
    }
}

fn view_sidebar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let tab_btn = |tab: PptLeftTab, label: &'static str| {
        let active = ppt.left_tab == tab;
        button(
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .width(Length::Fill)
        .padding([5, 6])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Ppt(SelectLeftTab(tab)))
    };

    let tab_bar = row![
        tab_btn(PptLeftTab::Slides, "幻灯片"),
        tab_btn(PptLeftTab::Files, "文档"),
    ]
    .spacing(3);

    let body: Element<'a, Message> = match ppt.left_tab {
        PptLeftTab::Slides => {
            let mut list = column![].spacing(8).width(Length::Fill);
            let slide_count = ppt.deck.slides.len();

            let slide_ops = row![
                chip_btn("+ 新建页", false, p, Message::Ppt(AddSlide)),
                chip_btn("复制", false, p, Message::Ppt(DuplicateSlide)),
                chip_btn("↑", false, p, Message::Ppt(MoveSlideUp)),
                chip_btn("↓", false, p, Message::Ppt(MoveSlideDown)),
            ]
            .spacing(4)
            .align_y(Alignment::Center);

            list = list.push(slide_ops);
            list = list.push(
                row![
                    text(format!("共 {slide_count} 页 · 16:9"))
                        .size(10.5)
                        .color(ink3),
                    space::horizontal(),
                    button(
                        text("删除页")
                            .size(10.5)
                            .shaping(text::Shaping::Advanced)
                            .color(rgba(p.coral)),
                    )
                    .padding([2, 6])
                    .style(flat_button(
                        Color::TRANSPARENT,
                        p.coral_soft,
                        rgba(p.coral),
                        6.0.into(),
                    ))
                    .on_press(Message::Ppt(DeleteSlide)),
                ]
                .align_y(Alignment::Center),
            );

            for (idx, slide) in ppt.deck.slides.iter().enumerate() {
                let active = idx == ppt.current_slide;
                let preview = container(
                    canvas_widget(SlideCanvas {
                        slide,
                        selected: None,
                        editing: None,
                        base_width: ppt.deck.width,
                        interactive: false,
                    })
                    .width(Length::Fixed(186.0))
                    .height(Length::Fixed(105.0)),
                )
                .style(move |_| {
                    flat_surface(Color::WHITE, 6.0.into()).border(Border {
                        color: rgba(p.ink_4).scale_alpha(0.22),
                        width: 1.0,
                        radius: 6.0.into(),
                    })
                });

                let title = truncate_display_units(slide.title(), 16);
                let card = button(
                    column![
                        preview,
                        row![
                            text(format!("{:02}", idx + 1))
                                .size(10.5)
                                .font(mono_font())
                                .color(if active { brand_deep } else { ink3 }),
                            text(title)
                                .size(11.0)
                                .font(if active { semibold_font() } else { ui_font() })
                                .shaping(text::Shaping::Advanced)
                                .color(if active { brand_deep } else { ink2 }),
                        ]
                        .spacing(6)
                        .align_y(Alignment::Center),
                    ]
                    .spacing(5),
                )
                .width(Length::Fill)
                .padding([6, 6])
                .style(move |_, status| {
                    let bg = if active {
                        p.brand_soft
                    } else if matches!(status, button::Status::Hovered) {
                        p.bg_tint_hover
                    } else {
                        p.bg_paper
                    };
                    button::Style {
                        background: Some(bg.into()),
                        text_color: ink1,
                        border: Border {
                            color: if active {
                                brand.scale_alpha(0.75)
                            } else {
                                rgba(p.ink_4).scale_alpha(0.20)
                            },
                            width: if active { 1.4 } else { 1.0 },
                            radius: 9.0.into(),
                        },
                        ..Default::default()
                    }
                })
                .on_press(Message::Ppt(SelectSlide(idx)));

                list = list.push(card);
            }
            paper_scroll(list, p).height(Length::Fill).into()
        }
        PptLeftTab::Files => {
            let filter_input = text_input("筛选工作区 .pptx…", &ppt.filter)
                .size(11.5)
                .padding([5, 8])
                .style(paper_input_style(p))
                .on_input(|v| Message::Ppt(FilterChanged(v)));

            let new_box = container(
                column![
                    text("新建 PPTX 演示稿")
                        .size(11.0)
                        .font(semibold_font())
                        .color(ink2),
                    text_input("decks/q3-review.pptx", &ppt.new_file_path)
                        .size(11.0)
                        .padding([5, 8])
                        .style(paper_input_style(p))
                        .on_input(|v| Message::Ppt(NewPathChanged(v))),
                    row![
                        chip_btn("空白", false, p, Message::Ppt(CreateNew(PptTemplate::Blank))),
                        chip_btn(
                            "复盘",
                            false,
                            p,
                            Message::Ppt(CreateNew(PptTemplate::QuarterlyReview)),
                        ),
                        chip_btn(
                            "发布",
                            false,
                            p,
                            Message::Ppt(CreateNew(PptTemplate::ProductLaunch)),
                        ),
                    ]
                    .spacing(4),
                ]
                .spacing(6),
            )
            .padding([8, 8])
            .width(Length::Fill)
            .style(move |_| {
                flat_surface(p.bg_paper, 9.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.20),
                    width: 1.0,
                    radius: 9.0.into(),
                })
            });

            let q = ppt.filter.trim().to_ascii_lowercase();
            let mut files_col = column![].spacing(4).width(Length::Fill);
            let mut matched = 0usize;
            for f in &ppt.files {
                if !q.is_empty()
                    && !f.name.to_ascii_lowercase().contains(&q)
                    && !f.rel_path.to_ascii_lowercase().contains(&q)
                {
                    continue;
                }
                matched += 1;
                let active = ppt
                    .current_path
                    .as_deref()
                    .is_some_and(|c| c == f.abs_path || c.ends_with(&f.rel_path));
                files_col = files_col.push(
                    button(
                        column![
                            text(truncate_display_units(&f.name, 20))
                                .size(11.5)
                                .font(if active { semibold_font() } else { ui_font() })
                                .shaping(text::Shaping::Advanced)
                                .color(if active { brand_deep } else { ink1 }),
                            text(truncate_display_units(&f.rel_path, 24))
                                .size(10.0)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .spacing(2),
                    )
                    .width(Length::Fill)
                    .padding([6, 8])
                    .style(flat_button(
                        if active { p.brand_soft } else { Color::TRANSPARENT },
                        p.bg_tint_hover,
                        ink1,
                        8.0.into(),
                    ))
                    .on_press(Message::Ppt(OpenFile(f.abs_path.clone()))),
                );
            }
            if matched == 0 {
                files_col = files_col.push(
                    column![
                        text("当前工作区暂无 .pptx 文件")
                            .size(11.0)
                            .color(ink3),
                        chip_btn("载入示例演示稿", false, p, Message::Ppt(LoadDemo)),
                    ]
                    .spacing(6),
                );
            }

            column![
                row![
                    filter_input,
                    chip_btn("刷新", false, p, Message::Ppt(RefreshFiles)),
                ]
                .spacing(4)
                .align_y(Alignment::Center),
                new_box,
                paper_scroll(files_col, p).height(Length::Fill),
            ]
            .spacing(8)
            .height(Length::Fill)
            .into()
        }
    };

    container(
        column![tab_bar, body]
            .spacing(8)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(224.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 10.0,
        right: 10.0,
        bottom: 12.0,
        left: 10.0,
    })
    .style(move |_| {
        flat_surface(p.bg_tint_solid, 0.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.18),
            width: 0.0,
            radius: 0.0.into(),
        })
    })
    .into()
}

fn view_header_and_toolbar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let title_str = truncate_display_units(&ppt.display_title(), 26);
    let slide_badge = format!(
        "{} / {} 页{}",
        ppt.current_slide + 1,
        ppt.deck.slides.len().max(1),
        if ppt.dirty { " · 未保存" } else { "" }
    );

    let top_row = row![
        chip_btn("← 创作台", false, p, Message::Ppt(BackToHub)),
        button(ui_icon(UiIcon::SidebarToggle, 14.0, ink2))
            .padding([5, 7])
            .style(flat_button(
                if ppt.show_left_panel {
                    p.brand_soft
                } else {
                    p.bg_paper
                },
                p.bg_tint_hover,
                ink1,
                7.0.into(),
            ))
            .on_press(Message::Ppt(ToggleLeftPanel)),
        material_studio_icon("ppt", 18.0),
        text(title_str)
            .size(13.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        container(
            text(slide_badge)
                .size(10.5)
                .font(mono_font())
                .wrapping(text::Wrapping::None)
                .color(if ppt.dirty { rgba(p.ochre) } else { ink3 }),
        )
        .padding([3, 7])
        .style(move |_| flat_surface(p.bg_tint_solid, 6.0.into())),
        space::horizontal(),
        chip_btn("撤销", ppt.can_undo(), p, Message::Ppt(Undo)),
        chip_btn("重做", ppt.can_redo(), p, Message::Ppt(Redo)),
        chip_btn("放映", ppt.presenting, p, Message::Ppt(TogglePresent)),
        chip_btn("属性", ppt.show_inspector, p, Message::Ppt(ToggleInspector)),
        chip_btn("定位", false, p, Message::Ppt(RevealInFolder)),
        crate::views::ui::view_studio_download_button(
            ppt.current_path.as_deref(),
            app.active_workspace(),
            app.active_task_id.clone(),
            p,
        ),
        button(
            text(if ppt.saving { "保存中…" } else { "保存" })
                .size(11.5)
                .font(semibold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(Color::WHITE),
        )
        .padding([5, 13])
        .style(flat_button(
            brand,
            rgba(p.brand_deep),
            Color::WHITE,
            8.0.into(),
        ))
        .on_press(Message::Ppt(Save)),
    ]
    .spacing(6)
    .align_y(Alignment::Center);

    let sel = ppt.selected_shape();
    let cur_bold = sel.is_some_and(|s| s.bold);
    let cur_bullets = sel.is_some_and(|s| s.bullets);
    let cur_align = sel.map(|s| s.align).unwrap_or(PptAlign::Left);
    let cur_size = sel.map(|s| s.size.round() as u16).unwrap_or(24);
    let nearest_size = PPT_FONT_SIZES
        .iter()
        .copied()
        .min_by_key(|&v| v.abs_diff(cur_size))
        .unwrap_or(24);

    let size_picker = paper_pick_list(
        PPT_FONT_SIZES,
        Some(nearest_size),
        |v| Message::Ppt(SetFontSize(v as f32)),
        p,
    )
    .text_size(11.0)
    .padding([3, 8])
    .width(Length::Fixed(64.0));

    let toolbar_row = row![
        chip_btn("+ 文本框", false, p, Message::Ppt(AddTextBox)),
        chip_btn("+ 卡片", false, p, Message::Ppt(AddCardBlock)),
        chip_btn("+ 椭圆", false, p, Message::Ppt(AddOvalBadge)),
        text("|").size(11.0).color(rgba(p.ink_4)),
        chip_btn("B 加粗", cur_bold, p, Message::Ppt(ToggleBold)),
        size_picker,
        chip_btn("左", cur_align == PptAlign::Left, p, Message::Ppt(SetAlign(PptAlign::Left))),
        chip_btn("中", cur_align == PptAlign::Center, p, Message::Ppt(SetAlign(PptAlign::Center))),
        chip_btn("右", cur_align == PptAlign::Right, p, Message::Ppt(SetAlign(PptAlign::Right))),
        chip_btn("• 列表", cur_bullets, p, Message::Ppt(ToggleBullets)),
        space::horizontal(),
        chip_btn("75%", ppt.zoom_pct == 75, p, Message::Ppt(SetZoom(75))),
        chip_btn("100%", ppt.zoom_pct == 100, p, Message::Ppt(SetZoom(100))),
        chip_btn("125%", ppt.zoom_pct == 125, p, Message::Ppt(SetZoom(125))),
        chip_btn("备注", ppt.show_notes, p, Message::Ppt(ToggleNotesDrawer)),
    ]
    .spacing(5)
    .align_y(Alignment::Center);

    let mut header_col = column![
        top_row,
        container(toolbar_row)
            .padding([5, 8])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
    ]
    .spacing(7)
    .width(Length::Fill);

    if let Some(err) = ppt.error.as_deref() {
        header_col = header_col.push(
            container(
                text(err)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.coral)),
            )
            .padding([5, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.coral_soft, 8.0.into())),
        );
    } else if let Some(note) = ppt.notice.as_deref() {
        header_col = header_col.push(
            container(
                text(note)
                    .size(11.0)
                    .shaping(text::Shaping::Advanced)
                    .color(rgba(p.brand_deep)),
            )
            .padding([4, 10])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.brand_soft, 8.0.into())),
        );
    }

    container(header_col)
        .padding(Padding {
            top: 10.0,
            right: 14.0,
            bottom: 8.0,
            left: 14.0,
        })
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}

fn view_stage<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let Some(slide) = ppt.active_slide() else {
        return container(text("暂无幻灯片").size(13.0).color(ink3))
            .width(Length::Fill)
            .height(Length::Fill)
            .center_x(Length::Fill)
            .center_y(Length::Fill)
            .into();
    };

    let ratio = (ppt.deck.height / ppt.deck.width.max(1.0)).clamp(0.45, 0.9);
    let base_w = if ppt.show_left_panel && ppt.show_inspector {
        760.0
    } else if ppt.show_left_panel || ppt.show_inspector {
        920.0
    } else {
        1060.0
    };
    let slide_w = (base_w * (ppt.zoom_pct as f32 / 100.0)).clamp(420.0, 1480.0);
    let slide_h = (slide_w * ratio).round();

    let stage_card = container(
        canvas_widget(SlideCanvas {
            slide,
            selected: ppt.selected_shape,
            editing: None,
            base_width: ppt.deck.width,
            interactive: true,
        })
        .width(Length::Fixed(slide_w))
        .height(Length::Fixed(slide_h)),
    )
    .style(move |_| {
        flat_surface(Color::WHITE, 10.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 10.0.into(),
        })
    });

    let nav_strip = row![
        chip_btn("← 上一页", false, p, Message::Ppt(PrevSlide)),
        text(format!(
            "第 {} / {} 页 · 拖拽元素移动，拖动右下绿点缩放，双击或右侧编辑文案",
            ppt.current_slide + 1,
            ppt.deck.slides.len()
        ))
        .size(11.0)
        .shaping(text::Shaping::Advanced)
        .color(ink3),
        chip_btn("下一页 →", false, p, Message::Ppt(NextSlide)),
    ]
    .spacing(10)
    .align_y(Alignment::Center);

    let mut stage_col = column![stage_card, nav_strip]
        .spacing(12)
        .align_x(Alignment::Center)
        .padding(Padding {
            top: 20.0,
            right: 20.0,
            bottom: 20.0,
            left: 20.0,
        })
        .width(Length::Fill);

    if ppt.editing_shape.is_some() {
        let inline_bar = container(
            column![
                row![
                    text("正在编辑选中元素文本")
                        .size(11.5)
                        .font(semibold_font())
                        .color(rgba(p.brand_deep)),
                    space::horizontal(),
                    chip_btn("完成编辑", true, p, Message::Ppt(FinishEditText)),
                ]
                .align_y(Alignment::Center),
                text_editor(&ppt.shape_editor)
                    .size(13.0)
                    .padding(10)
                    .height(Length::Fixed(92.0))
                    .placeholder("输入幻灯片文案（支持换行）…")
                    .style(paper_editor_style(p))
                    .on_action(|a| Message::Ppt(ShapeTextAction(a))),
            ]
            .spacing(6),
        )
        .width(Length::Fixed(slide_w.min(760.0)))
        .padding([10, 12])
        .style(move |_| {
            flat_surface(p.bg_paper, 10.0.into()).border(Border {
                color: rgba(p.brand).scale_alpha(0.55),
                width: 1.2,
                radius: 10.0.into(),
            })
        });
        stage_col = stage_col.push(inline_bar);
    }

    let main_scroll = paper_scroll(stage_col, p)
        .width(Length::Fill)
        .height(Length::Fill);

    let mut wrapper = column![main_scroll]
        .width(Length::Fill)
        .height(Length::Fill);

    if ppt.show_notes {
        let notes_drawer = container(
            column![
                row![
                    text("演讲者备注")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink2),
                    space::horizontal(),
                    chip_btn("收起", false, p, Message::Ppt(ToggleNotesDrawer)),
                ]
                .align_y(Alignment::Center),
                text_editor(&ppt.notes_editor)
                    .size(12.0)
                    .padding(8)
                    .height(Length::Fixed(74.0))
                    .placeholder("输入当前页的演讲者提示与讲解要点…")
                    .style(paper_editor_style(p))
                    .on_action(|a| Message::Ppt(NotesAction(a))),
            ]
            .spacing(6),
        )
        .width(Length::Fill)
        .padding(Padding {
            top: 8.0,
            right: if app.code_chat.open { 14.0 } else { 72.0 },
            bottom: 10.0,
            left: 14.0,
        })
        .style(move |_| {
            flat_surface(p.bg_paper, 0.0.into()).border(Border {
                color: rgba(p.ink_4).scale_alpha(0.22),
                width: 1.0,
                radius: 0.0.into(),
            })
        });
        wrapper = wrapper.push(notes_drawer);
    }

    container(wrapper)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
        .into()
}

fn color_swatch_btn<'a>(
    label: &'static str,
    hex: Option<u32>,
    active: bool,
    p: Palette,
    msg: Message,
) -> Element<'a, Message> {
    let dot = container(space::horizontal())
        .width(Length::Fixed(12.0))
        .height(Length::Fixed(12.0))
        .style(move |_| {
            let bg = hex.map(rgb).unwrap_or(Color::TRANSPARENT);
            flat_surface(bg, 4.0.into()).border(Border {
                color: rgba(p.ink_3).scale_alpha(0.45),
                width: 1.0,
                radius: 4.0.into(),
            })
        });
    button(
        row![
            dot,
            text(label)
                .size(10.5)
                .shaping(text::Shaping::Advanced)
                .color(if active { rgba(p.brand_deep) } else { rgba(p.ink_2) }),
        ]
        .spacing(4)
        .align_y(Alignment::Center),
    )
    .padding([4, 7])
    .style(flat_button(
        if active { p.brand_soft } else { p.bg_tint_solid },
        p.bg_tint_hover,
        rgba(p.ink_1),
        7.0.into(),
    ))
    .on_press(msg)
    .into()
}

fn view_inspector<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);

    let tab_btn = |tab: PptInspectorTab, label: &'static str| {
        let active = ppt.inspector_tab == tab;
        button(
            text(label)
                .size(11.0)
                .font(if active { semibold_font() } else { ui_font() })
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(if active { ink1 } else { ink3 }),
        )
        .width(Length::Fill)
        .padding([5, 6])
        .style(flat_button(
            if active { p.bg_paper } else { Color::TRANSPARENT },
            p.bg_tint_hover,
            ink1,
            7.0.into(),
        ))
        .on_press(Message::Ppt(SelectInspectorTab(tab)))
    };

    let tabs = row![
        tab_btn(PptInspectorTab::Element, "元素属性"),
        tab_btn(PptInspectorTab::Slide, "页面与备注"),
    ]
    .spacing(4);

    let card = |content: Element<'a, Message>| {
        container(content)
            .width(Length::Fill)
            .padding([10, 10])
            .style(move |_| {
                flat_surface(p.bg_paper, 10.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.20),
                    width: 1.0,
                    radius: 10.0.into(),
                })
            })
    };

    let content: Element<'a, Message> = match ppt.inspector_tab {
        PptInspectorTab::Element => {
            if let Some(shape) = ppt.selected_shape() {
                let geom_info = format!(
                    "X {:.0}% · Y {:.0}% · 宽 {:.0}% · 高 {:.0}%",
                    shape.xywh[0] * 100.0,
                    shape.xywh[1] * 100.0,
                    shape.xywh[2] * 100.0,
                    shape.xywh[3] * 100.0,
                );

                let text_card = card(
                    column![
                        row![
                            text(format!("文本内容 · {}", truncate_display_units(&shape.name, 12)))
                                .size(11.5)
                                .font(semibold_font())
                                .color(ink1),
                            space::horizontal(),
                            text(format!("{:.0} pt", shape.size))
                                .size(10.5)
                                .font(mono_font())
                                .color(ink3),
                        ]
                        .align_y(Alignment::Center),
                        text_editor(&ppt.shape_editor)
                            .size(12.0)
                            .padding(8)
                            .height(Length::Fixed(96.0))
                            .placeholder("输入该元素的文字内容…")
                            .style(paper_editor_style(p))
                            .on_action(|a| Message::Ppt(ShapeTextAction(a))),
                    ]
                    .spacing(6)
                    .into(),
                );

                let mut ink_row1 = row![].spacing(4);
                let mut ink_row2 = row![].spacing(4);
                for (idx, &(lbl, hex)) in PPT_INK_SWATCHES.iter().enumerate() {
                    let btn = color_swatch_btn(
                        lbl,
                        Some(hex),
                        shape.fg == hex,
                        p,
                        Message::Ppt(SetTextColor(hex)),
                    );
                    if idx < 3 {
                        ink_row1 = ink_row1.push(btn);
                    } else {
                        ink_row2 = ink_row2.push(btn);
                    }
                }

                let mut fill_row1 = row![].spacing(4);
                let mut fill_row2 = row![].spacing(4);
                for (idx, &(lbl, hex)) in PPT_FILL_SWATCHES.iter().enumerate() {
                    let btn = color_swatch_btn(
                        lbl,
                        hex,
                        shape.fill == hex,
                        p,
                        Message::Ppt(SetFillColor(hex)),
                    );
                    if idx < 3 {
                        fill_row1 = fill_row1.push(btn);
                    } else {
                        fill_row2 = fill_row2.push(btn);
                    }
                }

                let style_card = card(
                    column![
                        text("文字颜色").size(11.0).font(semibold_font()).color(ink2),
                        ink_row1,
                        ink_row2,
                        text("卡片填充").size(11.0).font(semibold_font()).color(ink2),
                        fill_row1,
                        fill_row2,
                    ]
                    .spacing(6)
                    .into(),
                );

                let layout_card = card(
                    column![
                        text("位置与尺寸微调").size(11.0).font(semibold_font()).color(ink2),
                        text(geom_info).size(10.5).font(mono_font()).color(ink3),
                        row![
                            chip_btn("←", false, p, Message::Ppt(NudgeShape { dx: -0.02, dy: 0.0 })),
                            chip_btn("→", false, p, Message::Ppt(NudgeShape { dx: 0.02, dy: 0.0 })),
                            chip_btn("↑", false, p, Message::Ppt(NudgeShape { dx: 0.0, dy: -0.02 })),
                            chip_btn("↓", false, p, Message::Ppt(NudgeShape { dx: 0.0, dy: 0.02 })),
                        ]
                        .spacing(4),
                        row![
                            chip_btn("宽+", false, p, Message::Ppt(ResizeShape { dw: 0.04, dh: 0.0 })),
                            chip_btn("宽-", false, p, Message::Ppt(ResizeShape { dw: -0.04, dh: 0.0 })),
                            chip_btn("高+", false, p, Message::Ppt(ResizeShape { dw: 0.0, dh: 0.04 })),
                            chip_btn("高-", false, p, Message::Ppt(ResizeShape { dw: 0.0, dh: -0.04 })),
                        ]
                        .spacing(4),
                        button(
                            text("删除选中元素")
                                .size(11.0)
                                .shaping(text::Shaping::Advanced)
                                .color(rgba(p.coral)),
                        )
                        .width(Length::Fill)
                        .padding([6, 10])
                        .style(flat_button(
                            p.coral_soft,
                            rgba(p.coral).scale_alpha(0.18),
                            rgba(p.coral),
                            8.0.into(),
                        ))
                        .on_press(Message::Ppt(DeleteSelectedShape)),
                    ]
                    .spacing(7)
                    .into(),
                );

                column![text_card, style_card, layout_card]
                    .spacing(9)
                    .padding(Padding {
                        top: 0.0,
                        right: 0.0,
                        bottom: 68.0,
                        left: 0.0,
                    })
                    .into()
            } else {
                card(
                    column![
                        text("未选中画布元素")
                            .size(12.0)
                            .font(semibold_font())
                            .color(ink1),
                        text("点击 16:9 画布中的标题、卡片或文本框，即可在此编辑文案、配色与位置。")
                            .size(11.0)
                            .shaping(text::Shaping::Advanced)
                            .color(ink3),
                        row![
                            chip_btn("+ 文本框", false, p, Message::Ppt(AddTextBox)),
                            chip_btn("+ 卡片", false, p, Message::Ppt(AddCardBlock)),
                        ]
                        .spacing(6),
                    ]
                    .spacing(8)
                    .into(),
                )
                .into()
            }
        }
        PptInspectorTab::Slide => {
            let cur_bg = ppt.active_slide().map(|s| s.background).unwrap_or(0xffffff);
            let mut bg_row1 = row![].spacing(4);
            let mut bg_row2 = row![].spacing(4);
            for (idx, &(lbl, hex)) in PPT_BG_SWATCHES.iter().enumerate() {
                let btn = color_swatch_btn(
                    lbl,
                    Some(hex),
                    cur_bg == hex,
                    p,
                    Message::Ppt(SetSlideBackground(hex)),
                );
                if idx < 3 {
                    bg_row1 = bg_row1.push(btn);
                } else {
                    bg_row2 = bg_row2.push(btn);
                }
            }

            let bg_card = card(
                column![
                    text("页面背景底色")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    bg_row1,
                    bg_row2,
                ]
                .spacing(6)
                .into(),
            );

            let notes_card = card(
                column![
                    text("演讲者备注")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    text_editor(&ppt.notes_editor)
                        .size(12.0)
                        .padding(8)
                        .height(Length::Fixed(130.0))
                        .placeholder("写下本页讲解思路与关键数据提示…")
                        .style(paper_editor_style(p))
                        .on_action(|a| Message::Ppt(NotesAction(a))),
                ]
                .spacing(6)
                .into(),
            );

            let slide_count = ppt.deck.slides.len();
            let shape_count = ppt.active_slide().map(|s| s.shapes.len()).unwrap_or(0);
            let meta_card = card(
                column![
                    text("演示文稿信息")
                        .size(11.5)
                        .font(semibold_font())
                        .color(ink1),
                    text(format!("页数：第 {} / {slide_count} 页", ppt.current_slide + 1))
                        .size(11.0)
                        .color(ink2),
                    text(format!("本页元素数：{shape_count} 个"))
                        .size(11.0)
                        .color(ink2),
                    text("画幅比例：16:9 宽屏（OOXML 无损保存）")
                        .size(10.5)
                        .color(ink3),
                ]
                .spacing(5)
                .into(),
            );

            column![bg_card, notes_card, meta_card]
                .spacing(9)
                .padding(Padding {
                    top: 0.0,
                    right: 0.0,
                    bottom: 68.0,
                    left: 0.0,
                })
                .into()
        }
    };

    container(
        column![tabs, paper_scroll(content, p).height(Length::Fill)]
            .spacing(8)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fixed(272.0))
    .height(Length::Fill)
    .padding(Padding {
        top: 10.0,
        right: 10.0,
        bottom: 12.0,
        left: 10.0,
    })
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
    .into()
}

fn view_presentation_mode<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let Some(slide) = ppt.active_slide() else {
        return container(text("暂无幻灯片")).into();
    };
    let ratio = (ppt.deck.height / ppt.deck.width.max(1.0)).clamp(0.45, 0.9);
    let w = 1120.0_f32;
    let h = (w * ratio).round();

    let stage = container(
        canvas_widget(SlideCanvas {
            slide,
            selected: None,
            editing: None,
            base_width: ppt.deck.width,
            interactive: false,
        })
        .width(Length::Fixed(w))
        .height(Length::Fixed(h)),
    )
    .style(move |_| {
        flat_surface(Color::WHITE, 12.0.into()).border(Border {
            color: Color::from_rgba8(255, 255, 255, 0.16),
            width: 1.0,
            radius: 12.0.into(),
        })
    });

    let controls = container(
        row![
            chip_btn("← 上一页", false, p, Message::Ppt(PrevSlide)),
            text(format!(
                "演示放映 · 第 {} / {} 页 · {}",
                ppt.current_slide + 1,
                ppt.deck.slides.len(),
                truncate_display_units(slide.title(), 26)
            ))
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(Color::from_rgb8(236, 244, 241)),
            chip_btn("下一页 →", false, p, Message::Ppt(NextSlide)),
            chip_btn("退出演示", true, p, Message::Ppt(TogglePresent)),
        ]
        .spacing(12)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .style(move |_| flat_surface(Color::from_rgba8(18, 28, 25, 0.92), 10.0.into()));

    container(
        column![stage, controls]
            .spacing(16)
            .align_x(Alignment::Center),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .center_x(Length::Fill)
    .center_y(Length::Fill)
    .style(move |_| flat_surface(Color::from_rgb8(11, 17, 15), 0.0.into()))
    .into()
}

pub fn view_ppt_studio<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    if app.active_dock != ActiveDock::Ppt {
        return space::horizontal().into();
    }
    if app.ppt_studio.presenting {
        return view_presentation_mode(app, p);
    }

    let center = column![
        view_header_and_toolbar(app, p),
        view_stage(app, p),
    ]
    .width(Length::Fill)
    .height(Length::Fill);

    let mut body = row![].width(Length::Fill).height(Length::Fill);
    if app.ppt_studio.show_left_panel {
        body = body.push(view_sidebar(app, p));
    }
    body = body.push(center);
    if app.ppt_studio.show_inspector {
        body = body.push(view_inspector(app, p));
    }

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}
