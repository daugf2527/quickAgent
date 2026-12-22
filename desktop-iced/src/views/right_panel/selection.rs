use crate::icons::{UiIcon, ui_icon};
use crate::state::{AppRuntime, Message, NoteAction, OfficeAction, OfficePreview};
use crate::theme::{Palette, flat_button, rgba};
use crate::widgets::PreviewRanges;
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, renderer,
    widget::{Operation, Tree},
};
use iced::widget::{button, pin, row, stack, text};
use iced::{Alignment, Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, mouse};

pub(super) fn with_ask<'a>(
    app: &AppRuntime,
    p: Palette,
    rendered: bool,
    body: Element<'a, Message>,
) -> Element<'a, Message> {
    if app.editor_overview {
        return body;
    }
    let selected = app.preview_selection.as_ref().filter(|s| {
        app.active_preview_tab()
            .is_some_and(|tab| tab.path == s.quote.path)
    });
    let sheet = matches!(
        app.active_preview_tab().and_then(|tab| tab.office.as_ref()),
        Some(OfficePreview::Excel(_))
    );
    let surface = Element::new(SelectionSurface {
        body,
        rendered,
        showing: selected.is_some(),
        sheet,
    });
    if sheet {
        return surface;
    }
    let mut layers = stack![surface].width(Length::Fill).height(Length::Fill);
    if let Some(s) = selected {
        layers = layers.push(pin(ask_button(p)).position(s.position));
    }
    layers.into()
}

pub(super) fn ask_button(p: Palette) -> Element<'static, Message> {
    let ask = button(
        row![
            ui_icon(UiIcon::Chat, 14., p.brand_ink),
            text("问 AI")
                .size(13.)
                .font(crate::views::semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(p.brand_ink)
        ]
        .spacing(6)
        .align_y(Alignment::Center),
    )
    .padding([6, 9])
    .style(flat_button(
        rgba(p.brand),
        rgba(p.brand_deep),
        p.brand_ink,
        8.0.into(),
    ))
    .on_press(Message::AskPreviewSelection);
    let fg = rgba(p.brand_deep);
    let comment = button(
        row![
            ui_icon(UiIcon::Pencil, 13., fg),
            text("批注")
                .size(13.)
                .font(crate::views::semibold_font())
                .shaping(text::Shaping::Advanced)
                .color(fg)
        ]
        .spacing(5)
        .align_y(Alignment::Center),
    )
    .padding([6, 9])
    .style(flat_button(p.brand_soft, p.bg_tint_hover, fg, 8.0.into()))
    .on_press(Message::PreviewReview(NoteAction::Begin));
    let review = button(
        text("审阅")
            .size(13.)
            .shaping(text::Shaping::Advanced)
            .color(fg),
    )
    .padding([6, 9])
    .style(flat_button(p.brand_soft, p.bg_tint_hover, fg, 8.0.into()))
    .on_press(Message::PreviewReview(NoteAction::Work(
        crate::state::Work::Start,
    )));
    row![ask, comment, review].spacing(3).into()
}

struct SelectionSurface<'a> {
    body: Element<'a, Message>,
    rendered: bool,
    showing: bool,
    sheet: bool,
}

impl Widget<Message, Theme, Renderer> for SelectionSurface<'_> {
    fn size(&self) -> Size<Length> {
        self.body.as_widget().size()
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.body.as_widget())]
    }
    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.body));
    }
    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        self.body
            .as_widget_mut()
            .layout(&mut tree.children[0], renderer, limits)
    }
    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.body
            .as_widget_mut()
            .operate(&mut tree.children[0], layout, renderer, op);
    }
    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.body.as_widget().mouse_interaction(
            &tree.children[0],
            layout,
            cursor,
            viewport,
            renderer,
        )
    }
    fn draw(
        &self,
        tree: &Tree,
        renderer: &mut Renderer,
        theme: &Theme,
        style: &renderer::Style,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
    ) {
        self.body.as_widget().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
        )
    }
    fn update(
        &mut self,
        tree: &mut Tree,
        event: &Event,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        renderer: &Renderer,
        clipboard: &mut dyn Clipboard,
        shell: &mut Shell<'_, Message>,
        viewport: &Rectangle,
    ) {
        if shell.is_event_captured() {
            return;
        }
        let bounds = layout.bounds();
        self.body.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        match event {
            Event::Mouse(mouse::Event::ButtonReleased(mouse::Button::Left)) => {
                let Some(pt) = cursor.position_in(bounds) else {
                    if self.sheet {
                        shell.publish(Message::PreviewOffice(OfficeAction::CancelDrag));
                    }
                    return;
                };
                let rendered = if self.rendered {
                    let mut ranges = PreviewRanges::default();
                    self.operate(tree, layout, renderer, &mut ranges);
                    let Some(excerpt) = ranges.excerpt() else {
                        return;
                    };
                    Some(excerpt)
                } else {
                    None
                };
                let x = (pt.x - 96.).clamp(0., (bounds.width - 202.).max(0.));
                let y = if pt.y > 52. { pt.y - 48. } else { pt.y + 16. };
                shell.publish(Message::PreviewSelected {
                    position: Point::new(x, y),
                    rendered,
                });
            }
            Event::Mouse(mouse::Event::ButtonPressed(_) | mouse::Event::WheelScrolled { .. })
            | Event::Keyboard(_)
                if self.showing =>
            {
                shell.publish(Message::DismissPreviewSelection)
            }
            _ => {}
        }
    }
}
