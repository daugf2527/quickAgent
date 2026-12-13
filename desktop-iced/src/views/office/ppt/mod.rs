//! Pure Paper embedded in-window PPT Studio (`.pptx`).

mod canvas;
mod inspector;

use crate::icons::{UiIcon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, Message, PPT_FONT_SIZES, PptAlign, PptLeftTab, PptMessage, PptTemplate,
    PptViewMode,
};
use crate::theme::{Palette, flat_button, flat_surface, paper_scroll, rgba};
use crate::views::ui::{paper_input_style, paper_pick_list, truncate_display_units};
use crate::views::{bold_font, mono_font, semibold_font, ui_font};
use canvas::SlideCanvas;
use iced::widget::{
    button, canvas as canvas_widget, column, container, row, space, text, text_editor, text_input,
};
use iced::{Alignment, Border, Color, Element, Length, Padding};

pub(super) fn chip_btn<'a>(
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

pub(super) fn paper_editor_style(
    p: Palette,
) -> impl Fn(&iced::Theme, text_editor::Status) -> text_editor::Style {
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
    .width(Length::Fixed(222.0))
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

fn view_header_and_toolbar<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);

    let title_str = truncate_display_units(&ppt.display_title(), 22);
    let slide_badge = format!(
        "{} / {} 页{}",
        ppt.current_slide + 1,
        ppt.deck.slides.len().max(1),
        if ppt.dirty { " · 未保存" } else { "" }
    );

    let next_mode = if ppt.view_mode == PptViewMode::Grid {
        PptViewMode::Stage
    } else {
        PptViewMode::Grid
    };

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
        chip_btn("网格", ppt.view_mode == PptViewMode::Grid, p, Message::Ppt(SetViewMode(next_mode))),
        chip_btn("查找", ppt.find_open, p, Message::Ppt(ToggleFindBar)),
        chip_btn("转 MD", false, p, Message::Ppt(ExportMarkdown)),
        chip_btn("HTML", false, p, Message::Ppt(ExportHtml)),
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
    .spacing(5)
    .align_y(Alignment::Center);

    let sel = ppt.selected_shape();
    let cur_bold = sel.is_some_and(|s| s.bold);
    let cur_italic = sel.is_some_and(|s| s.italic);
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
    .padding([3, 7])
    .width(Length::Fixed(58.0));

    let toolbar_row = row![
        chip_btn("+ 文本", false, p, Message::Ppt(AddTextBox)),
        chip_btn("+ 卡片", false, p, Message::Ppt(AddCardBlock)),
        chip_btn("+ 圆角", false, p, Message::Ppt(AddRoundCard)),
        chip_btn("+ 椭圆", false, p, Message::Ppt(AddOvalBadge)),
        chip_btn("+ 箭头", false, p, Message::Ppt(AddArrowBadge)),
        chip_btn("+ 线", false, p, Message::Ppt(AddDividerLine)),
        chip_btn("+ 表格", false, p, Message::Ppt(AddTable)),
        chip_btn("+ 图片", false, p, Message::Ppt(PickInsertImage)),
        text("|").size(11.0).color(rgba(p.ink_4)),
        chip_btn("B", cur_bold, p, Message::Ppt(ToggleBold)),
        chip_btn("I", cur_italic, p, Message::Ppt(ToggleItalic)),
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
    .spacing(4)
    .align_y(Alignment::Center);

    let mut header_col = column![
        top_row,
        container(toolbar_row)
            .padding([5, 8])
            .width(Length::Fill)
            .style(move |_| flat_surface(p.bg_tint_solid, 9.0.into())),
    ]
    .spacing(6)
    .width(Length::Fill);

    if ppt.find_open {
        let hit_badge = if ppt.find_hits.is_empty() {
            "0 处匹配".to_owned()
        } else {
            format!(
                "{} / {} 处",
                ppt.find_active_index.min(ppt.find_hits.len().saturating_sub(1)) + 1,
                ppt.find_hits.len()
            )
        };
        let find_bar = container(
            row![
                text("全稿查找").size(11.0).font(semibold_font()).color(ink2),
                text_input("输入关键词…", &ppt.find_query)
                    .size(11.5)
                    .padding([4, 8])
                    .width(Length::Fixed(165.0))
                    .style(paper_input_style(p))
                    .on_input(|v| Message::Ppt(FindQueryChanged(v)))
                    .on_submit(Message::Ppt(RunFind)),
                text_input("替换为…", &ppt.replace_query)
                    .size(11.5)
                    .padding([4, 8])
                    .width(Length::Fixed(155.0))
                    .style(paper_input_style(p))
                    .on_input(|v| Message::Ppt(ReplaceQueryChanged(v))),
                chip_btn("查找", false, p, Message::Ppt(RunFind)),
                chip_btn("↑", false, p, Message::Ppt(FindStep(-1))),
                chip_btn("↓", false, p, Message::Ppt(FindStep(1))),
                chip_btn("全部替换", true, p, Message::Ppt(ReplaceAll)),
                text(hit_badge).size(10.5).font(mono_font()).color(ink3),
                space::horizontal(),
                chip_btn("关闭", false, p, Message::Ppt(ToggleFindBar)),
            ]
            .spacing(6)
            .align_y(Alignment::Center),
        )
        .padding([5, 9])
        .width(Length::Fill)
        .style(move |_| {
            flat_surface(p.bg_paper, 8.0.into()).border(Border {
                color: rgba(p.brand).scale_alpha(0.30),
                width: 1.0,
                radius: 8.0.into(),
            })
        });
        header_col = header_col.push(find_bar);
    }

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
            top: 9.0,
            right: 12.0,
            bottom: 7.0,
            left: 12.0,
        })
        .width(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}

fn view_grid_sorter<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let mut rows_col = column![
        row![
            text(format!("幻灯片网格总览 · 共 {} 页", ppt.deck.slides.len()))
                .size(13.0)
                .font(bold_font())
                .color(ink1),
            space::horizontal(),
            chip_btn("+ 新建页", false, p, Message::Ppt(AddSlide)),
            chip_btn("返回编辑画布", true, p, Message::Ppt(SetViewMode(PptViewMode::Stage))),
        ]
        .spacing(8)
        .align_y(Alignment::Center),
    ]
    .spacing(14)
    .width(Length::Fill);

    let per_row = 3usize;
    for chunk in ppt.deck.slides.chunks(per_row).enumerate() {
        let (row_idx, slice) = chunk;
        let mut r = row![].spacing(14).width(Length::Fill);
        for (offset, slide) in slice.iter().enumerate() {
            let idx = row_idx * per_row + offset;
            let active = idx == ppt.current_slide;
            let thumb = container(
                canvas_widget(SlideCanvas {
                    slide,
                    selected: None,
                    editing: None,
                    base_width: ppt.deck.width,
                    interactive: false,
                })
                .width(Length::Fixed(248.0))
                .height(Length::Fixed(140.0)),
            )
            .style(move |_| {
                flat_surface(Color::WHITE, 7.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.24),
                    width: 1.0,
                    radius: 7.0.into(),
                })
            });

            let card = button(
                column![
                    thumb,
                    row![
                        text(format!("{:02}", idx + 1))
                            .size(11.0)
                            .font(mono_font())
                            .color(if active { brand_deep } else { ink3 }),
                        text(truncate_display_units(slide.title(), 20))
                            .size(11.5)
                            .font(if active { semibold_font() } else { ui_font() })
                            .shaping(text::Shaping::Advanced)
                            .color(if active { brand_deep } else { ink2 }),
                    ]
                    .spacing(6)
                    .align_y(Alignment::Center),
                ]
                .spacing(6),
            )
            .padding([8, 8])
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
                            brand.scale_alpha(0.80)
                        } else {
                            rgba(p.ink_4).scale_alpha(0.22)
                        },
                        width: if active { 1.5 } else { 1.0 },
                        radius: 10.0.into(),
                    },
                    ..Default::default()
                }
            })
            .on_press(Message::Ppt(SelectSlide(idx)));
            r = r.push(card);
        }
        rows_col = rows_col.push(r);
    }

    container(
        paper_scroll(
            container(rows_col).padding([18, 22]).width(Length::Fill),
            p,
        )
        .width(Length::Fill)
        .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fill)
    .style(move |_| flat_surface(p.bg_tint_solid, 0.0.into()))
    .into()
}

fn view_stage<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    if ppt.view_mode == PptViewMode::Grid {
        return view_grid_sorter(app, p);
    }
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
            "第 {} / {} 页 · 拖拽居中自动吸附参考线，右下绿点缩放，双击或右侧编辑",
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
            top: 18.0,
            right: 18.0,
            bottom: 18.0,
            left: 18.0,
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

fn view_presentation_mode<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    use PptMessage::*;
    let ppt = &app.ppt_studio;
    let Some(slide) = ppt.active_slide() else {
        return container(text("暂无幻灯片")).into();
    };
    let ratio = (ppt.deck.height / ppt.deck.width.max(1.0)).clamp(0.45, 0.9);
    let w = if ppt.present_show_notes { 1020.0_f32 } else { 1120.0_f32 };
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
                "演示放映 · 第 {} / {} 页 · {}  (←/→ 翻页 · N 备注 · Esc 退出)",
                ppt.current_slide + 1,
                ppt.deck.slides.len(),
                truncate_display_units(slide.title(), 22)
            ))
            .size(12.0)
            .font(semibold_font())
            .shaping(text::Shaping::Advanced)
            .color(Color::from_rgb8(236, 244, 241)),
            chip_btn("下一页 →", false, p, Message::Ppt(NextSlide)),
            chip_btn("演讲备注", ppt.present_show_notes, p, Message::Ppt(TogglePresentNotes)),
            chip_btn("退出演示", true, p, Message::Ppt(TogglePresent)),
        ]
        .spacing(10)
        .align_y(Alignment::Center),
    )
    .padding([8, 16])
    .style(move |_| flat_surface(Color::from_rgba8(18, 28, 25, 0.92), 10.0.into()));

    let mut stack_col = column![stage, controls]
        .spacing(14)
        .align_x(Alignment::Center);

    if ppt.present_show_notes {
        let note_text = if slide.notes.trim().is_empty() {
            "（本页暂无演讲者备注）"
        } else {
            slide.notes.trim()
        };
        let notes_bar = container(
            text(format!("演讲者提示：{note_text}"))
                .size(13.0)
                .shaping(text::Shaping::Advanced)
                .color(Color::from_rgb8(216, 232, 226)),
        )
        .width(Length::Fixed(w))
        .padding([10, 16])
        .style(move |_| flat_surface(Color::from_rgba8(22, 36, 32, 0.96), 10.0.into()));
        stack_col = stack_col.push(notes_bar);
    }

    container(stack_col)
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
        body = body.push(inspector::view_inspector(app, p));
    }

    container(body)
        .width(Length::Fill)
        .height(Length::Fill)
        .style(move |_| flat_surface(p.bg_paper, 0.0.into()))
        .into()
}
