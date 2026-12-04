//! Redesigned 3x2 Pure-Paper Office Hub — in-window first, zero Web/browser popouts.

use crate::icons::{DockIcon, UiIcon, dock_icon, material_file_icon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, DbMessage, ExcelMessage, MarkdownMessage, Message, PdfMessage,
    PptMessage, WordMessage,
};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, ghost_button,
    leaf_stamp_radius, paper_scroll, rgba,
};
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::ui::truncate_display_units;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, ui_font};
use crate::widgets::leaf_dot;
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Element, Length, Padding};

struct HubModuleSpec {
    slot_id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    formats: &'static str,
    embedded_ready: bool,
    status_tag: &'static str,
}

const HUB_MODULES: [HubModuleSpec; 6] = [
    HubModuleSpec {
        slot_id: "word",
        title: "Word 文档",
        subtitle: "本窗口 A4 排版编辑、标题大纲、样式与无损表格处理",
        formats: ".docx",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
    HubModuleSpec {
        slot_id: "excel",
        title: "Excel 表格",
        subtitle: "本窗口多工作表网格、公式实时求值、排序筛选与无损导出",
        formats: ".xlsx",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
    HubModuleSpec {
        slot_id: "ppt",
        title: "PPT 演示文稿",
        subtitle: "本窗口 16:9 幻灯片画布、元素排版、演示放映与无损导出",
        formats: ".pptx",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
    HubModuleSpec {
        slot_id: "pdf",
        title: "PDF 阅读与批注",
        subtitle: "本窗口高清分页阅读、目录缩略图、矢量批注、检索与合并拆分",
        formats: ".pdf",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
    HubModuleSpec {
        slot_id: "markdown",
        title: "Markdown 文档",
        subtitle: "本窗口分屏编辑、实时渲染、大纲与表格任务",
        formats: ".md / .markdown",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
    HubModuleSpec {
        slot_id: "database",
        title: "数据库工作台",
        subtitle: "本窗口浏览数据表、SQL 编辑器、结构 DDL 与导出",
        formats: ".db / SQL",
        embedded_ready: true,
        status_tag: "本窗口内置",
    },
];

fn module_press_message(app: &AppRuntime, slot_id: &str) -> Message {
    match slot_id {
        "database" => Message::Db(DbMessage::Enter(None)),
        "markdown" => Message::Markdown(MarkdownMessage::Enter(None)),
        "word" => Message::Word(WordMessage::Enter(None)),
        "excel" => Message::Excel(ExcelMessage::Enter(None)),
        "pdf" => Message::Pdf(PdfMessage::Enter(None)),
        "ppt" => Message::Ppt(PptMessage::Enter(None)),
        other => {
            if let Some(card) = app
                .studio_catalog
                .iter()
                .find(|c| c.slot_id == other && c.ready)
                && let Some(owner) = card.owner.clone()
                && let Some(native_page) = card.native_page.clone()
            {
                return Message::OpenPluginNativeUi {
                    owner,
                    page: native_page,
                    file: None,
                };
            }
            Message::OpenOfficeInWebEditor {
                path: String::new(),
                slot_id: other.to_owned(),
            }
        }
    }
}

fn render_module_card<'a>(
    app: &'a AppRuntime,
    spec: &'static HubModuleSpec,
    p: Palette,
) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let catalog_ready = spec.embedded_ready
        || app
            .studio_catalog
            .iter()
            .any(|c| c.slot_id == spec.slot_id && c.ready);

    let badge_fg = if spec.embedded_ready {
        brand_deep
    } else if catalog_ready {
        rgba(p.ink_2)
    } else {
        ink3
    };
    let badge_bg = if spec.embedded_ready {
        p.brand_soft
    } else {
        p.bg_tint_solid
    };

    let top = row![
        container(material_studio_icon(spec.slot_id, 28.0))
            .width(Length::Fixed(42.0))
            .height(Length::Fixed(42.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_solid, leaf_stamp_radius())),
        column![
            text(spec.title)
                .size(15.0)
                .font(bold_font())
                .wrapping(text::Wrapping::None)
                .shaping(text::Shaping::Advanced)
                .color(ink1),
            container(
                text(spec.formats)
                    .size(10.5)
                    .font(mono_font())
                    .wrapping(text::Wrapping::None)
                    .color(if spec.embedded_ready { brand_deep } else { ink3 }),
            )
            .padding([1, 7])
            .style(move |_| flat_surface(
                if spec.embedded_ready { p.brand_soft } else { p.bg_tint_solid },
                999.0.into(),
            )),
        ]
        .spacing(4)
        .width(Length::Fill),
        container(
            row![
                leaf_dot(6.0, if spec.embedded_ready { brand } else if catalog_ready { rgba(p.ochre) } else { rgba(p.ink_4) }),
                text(spec.status_tag)
                    .size(10.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(badge_fg),
            ]
            .spacing(5)
            .align_y(Alignment::Center),
        )
        .padding([3, 8])
        .style(move |_| flat_surface(badge_bg, 999.0.into())),
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let desc = text(spec.subtitle)
        .size(12.2)
        .font(ui_font())
        .shaping(text::Shaping::Advanced)
        .color(ink3);

    let cta_label = if spec.embedded_ready {
        "进入本窗口工作台 →"
    } else {
        "打开工作台 →"
    };
    let footer = row![
        space::horizontal(),
        text(cta_label)
            .size(11.5)
            .font(semibold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(if spec.embedded_ready { brand_deep } else { rgba(p.ink_2) }),
    ]
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let border_rest = rgba(p.ink_4).scale_alpha(0.24);
    let border_hover = brand.scale_alpha(0.65);

    button(
        column![top, desc, space::vertical(), footer]
            .spacing(10)
            .width(Length::Fill)
            .height(Length::Fill),
    )
    .width(Length::Fill)
    .height(Length::Fixed(138.0))
    .padding(Padding::from([16, 18]))
    .style(move |_, status| {
        let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
        button::Style {
            background: Some(
                if hovered {
                    if spec.embedded_ready {
                        p.brand_mist
                    } else {
                        p.bg_tint_solid
                    }
                } else {
                    p.bg_paper
                }
                .into(),
            ),
            text_color: ink1,
            border: Border {
                color: if hovered { border_hover } else { border_rest },
                width: 1.0,
                radius: 16.0.into(),
            },
            ..button::Style::default()
        }
    })
    .on_press(module_press_message(app, spec.slot_id))
    .into()
}

pub fn view_office_hub<'a>(app: &'a AppRuntime, p: Palette) -> Element<'a, Message> {
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand = rgba(p.brand);
    let brand_deep = rgba(p.brand_deep);

    let top_header = container(
        row![
            dock_icon(DockIcon::Office, 19.0, brand),
            typo::title("Office 创作台", TitleLevel::H3, p),
            typo::caption("本窗口一站式文档与数据工作台 · 直接打开本地与工作区文档", p),
            space::horizontal(),
            button(
                text("+ 打开本地文档")
                    .size(11.5)
                    .font(semibold_font())
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(brand_deep),
            )
            .padding([6, 13])
            .style(flat_button(
                p.brand_soft,
                p.bg_tint_hover,
                brand_deep,
                capsule_cut_radius(),
            ))
            .on_press(Message::PickLocalOfficeFile),
            leaf_primary_btn("刷新文档", p, Message::LoadOfficeRecents),
        ]
        .spacing(10)
        .align_y(Alignment::Center)
        .width(Length::Fill),
    )
    .height(Length::Fixed(54.0))
    .width(Length::Fill)
    .padding(Padding::from([0, 22]))
    .align_y(Alignment::Center);

    // Strictly 3 cards per row (3x2 grid) for crisp, balanced visual rhythm.
    let mut grid = column![].spacing(14).width(Length::Fill);
    for chunk in HUB_MODULES.chunks(3) {
        let mut r = row![].spacing(14).width(Length::Fill);
        for spec in chunk {
            r = r.push(render_module_card(app, spec, p));
        }
        grid = grid.push(r);
    }

    // Filter pills + search bar for workspace recent documents
    let active_filter = app.office_filter.as_str();
    let needle = app.office_search.trim().to_lowercase();
    let filtered_docs: Vec<_> = app
        .office_recents
        .iter()
        .filter(|doc| {
            let slot_match = active_filter.is_empty()
                || active_filter == "all"
                || doc.slot_id == active_filter;
            let text_match = needle.is_empty()
                || doc.name.to_lowercase().contains(&needle)
                || doc.path.to_lowercase().contains(&needle);
            slot_match && text_match
        })
        .collect();

    let mut filter_pills = row![].spacing(5).align_y(Alignment::Center);
    for (key, label) in [
        ("all", "全部"),
        ("word", "Word"),
        ("excel", "Excel"),
        ("ppt", "PPT"),
        ("pdf", "PDF"),
        ("markdown", "Markdown"),
        ("database", "数据库"),
    ] {
        let is_cur = (active_filter.is_empty() && key == "all") || active_filter == key;
        filter_pills = filter_pills.push(
            button(
                text(label)
                    .size(11.0)
                    .font(if is_cur { semibold_font() } else { ui_font() })
                    .wrapping(text::Wrapping::None)
                    .shaping(text::Shaping::Advanced)
                    .color(if is_cur { brand_deep } else { ink2 }),
            )
            .padding([4, 10])
            .style(flat_button(
                if is_cur { p.brand_soft } else { p.bg_tint_solid },
                p.bg_tint_hover,
                if is_cur { brand_deep } else { ink1 },
                999.0.into(),
            ))
            .on_press(Message::SetOfficeFilter(key.to_owned())),
        );
    }

    let search_box = container(
        row![
            ui_icon(UiIcon::Search, 13.0, ink3),
            text_input("筛选文件名或路径…", &app.office_search)
                .style(borderless_input(p))
                .size(12.0)
                .padding([4, 2])
                .width(Length::Fixed(190.0))
                .on_input(Message::SetOfficeSearch),
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([2, 10])
    .style(move |_| {
        flat_surface(p.bg_paper, 999.0.into()).border(Border {
            color: rgba(p.ink_4).scale_alpha(0.28),
            width: 1.0,
            radius: 999.0.into(),
        })
    });

    let recents_header = row![
        typo::title(
            format!("工作区最近文档 ({})", filtered_docs.len()),
            TitleLevel::H4,
            p,
        ),
        filter_pills,
        space::horizontal(),
        search_box,
    ]
    .spacing(12)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let mut recents_col = column![recents_header].spacing(10).width(Length::Fill);

    if filtered_docs.is_empty() {
        let empty_msg = if app.office_recents.is_empty() {
            "当前工作区暂未扫描到 Office / Markdown / SQLite 文档"
        } else {
            "没有匹配当前筛选条件的文档"
        };
        recents_col = recents_col.push(
            container(
                column![
                    ui_icon(UiIcon::Doc, 24.0, ink3),
                    typo::secondary(empty_msg, p),
                ]
                .spacing(8)
                .align_x(Alignment::Center),
            )
            .padding(36)
            .width(Length::Fill)
            .align_x(Alignment::Center)
            .style(move |_| flat_surface(p.bg_tint_panel, 16.0.into())),
        );
    } else {
        for doc in filtered_docs.iter().take(30) {
            let is_embedded = matches!(
                doc.slot_id.as_str(),
                "word" | "excel" | "ppt" | "pdf" | "markdown" | "database"
            );
            let open_label = if is_embedded { "本窗口打开" } else { "打开" };
            recents_col = recents_col.push(
                container(
                    row![
                        button(
                            row![
                                container(if !doc.slot_id.is_empty() {
                                    material_studio_icon(&doc.slot_id, 22.0)
                                } else {
                                    material_file_icon(&doc.name, 20.0)
                                })
                                .width(Length::Fixed(34.0))
                                .height(Length::Fixed(34.0))
                                .align_x(Alignment::Center)
                                .align_y(Alignment::Center)
                                .style(move |_| flat_surface(p.bg_paper, leaf_stamp_radius())),
                                column![
                                    container(
                                        text(truncate_display_units(&doc.name, 56))
                                            .size(13.0)
                                            .font(semibold_font())
                                            .wrapping(text::Wrapping::None)
                                            .shaping(text::Shaping::Advanced)
                                            .color(ink1),
                                    )
                                    .width(Length::Fill)
                                    .clip(true),
                                    container(
                                        text(truncate_display_units(&doc.path, 90))
                                            .size(11.0)
                                            .font(mono_font())
                                            .wrapping(text::Wrapping::None)
                                            .color(ink3),
                                    )
                                    .width(Length::Fill)
                                    .clip(true),
                                ]
                                .spacing(2)
                                .width(Length::Fill),
                            ]
                            .spacing(10)
                            .align_y(Alignment::Center),
                        )
                        .width(Length::Fill)
                        .padding(0)
                        .style(ghost_button(ink1, brand_deep))
                        .on_press(Message::OpenOfficeInWebEditor {
                            path: doc.path.clone(),
                            slot_id: doc.slot_id.clone(),
                        }),
                        button(
                            text(open_label)
                                .size(11.0)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(if is_embedded { p.brand_ink } else { brand_deep }),
                        )
                        .padding([5, 11])
                        .style(flat_button(
                            if is_embedded { brand } else { p.brand_soft },
                            if is_embedded { brand_deep } else { p.bg_tint_hover },
                            if is_embedded { p.brand_ink } else { brand_deep },
                            8.0.into(),
                        ))
                        .on_press(Message::OpenOfficeInWebEditor {
                            path: doc.path.clone(),
                            slot_id: doc.slot_id.clone(),
                        }),
                        button(
                            text("定位目录")
                                .size(11.0)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([5, 10])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::RevealOfficeFolder(doc.path.clone())),
                        button(
                            text("系统打开")
                                .size(11.0)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink2),
                        )
                        .padding([5, 10])
                        .style(flat_button(p.bg_paper, p.bg_tint_hover, ink1, 8.0.into()))
                        .on_press(Message::OpenOfficePath(doc.path.clone())),
                    ]
                    .spacing(8)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([10, 14]))
                .style(move |_| {
                    flat_surface(p.bg_tint_solid, 13.0.into()).border(Border {
                        color: rgba(p.ink_4).scale_alpha(0.16),
                        width: 1.0,
                        radius: 13.0.into(),
                    })
                }),
            );
        }
    }

    let _ = ActiveDock::Office;
    column![
        top_header,
        paper_scroll(
            column![grid, recents_col]
                .spacing(20)
                .padding(Padding {
                    top: 6.0,
                    right: 22.0,
                    bottom: 24.0,
                    left: 22.0,
                })
                .width(Length::Fill),
            p,
        )
        .height(Length::Fill),
    ]
    .width(Length::Fill)
    .height(Length::Fill)
    .into()
}
