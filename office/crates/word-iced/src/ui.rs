use crate::{
    Msg, Tab, Word,
    model::{Block, Selection},
};
use iced::advanced::widget::{
    Id, Operation,
    operation::{Scrollable, scrollable::scroll_to as scroll_operation},
};
use iced::widget::operation::{AbsoluteOffset, scroll_to};
use iced::widget::scrollable::{Direction, Scrollbar};
use iced::widget::{
    Column, Space, button, column, container, row, stack, text, text_editor, text_input,
};
use iced::{
    Alignment, Border, Color, Element, Font, Length, Padding, Rectangle, Shadow, Task, Vector,
    alignment,
};
use quickagent_iced_sdk::theme::{self, Palette};

const FLOW: &str = "word:document";
const LEFT: f32 = 238.;
const RIGHT: f32 = 292.;
const PAPER: f32 = 674.;
const A4_RATIO: f32 = 297. / 210.;

fn anchor(s: &Selection) -> Id {
    Id::from(match s.cell {
        Some((row, col)) => format!("word:cell:{}:{row}:{col}", s.id),
        None => format!("word:block:{}", s.id),
    })
}

struct Measure {
    target: Id,
    viewport: Option<(Rectangle, Rectangle)>,
    found: Option<Rectangle>,
}

impl Operation<Msg> for Measure {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Msg>)) {
        visit(self);
    }
    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        _: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::from(FLOW)) {
            self.viewport = Some((bounds, content));
        }
    }
    fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
        if id == Some(&self.target) {
            self.found = Some(bounds);
        }
    }
}

struct Reveal(Measure);

impl Operation<Msg> for Reveal {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<Msg>)) {
        // Measure and scroll in one operation, including in the headless runner.
        visit(&mut self.0);
        if let (Some((view, content)), Some(item)) = (self.0.viewport, self.0.found) {
            visit(&mut scroll_operation(
                Id::from(FLOW),
                AbsoluteOffset {
                    x: Some((item.x - content.x - (view.width - item.width).max(0.) * 0.5).max(0.)),
                    y: Some((item.y - content.y - view.height * 0.20).max(0.)),
                },
            ));
        }
    }
}

pub fn reveal(s: &Selection) -> Task<Msg> {
    iced_runtime::task::widget(Reveal(Measure {
        target: anchor(s),
        viewport: None,
        found: None,
    }))
}

pub fn scroll_top() -> Task<Msg> {
    scroll_to(FLOW, AbsoluteOffset { x: 0., y: 0. })
}

fn label<'a>(
    s: impl iced::widget::text::IntoFragment<'a>,
    size: f32,
    color: Color,
) -> iced::widget::Text<'a> {
    text(s)
        .size(size)
        .color(color)
        .shaping(text::Shaping::Advanced)
}

fn short(s: &str, limit: usize) -> String {
    let mut it = s.chars();
    let mut head: String = it.by_ref().take(limit).collect();
    if it.next().is_some() {
        head.push('…');
    }
    head
}

#[derive(Clone, Copy)]
enum ButtonKind {
    Normal,
    Selected,
    Primary,
    Danger,
}

fn control<'a>(
    s: impl iced::widget::text::IntoFragment<'a>,
    msg: Option<Msg>,
    k: ButtonKind,
    p: Palette,
) -> button::Button<'a, Msg> {
    button(text(s).size(13.).shaping(text::Shaping::Advanced))
        .padding([7, 10])
        .on_press_maybe(msg)
        .style(move |_, status| {
            let enabled = !matches!(status, button::Status::Disabled);
            let hover = matches!(status, button::Status::Hovered | button::Status::Pressed);
            let (bg, fg, line) = match k {
                ButtonKind::Primary if enabled => (
                    if p.is_dark {
                        if hover { p.brand_deep } else { p.brand }
                    } else if hover {
                        Color::from_rgb8(20, 91, 65)
                    } else {
                        p.brand_deep
                    },
                    if p.is_dark { p.bg_canvas } else { Color::WHITE },
                    Color::TRANSPARENT,
                ),
                ButtonKind::Danger if enabled => (
                    p.coral_soft,
                    if p.is_dark {
                        p.coral
                    } else {
                        Color::from_rgb8(146, 44, 42)
                    },
                    p.coral_soft,
                ),
                ButtonKind::Selected => (p.brand_soft, p.brand_deep, p.brand_soft),
                _ => (
                    if hover { p.bg_hover } else { p.bg_card },
                    if enabled { p.ink_1 } else { p.ink_2 },
                    p.border,
                ),
            };
            button::Style {
                background: Some(bg.into()),
                text_color: fg,
                border: Border {
                    color: line,
                    width: 1.,
                    radius: 5.0.into(),
                },
                ..button::Style::default()
            }
        })
}

fn input<'a>(
    prompt: &str,
    value: &str,
    on_input: impl Fn(String) -> Msg + 'a,
    p: Palette,
) -> text_input::TextInput<'a, Msg> {
    text_input(prompt, value)
        .on_input(on_input)
        .size(13.)
        .padding([8, 10])
        .style(move |theme, status| {
            let mut style = theme::studio_input_style(p)(theme, status);
            style.placeholder = p.ink_2;
            style
        })
}

impl Word {
    pub fn view_ui(&self) -> Element<'_, Msg> {
        let mut p = self.tone.palette();
        if p.is_dark {
            p.border = Color::from_rgb8(70, 83, 77);
            p.border_strong = Color::from_rgb8(111, 128, 119);
        }
        container(
            column![
                self.toolbar(p),
                theme::divider_h(p),
                row![
                    self.navigation(p),
                    theme::divider_v(p),
                    self.canvas(p),
                    theme::divider_v(p),
                    self.inspector(p)
                ]
                .height(Length::Fill),
                theme::divider_h(p),
                self.status_bar(p),
            ]
            .height(Length::Fill),
        )
        .style(move |_| theme::flat_surface(p.bg_canvas, 0.))
        .into()
    }

    fn toolbar(&self, p: Palette) -> Element<'_, Msg> {
        let mark = container(label("W", 20., Color::WHITE).font(theme::bold_font()))
            .center(36.)
            .style(move |_| {
                theme::flat_surface(
                    if p.is_dark {
                        Color::from_rgb8(38, 119, 92)
                    } else {
                        p.brand_deep
                    },
                    7.,
                )
            });
        let name = column![
            label(short(self.title(), 33), 19., p.ink_1).font(theme::bold_font()),
            label("WORD STUDIO", 10., p.ink_2).font(theme::semibold_font())
        ]
        .spacing(2);
        let toolbar = row![
            mark,
            name,
            Space::new().width(Length::Fill),
            control(
                "Open",
                self.workspace.is_some().then_some(Msg::Tab(Tab::Files)),
                if self.tab == Tab::Files {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Normal
                },
                p
            ),
            control(
                "+ New",
                (self.workspace.is_some() && !self.busy).then_some(Msg::NewPanel),
                ButtonKind::Normal,
                p
            ),
            control(
                "Find / Replace",
                Some(Msg::FindPanel),
                if self.find_open {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Normal
                },
                p
            ),
            Space::new().width(5.),
            control(
                "−",
                (self.zoom > 80).then_some(Msg::Zoom(-10)),
                ButtonKind::Normal,
                p
            ),
            container(label(format!("{}%", self.zoom), 12., p.ink_1)).center_x(47.),
            control(
                "+",
                (self.zoom < 150).then_some(Msg::Zoom(10)),
                ButtonKind::Normal,
                p
            ),
            Space::new().width(5.),
            control(self.tone.label(), Some(Msg::Theme), ButtonKind::Normal, p),
            control(
                "同步 AI",
                self.kernel.is_some().then_some(Msg::Sync),
                ButtonKind::Primary,
                p
            ),
        ]
        .align_y(Alignment::Center)
        .spacing(7);
        let mut content = column![toolbar];
        if self.new_open {
            let entry = input("New .docx name", &self.new_name, Msg::NewName, p)
                .width(250.)
                .on_submit(Msg::Create);
            content = content.push(
                row![
                    label("New document", 13., p.ink_2),
                    entry,
                    control(
                        "Create",
                        (!self.busy).then_some(Msg::Create),
                        ButtonKind::Primary,
                        p
                    ),
                    control("Cancel", Some(Msg::NewPanel), ButtonKind::Normal, p),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            );
        }
        container(content.spacing(10))
            .width(Length::Fill)
            .padding([12, 18])
            .style(move |_| theme::flat_surface(p.bg_card, 0.))
            .into()
    }

    fn navigation(&self, p: Palette) -> Element<'_, Msg> {
        let tab = |title, state| {
            control(
                title,
                Some(Msg::Tab(state)),
                if self.tab == state {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Normal
                },
                p,
            )
            .width(Length::Fill)
        };
        let tabs = row![tab("大纲", Tab::Outline), tab("文件", Tab::Files)].spacing(5);
        let mut items = Column::new().spacing(3).width(Length::Fill);
        let caption = if self.tab == Tab::Outline {
            format!("HEADINGS  /  {}", self.doc.outline.len())
        } else {
            format!("WORKSPACE  /  {} DOCX", self.files.len())
        };
        items = items.push(
            container(label(caption, 10., p.ink_2).font(theme::semibold_font())).padding([6, 4]),
        );
        if self.tab == Tab::Outline {
            let current = self
                .selection
                .as_ref()
                .and_then(|s| self.doc.heading_at(&s.id));
            for h in &self.doc.outline {
                let active = current.is_some_and(|i| i.id == h.id);
                let indent = h.level.saturating_sub(1).min(5) as f32 * 9.;
                let ink = if active { p.brand_deep } else { p.ink_1 };
                let line = row![
                    Space::new().width(indent),
                    label(
                        format!("H{}", h.level),
                        10.,
                        if active { p.brand_deep } else { p.ink_2 }
                    )
                    .font(theme::mono_font()),
                    label(h.text.as_str(), 13., ink)
                        .font(if h.level <= 2 || active {
                            theme::semibold_font()
                        } else {
                            theme::ui_font()
                        })
                        .width(Length::Fill),
                ]
                .align_y(Alignment::Center)
                .spacing(7);
                items = items.push(
                    button(line)
                        .padding([8, 7])
                        .width(Length::Fill)
                        .style(nav_style(active, p))
                        .on_press_maybe(
                            (!self.busy).then(|| Msg::Select(Selection::block(&h.id), true)),
                        ),
                );
            }
            if self.doc.outline.is_empty() {
                items = items.push(label("No headings", 13., p.ink_2));
            }
        } else {
            let query = self.filter.to_lowercase();
            items = items.push(input("Filter .docx files", &self.filter, Msg::Filter, p));
            let mut shown = false;
            for path in self
                .files
                .iter()
                .filter(|f| f.to_lowercase().contains(&query))
            {
                shown = true;
                let active = self.doc.path.as_ref() == Some(path);
                items = items.push(
                    button(
                        label(
                            path.as_str(),
                            13.,
                            if active { p.brand_deep } else { p.ink_1 },
                        )
                        .width(Length::Fill),
                    )
                    .width(Length::Fill)
                    .padding([7, 8])
                    .style(nav_style(active, p))
                    .on_press_maybe((!self.busy).then(|| Msg::Load(path.clone()))),
                );
            }
            if !shown {
                items = items
                    .push(container(label("No matching documents", 13., p.ink_2)).padding([8, 5]));
            }
        }
        container(
            column![
                label("Navigation", 16., p.ink_1).font(theme::bold_font()),
                tabs,
                theme::studio_scroll(items, p).height(Length::Fill)
            ]
            .spacing(13),
        )
        .width(LEFT)
        .height(Length::Fill)
        .padding([17, 13])
        .style(move |_| theme::flat_surface(p.bg_panel, 0.))
        .into()
    }

    fn canvas(&self, p: Palette) -> Element<'_, Msg> {
        let scale = f32::from(self.zoom) / 100.;
        let paper = PAPER * scale;
        let workspace_bg = if p.is_dark { p.bg_canvas } else { p.bg_subtle };
        // Inside a two-axis scrollable, both dimensions would otherwise be
        // unbounded. Give all wide content real pixel widths for tiny-skia.
        let total = (self.width - LEFT - RIGHT - 8.).max(paper + 46.);
        let content_width = paper - 116. * scale;
        let prefix = if self.doc.path.is_none() {
            "SAMPLE DOCUMENT"
        } else {
            "WORD DOCUMENT"
        };
        let sheet_header = row![
            label(prefix, 10.5 * scale, p.brand_deep).font(theme::bold_font()),
            Space::new().width(Length::Fill),
            label("A4 · PORTRAIT", 10.5 * scale, p.ink_2).font(theme::mono_font())
        ];
        let mut body = column![sheet_header, theme::divider_h(p)]
            .width(content_width)
            .spacing(10. * scale);
        if self.doc.blocks.is_empty() {
            body = body
                .push(container(label("Empty document", 15. * scale, p.ink_2)).padding([12, 6]));
        }
        let mut list_no = 0;
        for b in &self.doc.blocks {
            list_no = if b.kind == "list_item" && b.ordered {
                list_no + 1
            } else {
                0
            };
            body = body.push(self.block_widget(b, list_no, scale, p));
        }
        // Let long documents flow without clipping, while keeping a physical A4
        // minimum for short documents regardless of font metrics or zoom.
        let page_height = (PAPER * A4_RATIO - 76.) * scale;
        let sheet_body =
            row![body, Space::new().width(0.).height(page_height)].width(content_width);
        let sheet = container(sheet_body)
            .width(paper)
            .padding(Padding {
                top: 40. * scale,
                right: 58. * scale,
                bottom: 36. * scale,
                left: 58. * scale,
            })
            .style(move |_| {
                let mut style = theme::bordered_card(p.bg_card, p.border_strong, 1.);
                style.shadow = Shadow {
                    color: Color {
                        a: if p.is_dark { 0.42 } else { 0.13 },
                        ..Color::BLACK
                    },
                    offset: Vector::new(0., 3.),
                    blur_radius: 13.,
                };
                style
            });
        let aligned = container(sheet)
            .center_x(total)
            .padding(Padding::from([22, 0]));
        let bar = Scrollbar::new().width(6).scroller_width(6);
        let flow = theme::studio_scroll(aligned, p)
            .id(FLOW)
            .direction(Direction::Both {
                vertical: bar,
                horizontal: bar,
            })
            .width(Length::Fill)
            .height(Length::Fill);
        container(flow)
            .width(Length::Fill)
            .height(Length::Fill)
            .style(move |_| theme::flat_surface(workspace_bg, 0.))
            .into()
    }

    fn block_widget<'a>(
        &'a self,
        b: &'a Block,
        number: usize,
        scale: f32,
        p: Palette,
    ) -> Element<'a, Msg> {
        let s = Selection::block(&b.id);
        let in_block = self.selection.as_ref().is_some_and(|x| x.id == b.id);
        let chosen = self.selection.as_ref() == Some(&s);
        if b.kind == "table" {
            let cols = b
                .rows
                .iter()
                .map(|r| r.cells.len())
                .max()
                .unwrap_or(1)
                .max(1);
            let grid_width = (PAPER - 116.) * scale;
            let cell_w = grid_width / cols as f32;
            let mut grid = Column::new().width(grid_width);
            for (r, entry) in b.rows.iter().enumerate() {
                // Measure each cell at its true wrap width. Then lay the interactive
                // row over that height so every cell reaches the same baseline.
                let mut measure = row![].width(grid_width);
                let mut line = row![].width(grid_width).height(Length::Fill);
                for c in 0..cols {
                    let Some(cell) = entry.cells.get(c) else {
                        measure = measure.push(Space::new().width(cell_w));
                        line = line.push(
                            container(Space::new())
                                .width(cell_w)
                                .height(Length::Fill)
                                .style(move |_| theme::bordered_card(p.bg_card, p.border, 0.)),
                        );
                        continue;
                    };
                    let s = Selection {
                        id: b.id.clone(),
                        cell: Some((r, c)),
                    };
                    let selected = self.selection.as_ref() == Some(&s);
                    let color = if selected { p.brand_deep } else { p.ink_1 };
                    let value = cell.text();
                    let font = if r == 0 {
                        theme::semibold_font()
                    } else {
                        theme::ui_font()
                    };
                    let cell_text = |value, color| {
                        label(value, 13. * scale, color)
                            .font(font)
                            .wrapping(text::Wrapping::WordOrGlyph)
                            .width(Length::Fill)
                    };
                    measure = measure.push(
                        container(cell_text(value.clone(), Color::TRANSPARENT))
                            .padding(8. * scale)
                            .width(cell_w),
                    );
                    let cell = button(cell_text(value, color))
                        .width(cell_w)
                        .height(Length::Fill)
                        .padding(8. * scale)
                        .style(move |_, status| {
                            let (bg, border) = if selected {
                                (p.brand_soft, p.brand)
                            } else if status == button::Status::Hovered {
                                (p.bg_hover, p.border_strong)
                            } else if r == 0 {
                                (p.bg_subtle, p.border_strong)
                            } else {
                                (p.bg_card, p.border)
                            };
                            button::Style {
                                background: Some(bg.into()),
                                border: Border {
                                    color: border,
                                    width: 1.,
                                    ..Border::default()
                                },
                                ..button::Style::default()
                            }
                        })
                        .on_press_maybe((!self.busy).then(|| Msg::Select(s.clone(), false)));
                    line = line.push(
                        container(cell)
                            .id(anchor(&s))
                            .width(cell_w)
                            .height(Length::Fill),
                    );
                }
                grid = grid.push(
                    stack![measure, line]
                        .width(grid_width)
                        .height(Length::Shrink),
                );
            }
            let table = column![
                button(
                    label(
                        format!("TABLE  /  {} × {}", b.rows.len(), cols),
                        10. * scale,
                        p.ink_2
                    )
                    .font(theme::mono_font())
                )
                .width(Length::Fill)
                .padding([4, 5])
                .style(nav_style(in_block, p))
                .on_press_maybe((!self.busy).then(|| Msg::Select(s.clone(), false))),
                grid
            ]
            .spacing(4.);
            return container(table).id(anchor(&s)).width(grid_width).into();
        }
        let (size, font, ink) = match b.kind.as_str() {
            "heading" => {
                let sizes = [32., 21., 16., 15., 14., 13.];
                (
                    sizes[b.level.saturating_sub(1).min(5)],
                    theme::bold_font(),
                    if b.level == 1 { p.ink_1 } else { p.brand_deep },
                )
            }
            "list_item" => (14., theme::ui_font(), p.ink_1),
            "image" | "page_break" => (12., theme::semibold_font(), p.ink_2),
            _ => (
                14.,
                theme::ui_font(),
                if b.id == "p_deck" && self.doc.path.is_none() {
                    p.ink_2
                } else {
                    p.ink_1
                },
            ),
        };
        let mut value = match b.kind.as_str() {
            "image" => {
                if b.alt.is_empty() {
                    "[Image]".to_owned()
                } else {
                    format!("[Image] {}", b.alt)
                }
            }
            "page_break" => "──────────  PAGE BREAK  ──────────".to_owned(),
            _ => b.text(),
        };
        if value.is_empty() {
            value.push('\u{00A0}');
        }
        let align = match b.align.as_str() {
            "center" => alignment::Horizontal::Center,
            "right" => alignment::Horizontal::Right,
            _ => alignment::Horizontal::Left,
        };
        let body_font = if b.editable() && b.runs.len() == 1 {
            run_font(b, font)
        } else {
            font
        };
        let content = label(value, size * scale, ink)
            .font(body_font)
            .align_x(align)
            .width(Length::Fill);
        let content: Element<'a, Msg> = if b.kind == "list_item" {
            let glyph = if b.ordered {
                format!("{number}.")
            } else {
                "•".to_owned()
            };
            row![
                Space::new().width((10. + b.level.min(9) as f32 * 15.) * scale),
                label(glyph, 14. * scale, p.brand_deep),
                content
            ]
            .spacing(9. * scale)
            .into()
        } else {
            content.into()
        };
        let node = button(content)
            .width(Length::Fill)
            .padding(Padding {
                top: 3. * scale,
                bottom: 3. * scale,
                left: 7. * scale,
                right: 7. * scale,
            })
            .style(move |_, status| {
                let bg = if chosen {
                    p.brand_soft
                } else if status == button::Status::Hovered {
                    p.bg_subtle
                } else {
                    Color::TRANSPARENT
                };
                button::Style {
                    background: Some(bg.into()),
                    border: Border {
                        color: if chosen { p.brand } else { Color::TRANSPARENT },
                        width: 1.,
                        radius: 4.0.into(),
                    },
                    ..button::Style::default()
                }
            })
            .on_press_maybe((!self.busy).then(|| Msg::Select(s.clone(), false)));
        container(node).width(Length::Fill).id(anchor(&s)).into()
    }

    fn inspector(&self, p: Palette) -> Element<'_, Msg> {
        let mut panel = column![
            label("Block inspector", 16., p.ink_1).font(theme::bold_font()),
            theme::divider_h(p)
        ]
        .spacing(12)
        .width(Length::Fill);
        if let Some(s) = &self.selection
            && let Some(block) = self.doc.block(&s.id)
        {
            let label_type = if s.cell.is_some() {
                "Table cell"
            } else {
                block.label()
            };
            panel = panel.push(label(label_type, 15., p.brand_deep).font(theme::semibold_font()));
            let pos = s.cell.map_or_else(
                || block.kind.clone(),
                |(r, c)| format!("Row {} · Column {}", r + 1, c + 1),
            );
            panel = panel
                .push(column![detail("BLOCK ID", &s.id, p), detail("TYPE", pos, p)].spacing(7));
            let style_block = match s.cell {
                Some((r, c)) => self.doc.cell(&s.id, r, c).and_then(|c| c.blocks.first()),
                None => Some(block),
            };
            let align = style_block.map_or("", |b| b.align.as_str());
            let mut overview = if align.is_empty() {
                "Default alignment".to_owned()
            } else {
                format!("{align} aligned")
            };
            let preview_run = style_block.and_then(|b| b.runs.first());
            if let Some(run) = preview_run {
                if let Some(family) = run.style.get("fontFamily").and_then(|v| v.as_str()) {
                    overview.push_str(&format!(" · {family}"));
                }
                if let Some(size) = run.style.get("fontSizePt").and_then(|v| v.as_f64()) {
                    overview.push_str(&format!(" · {size} pt"));
                }
                for (key, title) in [
                    ("bold", "Bold"),
                    ("italic", "Italic"),
                    ("underline", "Underline"),
                ] {
                    if run
                        .style
                        .get(key)
                        .is_some_and(|v| v.as_bool() == Some(true))
                    {
                        overview.push_str(&format!(" · {title}"));
                    }
                }
            }
            panel = panel.push(detail("STYLE", overview, p));
        } else {
            panel = panel.push(label("No block selected", 13., p.ink_2));
        }
        if self.selected_text().is_some() {
            let mut editor = text_editor(&self.editor)
                .height(147.)
                .size(14.)
                .padding(10.)
                .placeholder("Block text")
                .style(move |t, status| {
                    let mut style = theme::studio_editor_style(p)(t, status);
                    style.placeholder = p.ink_2;
                    style
                });
            if self.can_write() {
                editor = editor.on_action(Msg::Edit);
            }
            let editor_label = if self.selection.as_ref().is_some_and(|s| s.cell.is_some()) {
                "FIRST PARAGRAPH"
            } else {
                "TEXT"
            };
            panel = panel.push(label(editor_label, 10., p.ink_2).font(theme::bold_font()));
            panel = panel.push(
                container(editor)
                    .width(Length::Fill)
                    .style(move |_| theme::bordered_card(p.bg_card, p.border_strong, 5.)),
            );
            panel = panel.push(
                row![
                    control(
                        "Save changes",
                        (self.can_write() && self.dirty()).then_some(Msg::Save),
                        ButtonKind::Primary,
                        p
                    ),
                    control(
                        "Discard",
                        (!self.busy && self.dirty()).then_some(Msg::Discard),
                        ButtonKind::Normal,
                        p
                    ),
                ]
                .spacing(6),
            );
        }
        let can_modify = self.can_write() && !self.dirty();
        panel = panel.push(theme::divider_h(p));
        panel = panel.push(label("INSERT AFTER SELECTION", 10., p.ink_2).font(theme::bold_font()));
        panel = panel.push(
            row![
                control(
                    "+ Paragraph",
                    can_modify.then_some(Msg::Insert(false)),
                    ButtonKind::Normal,
                    p
                ),
                control(
                    "+ Heading",
                    can_modify.then_some(Msg::Insert(true)),
                    ButtonKind::Normal,
                    p
                ),
            ]
            .spacing(6),
        );
        if self.delete_confirm {
            panel = panel.push(
                row![
                    control(
                        "Confirm delete",
                        can_modify.then_some(Msg::Delete),
                        ButtonKind::Danger,
                        p
                    ),
                    control("Cancel", Some(Msg::CancelDelete), ButtonKind::Normal, p),
                ]
                .spacing(6),
            );
        } else {
            let name = if self.selection.as_ref().is_some_and(|s| s.cell.is_some()) {
                "Delete whole table"
            } else {
                "Delete block"
            };
            panel = panel.push(control(
                name,
                (can_modify && self.selection.is_some()).then_some(Msg::AskDelete),
                ButtonKind::Danger,
                p,
            ));
        }
        panel = panel.push(theme::divider_h(p));
        panel = panel.push(
            control(
                if self.find_open {
                    "▾  Find & Replace"
                } else {
                    "▸  Find & Replace"
                },
                Some(Msg::FindPanel),
                if self.find_open {
                    ButtonKind::Selected
                } else {
                    ButtonKind::Normal
                },
                p,
            )
            .width(Length::Fill),
        );
        if self.find_open {
            let has_query = !self.query.trim().is_empty() && !self.busy && !self.dirty();
            let mut find = input("Search text", &self.query, Msg::Query, p);
            if has_query {
                find = find.on_submit(Msg::Find);
            }
            panel = panel.push(
                row![
                    find,
                    control(
                        "Find",
                        has_query.then_some(Msg::Find),
                        ButtonKind::Normal,
                        p
                    )
                ]
                .spacing(5),
            );
            panel = panel.push(input(
                "Replacement text",
                &self.replacement,
                Msg::Replacement,
                p,
            ));
            if let Some(n) = self.preview {
                panel = panel.push(label(format!("{n} matches in preview"), 12., p.ink_2));
            }
            panel = panel.push(
                row![
                    control(
                        "Preview",
                        (can_modify && has_query).then_some(Msg::Preview),
                        ButtonKind::Normal,
                        p
                    ),
                    control(
                        "Replace all",
                        (can_modify && self.preview.is_some_and(|n| n > 0)).then_some(Msg::Replace),
                        ButtonKind::Primary,
                        p
                    ),
                ]
                .spacing(6),
            );
        }
        container(theme::studio_scroll(panel, p).height(Length::Fill))
            .width(RIGHT)
            .height(Length::Fill)
            .padding([17, 15])
            .style(move |_| theme::flat_surface(p.bg_panel, 0.))
            .into()
    }

    fn status_bar(&self, p: Palette) -> Element<'_, Msg> {
        let state = if self.busy {
            "Working"
        } else if self.stale {
            "Reload required"
        } else if self.dirty() {
            "Unsaved draft"
        } else if self.doc.path.is_none() {
            "Sample · read only"
        } else {
            "DOCX"
        };
        let pending = if self.actions.is_empty() {
            String::new()
        } else {
            format!(" · {} AI actions queued", self.actions.len())
        };
        let display = format!("{}{pending}", short(&self.status, 84));
        let stats = format!(
            "{} words   ·   {} blocks   ·   {} tables",
            self.doc.words,
            self.doc.blocks.len(),
            self.doc.tables
        );
        let reload: Element<'_, Msg> = if self.stale
            && let Some(path) = &self.doc.path
        {
            control(
                "Reload",
                (!self.busy).then(|| Msg::Load(path.clone())),
                ButtonKind::Normal,
                p,
            )
            .into()
        } else {
            Space::new().into()
        };
        container(
            row![
                label(state, 11., p.brand_deep).font(theme::bold_font()),
                label(display, 11., p.ink_2).width(Length::Fill),
                reload,
                label(stats, 11., p.ink_2),
            ]
            .spacing(14)
            .align_y(Alignment::Center),
        )
        .width(Length::Fill)
        .padding([8, 17])
        .style(move |_| theme::flat_surface(p.bg_card, 0.))
        .into()
    }
}

fn nav_style(selected: bool, p: Palette) -> impl Fn(&iced::Theme, button::Status) -> button::Style {
    move |_, status| {
        let background = if selected {
            Some(p.brand_soft.into())
        } else if status == button::Status::Hovered {
            Some(p.bg_hover.into())
        } else {
            None
        };
        button::Style {
            background,
            border: Border {
                radius: 4.0.into(),
                ..Border::default()
            },
            ..button::Style::default()
        }
    }
}

fn detail<'a>(
    key: &'a str,
    value: impl iced::widget::text::IntoFragment<'a>,
    p: Palette,
) -> Element<'a, Msg> {
    column![
        label(key, 10., p.ink_2).font(theme::bold_font()),
        label(value, 13., p.ink_1)
    ]
    .spacing(3)
    .into()
}

fn run_font(b: &Block, mut default: Font) -> Font {
    let style = &b.runs[0].style;
    if style.get("bold").is_some_and(|v| v == true) {
        default.weight = iced::font::Weight::Bold;
    }
    if style.get("italic").is_some_and(|v| v == true) {
        default.style = iced::font::Style::Italic;
    }
    default
}
