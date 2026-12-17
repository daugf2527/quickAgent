use crate::icons::{UiIcon, material_file_icon, ui_icon};
use crate::kernel::{FileOpenKind, classify_file_open_kind, resolve_preview_image_path, workspace_basename};
use crate::state::{LightboxItem, Message, PermissionTarget, SideTranscriptAction};
use crate::theme::{Palette, flat_surface, paper_scroll_x, rgba};
use crate::views::semibold_font;
use iced::widget::{button, column, container, image, row, space, stack, svg, text};
use iced::{Alignment, Background, Border, Color, ContentFit, Element, Length, Padding};

use super::composer::{composer_tip, scope_composer_links};
use super::{truncate_single_line, view_copied_file_link};

pub(super) fn view_composer_attachments<'a>(
    attachments: &[String],
    workspace: &str,
    ring_border: Color,
    target: PermissionTarget,
    task_id: Option<&str>,
    p: Palette,
) -> (Element<'a, Message>, Element<'a, Message>) {
    let ws_ref = (!workspace.is_empty()).then_some(workspace);
    let ink1 = rgba(p.ink_1);
    let ink2 = rgba(p.ink_2);
    let ink3 = rgba(p.ink_3);
    let coral = rgba(p.coral);

    let remove_attachment = |index| match target {
        PermissionTarget::Main => Message::RemoveAttachment(index),
        PermissionTarget::CodeChat => Message::CodeChatRemoveAttachment(index),
    };

    let img_gallery: Vec<LightboxItem> = attachments
        .iter()
        .filter_map(|path| {
            if matches!(classify_file_open_kind(path), FileOpenKind::Image { .. }) {
                resolve_preview_image_path(ws_ref, path).map(|abs| LightboxItem {
                    title: workspace_basename(path),
                    subtitle: "输入框附件图片".into(),
                    path: abs,
                    task_id: None,
                })
            } else {
                None
            }
        })
        .collect();

    let mut arow = row![].spacing(8).align_y(Alignment::Center);
    for (idx, path) in attachments.iter().enumerate() {
        if let Some(chip) = view_copied_file_link(path, Some(remove_attachment(idx)), p) {
            arow = arow.push(scope_composer_links(chip, target, task_id));
            continue;
        }
        let name = workspace_basename(path);
        let card: Element<'a, Message> = match classify_file_open_kind(path) {
            FileOpenKind::Image { is_svg } => {
                let abs = resolve_preview_image_path(ws_ref, path);
                let thumb: Element<'a, Message> = match &abs {
                    Some(pbuf) if is_svg => svg(svg::Handle::from_path(pbuf))
                        .width(Length::Fixed(50.0))
                        .height(Length::Fixed(50.0))
                        .content_fit(ContentFit::Contain)
                        .into(),
                    Some(pbuf) => image(image::Handle::from_path(pbuf))
                        .width(Length::Fixed(54.0))
                        .height(Length::Fixed(54.0))
                        .content_fit(ContentFit::Contain)
                        .into(),
                    None => material_file_icon(path, 26.0),
                };
                let lb_idx = abs
                    .as_ref()
                    .and_then(|pbuf| img_gallery.iter().position(|g| &g.path == pbuf))
                    .unwrap_or(0);

                let mut thumb_btn = button(
                    container(thumb)
                        .width(Length::Fixed(58.0))
                        .height(Length::Fixed(58.0))
                        .align_x(Alignment::Center)
                        .align_y(Alignment::Center),
                )
                .padding(0)
                .style(move |_theme, status| {
                    let bg = match status {
                        button::Status::Hovered | button::Status::Pressed => p.bg_tint_hover,
                        _ => p.bg_paper,
                    };
                    button::Style {
                        background: Some(Background::Color(bg)),
                        text_color: ink1,
                        border: Border {
                            color: ring_border,
                            width: 1.0,
                            radius: 10.0.into(),
                        },
                        ..button::Style::default()
                    }
                });
                if !img_gallery.is_empty() {
                    thumb_btn = thumb_btn.on_press(Message::OpenLightbox {
                        items: img_gallery.clone(),
                        index: lb_idx,
                    });
                }

                let close_btn = container(
                    button(
                        container(ui_icon(UiIcon::Close, 9.5, ink2))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .padding(0)
                    .style(move |_theme, status| {
                        let (bg, fg) = match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                (coral, Color::WHITE)
                            }
                            _ => (p.bg_paper, ink2),
                        };
                        button::Style {
                            background: Some(Background::Color(bg)),
                            text_color: fg,
                            border: Border {
                                color: ring_border,
                                width: 1.0,
                                radius: 999.0.into(),
                            },
                            ..button::Style::default()
                        }
                    })
                    .on_press(remove_attachment(idx)),
                )
                .width(Length::Fixed(64.0))
                .height(Length::Fixed(64.0))
                .align_x(Alignment::End)
                .align_y(Alignment::Start);

                let thumb_btn: Element<'a, Message> = match abs {
                    Some(path) => crate::views::ui::image_menu::target(thumb_btn, crate::kernel::DownloadAssetSource::LocalFile {
                        path, suggested_name: Some(name.clone()),
                    }),
                    None => thumb_btn.into(),
                };
                let tile = stack![
                    container(composer_tip(thumb_btn, format!("点击放大查看 · {name}"), p))
                        .padding(Padding {
                            top: 5.0,
                            right: 5.0,
                            ..Padding::ZERO
                        }),
                    close_btn,
                ];
                tile.into()
            }
            _ => {
                let type_label = attachment_type_label(path);
                let short_name = truncate_single_line(&name, 22);
                let open_btn = button(
                    row![
                        material_file_icon(path, 28.0),
                        column![
                            text(short_name)
                                .size(12.0)
                                .font(semibold_font())
                                .wrapping(text::Wrapping::None)
                                .shaping(text::Shaping::Advanced)
                                .color(ink1),
                            text(type_label)
                                .size(10.5)
                                .shaping(text::Shaping::Advanced)
                                .color(ink3),
                        ]
                        .spacing(2),
                    ]
                    .spacing(9)
                    .align_y(Alignment::Center),
                )
                .height(Length::Fixed(58.0))
                .padding([6, 12])
                .style(move |_theme, status| {
                    let bg = match status {
                        button::Status::Hovered | button::Status::Pressed => p.bg_tint_hover,
                        _ => p.bg_paper,
                    };
                    button::Style {
                        background: Some(Background::Color(bg)),
                        text_color: ink1,
                        border: Border {
                            color: ring_border,
                            width: 1.0,
                            radius: 10.0.into(),
                        },
                        ..button::Style::default()
                    }
                })
                .on_press(match (target, task_id) {
                    (PermissionTarget::CodeChat, Some(task_id)) => Message::SideTranscript(
                        task_id.to_owned(), SideTranscriptAction::OpenLink(path.clone(), true),
                    ),
                    _ => Message::PreviewFileAt { path: path.clone(), lines: None },
                });

                let remove_overlay = container(
                    button(
                        container(ui_icon(UiIcon::Close, 9.5, ink2))
                            .width(Length::Fill)
                            .height(Length::Fill)
                            .align_x(Alignment::Center)
                            .align_y(Alignment::Center),
                    )
                    .width(Length::Fixed(18.0))
                    .height(Length::Fixed(18.0))
                    .padding(0)
                    .style(move |_theme, status| {
                        let (bg, fg) = match status {
                            button::Status::Hovered | button::Status::Pressed => {
                                (coral, Color::WHITE)
                            }
                            _ => (p.bg_paper, ink2),
                        };
                        button::Style {
                            background: Some(Background::Color(bg)),
                            text_color: fg,
                            border: Border {
                                color: ring_border,
                                width: 1.0,
                                radius: 999.0.into(),
                            },
                            ..button::Style::default()
                        }
                    })
                    .on_press(remove_attachment(idx)),
                )
                .width(Length::Fill)
                .height(Length::Fill)
                .align_x(Alignment::End)
                .align_y(Alignment::Start);

                let file_card = stack![
                    container(composer_tip(open_btn, format!("点击预览/打开 · {name}"), p))
                        .padding(Padding {
                            top: 5.0,
                            right: 5.0,
                            ..Padding::ZERO
                        }),
                    remove_overlay,
                ];
                file_card.into()
            }
        };
        arow = arow.push(card);
    }

    let strip = paper_scroll_x(
        arow.padding(Padding {
            bottom: 4.0,
            ..Padding::ZERO
        }),
        p,
    );
    let divider = container(space())
        .width(Length::Fill)
        .height(Length::Fixed(1.0))
        .style(move |_| flat_surface(ring_border, 0.0.into()));
    (strip.into(), divider.into())
}

pub(super) fn attachment_type_label(path: &str) -> String {
    let clean = path.split('#').next().unwrap_or(path);
    let ext = clean
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "pptx" | "ppt" | "odp" => "PowerPoint".into(),
        "xlsx" | "xls" | "ods" | "csv" => "Excel".into(),
        "docx" | "doc" | "odt" | "rtf" => "Word".into(),
        "pdf" => "PDF 文档".into(),
        "db" | "sqlite" | "sqlite3" => "SQLite".into(),
        "md" | "mdx" => "Markdown".into(),
        "rs" => "Rust".into(),
        "ts" | "tsx" => "TypeScript".into(),
        "js" | "jsx" | "mjs" | "cjs" => "JavaScript".into(),
        "py" => "Python".into(),
        "go" => "Go".into(),
        "json" => "JSON".into(),
        "yaml" | "yml" => "YAML".into(),
        "toml" => "TOML".into(),
        "html" | "htm" => "HTML".into(),
        "css" | "scss" => "CSS".into(),
        "sql" => "SQL".into(),
        "zip" | "tar" | "gz" | "7z" | "rar" => "压缩包".into(),
        "" => "文件".into(),
        other => other.to_ascii_uppercase(),
    }
}
