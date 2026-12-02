//! A pane can occupy less horizontal space than its contents need for layout.
use crate::state::Message;
use iced::advanced::{
    Clipboard, Layout, Renderer as _, Shell, Widget, layout, overlay, renderer,
    widget::{Operation, Tree},
};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse, widget::Id};

pub(crate) fn horizontal_viewport<'a>(
    id: &'static str,
    width: f32,
    min_layout_width: f32,
    keep_right: bool,
    content: Element<'a, Message>,
) -> Element<'a, Message> {
    Element::new(HorizontalViewport {
        id: Id::new(id),
        width,
        min_layout_width,
        keep_right,
        content,
    })
}

struct HorizontalViewport<'a> {
    id: Id,
    width: f32,
    min_layout_width: f32,
    keep_right: bool,
    content: Element<'a, Message>,
}

impl Widget<Message, Theme, Renderer> for HorizontalViewport<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fixed(self.width), Length::Fill)
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(self.content.as_widget())]
    }

    fn diff(&self, tree: &mut Tree) {
        tree.diff_children(std::slice::from_ref(&self.content));
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(Length::Fixed(self.width), Length::Fill, Size::ZERO);
        let width = size.width.max(self.min_layout_width);
        let child_limits =
            layout::Limits::new(Size::new(width, 0.0), Size::new(width, size.height));
        let mut child =
            self.content
                .as_widget_mut()
                .layout(&mut tree.children[0], renderer, &child_limits);
        if self.keep_right {
            child.translate_mut(Vector::new(size.width - width, 0.0));
        }
        layout::Node::with_children(size, vec![child])
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        op.container(Some(&self.id), layout.bounds());
        op.traverse(&mut |op| {
            self.content.as_widget_mut().operate(
                &mut tree.children[0],
                layout.children().next().unwrap(),
                renderer,
                op,
            )
        });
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
        let visible = viewport.intersection(&layout.bounds()).unwrap_or_default();
        let cursor = cursor
            .position_over(visible)
            .map_or(mouse::Cursor::Unavailable, mouse::Cursor::Available);
        self.content.as_widget_mut().update(
            &mut tree.children[0],
            event,
            layout.children().next().unwrap(),
            cursor,
            renderer,
            clipboard,
            shell,
            &visible,
        );
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        if let Some(visible) = viewport.intersection(&layout.bounds())
            && cursor.is_over(visible)
        {
            self.content.as_widget().mouse_interaction(
                &tree.children[0],
                layout.children().next().unwrap(),
                cursor,
                &visible,
                renderer,
            )
        } else {
            mouse::Interaction::None
        }
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        let visible = viewport.intersection(&layout.bounds())?;
        self.content.as_widget_mut().overlay(
            &mut tree.children[0],
            layout.children().next().unwrap(),
            renderer,
            &visible,
            translation,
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
        let Some(visible) = viewport.intersection(&layout.bounds()) else {
            return;
        };
        renderer.with_layer(visible, |renderer| {
            self.content.as_widget().draw(
                &tree.children[0],
                renderer,
                theme,
                style,
                layout.children().next().unwrap(),
                cursor,
                &visible,
            );
        });
    }
}
