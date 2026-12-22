//! Redesigned 3x2 Pure-Paper Office Hub — in-window first, zero Web/browser popouts.

use crate::icons::{DockIcon, UiIcon, dock_icon, material_file_icon, material_studio_icon, ui_icon};
use crate::state::{
    ActiveDock, AppRuntime, DbMessage, DesignMessage, ExcelMessage, MarkdownMessage,
    MedicalMessage, Message, PdfMessage, PptMessage, WordMessage,
};
use crate::theme::{
    Palette, borderless_input, capsule_cut_radius, flat_button, flat_surface, ghost_button,
    leaf_stamp_radius, paper_scroll, rgba,
};
use crate::views::typography::{self as typo, TitleLevel};
use crate::views::ui::truncate_display_units;
use crate::views::{bold_font, leaf_primary_btn, mono_font, semibold_font, ui_font};
use iced::widget::{button, column, container, row, space, text, text_input};
use iced::{Alignment, Border, Color, Element, Length, Padding};

struct HubModuleSpec {
    slot_id: &'static str,
    title: &'static str,
    subtitle: &'static str,
    formats: &'static str,
}

const HUB_MODULES: [HubModuleSpec; 8] = [
    HubModuleSpec {
        slot_id: "word",
        title: "Word 文档",
        subtitle: "A4 连续排版编辑、大纲导航、样式与表格无损处理",
        formats: ".docx",
    },
    HubModuleSpec {
        slot_id: "excel",
        title: "Excel 表格",
        subtitle: "多工作表网格、公式实时求值、排序筛选与无损导出",
        formats: ".xlsx",
    },
    HubModuleSpec {
        slot_id: "ppt",
        title: "PPT 演示文稿",
        subtitle: "16:9 矢量画布排版、演讲备注、全窗放映与无损导出",
        formats: ".pptx",
    },
    HubModuleSpec {
        slot_id: "pdf",
        title: "PDF 阅读与批注",
        subtitle: "高清分页阅读、目录缩略图、矢量批注、检索与合并拆分",
        formats: ".pdf",
    },
    HubModuleSpec {
        slot_id: "markdown",
        title: "Markdown 文档",
        subtitle: "分屏实时预览、标题大纲、代码高亮与表格任务",
        formats: ".md",
    },
    HubModuleSpec {
        slot_id: "database",
        title: "数据库工作台",
        subtitle: "数据表浏览、SQL 查询编辑、结构 DDL 与结果导出",
        formats: ".db / SQL",
    },
    HubModuleSpec {
        slot_id: "design",
        title: "矢量绘图与 UI 设计",
        subtitle: "贝塞尔钢笔与 SVG 矢量、UI 画板对齐、分块位图画笔与 PNG 导出",
        formats: ".svg / .qdesign",
    },
    HubModuleSpec {
        slot_id: "medical",
        title: "医学工作台",
        subtitle: "纯 Rust DICOM 16-bit HU 阅片、多窗位多视口同步、毫米测距/ROI 与隐私脱敏",
        formats: ".dcm / DICOM",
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
        "design" => Message::Design(DesignMessage::Enter(None)),
        "medical" => Message::Medical(MedicalMessage::Enter(None)),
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
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let brand_deep = rgba(p.brand_deep);

    let title_row = row![
        text(spec.title)
            .size(15.5)
            .font(bold_font())
            .wrapping(text::Wrapping::None)
            .shaping(text::Shaping::Advanced)
            .color(ink1),
        text(spec.formats)
            .size(11.5)
            .font(mono_font())
            .wrapping(text::Wrapping::None)
            .color(ink3),
        space::horizontal(),
        text("→")
            .size(13.0)
            .font(semibold_font())
            .color(brand_deep.scale_alpha(0.75)),
    ]
    .spacing(8)
    .align_y(Alignment::Center)
    .width(Length::Fill);

    let desc = text(spec.subtitle)
        .size(12.2)
        .font(ui_font())
        .line_height(1.45)
        .shaping(text::Shaping::Advanced)
        .color(ink2);

    let content = row![
        container(material_studio_icon(spec.slot_id, 28.0))
            .width(Length::Fixed(36.0))
            .height(Length::Fixed(36.0))
            .align_x(Alignment::Center)
            .align_y(Alignment::Center),
        column![title_row, desc]
            .spacing(6)
            .width(Length::Fill),
    ]
    .spacing(12)
    .align_y(Alignment::Start)
    .width(Length::Fill);

    button(content)
        .width(Length::Fill)
        .height(Length::Fixed(92.0))
        .padding(Padding::from([12, 14]))
        .style(move |_, status| {
            let hovered = matches!(status, button::Status::Hovered | button::Status::Pressed);
            button::Style {
                background: Some(
                    if hovered {
                        p.brand_mist
                    } else {
                        Color::TRANSPARENT
                    }
                    .into(),
                ),
                text_color: ink1,
                border: Border {
                    color: Color::TRANSPARENT,
                    width: 0.0,
                    radius: 12.0.into(),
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

    // Strictly 3 cards per row; pad incomplete trailing row so every card keeps exact 1/3 width.
    let mut grid = column![].spacing(14).width(Length::Fill);
    for chunk in HUB_MODULES.chunks(3) {
        let mut r = row![].spacing(14).width(Length::Fill);
        for spec in chunk {
            r = r.push(render_module_card(app, spec, p));
        }
        for _ in chunk.len()..3 {
            r = r.push(container(space::horizontal()).width(Length::Fill));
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
        ("design", "绘图"),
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
            .style(move |_| {
                flat_surface(p.bg_paper, 14.0.into()).border(Border {
                    color: rgba(p.ink_4).scale_alpha(0.24),
                    width: 1.0,
                    radius: 14.0.into(),
                })
            }),
        );
    } else {
        for doc in filtered_docs.iter().take(30) {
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
                            text("打开")
                                .size(11.5)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(brand_deep),
                        )
                        .padding([4, 9])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.brand_soft,
                            brand_deep,
                            7.0.into(),
                        ))
                        .on_press(Message::OpenOfficeInWebEditor {
                            path: doc.path.clone(),
                            slot_id: doc.slot_id.clone(),
                        }),
                        button(
                            text("定位目录")
                                .size(11.5)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([4, 8])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::RevealOfficeFolder(doc.path.clone())),
                        button(
                            text("系统打开")
                                .size(11.5)
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        )
                        .padding([4, 8])
                        .style(flat_button(
                            Color::TRANSPARENT,
                            p.bg_tint_hover,
                            ink1,
                            7.0.into(),
                        ))
                        .on_press(Message::OpenOfficePath(doc.path.clone())),
                    ]
                    .spacing(4)
                    .align_y(Alignment::Center),
                )
                .padding(Padding::from([8, 8])),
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
