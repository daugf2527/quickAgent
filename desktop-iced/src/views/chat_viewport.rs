//! Preserve the top-relative reading position during local transcript disclosures.
use crate::state::{Message, SideTranscriptAction};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
    widget::{Operation, Tree, operation::Scrollable, tree},
};
use iced::widget::{Id, Scrollable as ScrollWidget, scrollable::AbsoluteOffset};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

pub(super) fn preserve_chat_viewport<'a>(
    scrollable: ScrollWidget<'a, Message>,
    disclosure_revision: u64,
) -> Element<'a, Message> {
    Element::new(ChatViewport {
        scrollable,
        disclosure_revision,
        side_task: None,
    })
}

pub(super) fn preserve_side_chat_viewport<'a>(
    scrollable: ScrollWidget<'a, Message>, disclosure_revision: u64, task_id: String,
) -> Element<'a, Message> {
    Element::new(ChatViewport { scrollable, disclosure_revision, side_task: Some(task_id) })
}

struct ChatViewport<'a> {
    scrollable: ScrollWidget<'a, Message>,
    disclosure_revision: u64,
    side_task: Option<String>,
}

#[derive(Default)]
struct State {
    side_task: Option<String>,
    revision: Option<u64>,
    top: f32,
}

#[derive(Default)]
struct Measure {
    top: f32,
    height: f32,
    restore_top: Option<f32>,
}

impl Operation for Measure {
    fn traverse(&mut self, _: &mut dyn FnMut(&mut dyn Operation)) {}

    fn scrollable(
        &mut self,
        _: Option<&Id>,
        bounds: Rectangle,
        content: Rectangle,
        translation: Vector,
        state: &mut dyn Scrollable,
    ) {
        self.height = bounds.height;
        let max_top = (content.height - bounds.height).max(0.0);
        self.top = if let Some(top) = self.restore_top {
            let top = top.clamp(0.0, max_top);
            // Iced's end-anchored scroll_to takes distance from the bottom.
            state.scroll_to(AbsoluteOffset {
                x: None,
                y: Some(max_top - top),
            });
            top
        } else {
            translation.y
        };
    }
}

impl ChatViewport<'_> {
    fn measure(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        restore_top: Option<f32>,
    ) -> Measure {
        let mut measure = Measure {
            restore_top,
            ..Measure::default()
        };
        self.scrollable
            .operate(&mut tree.children[0], layout, renderer, &mut measure);
        tree.state.downcast_mut::<State>().top = measure.top;
        measure
    }
}

impl Widget<Message, Theme, Renderer> for ChatViewport<'_> {
    fn size(&self) -> Size<Length> {
        self.scrollable.size()
    }
    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<State>()
    }
    fn state(&self) -> tree::State {
        tree::State::new(State { side_task: self.side_task.clone(), ..State::default() })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(
            &self.scrollable as &dyn Widget<Message, Theme, Renderer>,
        )]
    }
    fn diff(&self, tree: &mut Tree) {
        let scroll = &self.scrollable as &dyn Widget<Message, Theme, Renderer>;
        let state = tree.state.downcast_mut::<State>();
        if state.side_task != self.side_task {
            *state = State { side_task: self.side_task.clone(), ..State::default() };
            tree.children[0] = Tree::new(scroll);
        } else {
            tree.children[0].diff(scroll);
        }
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let state = tree.state.downcast_mut::<State>();
        let restore_top = state
            .revision
            .filter(|r| *r != self.disclosure_revision)
            .map(|_| state.top);
        state.revision = Some(self.disclosure_revision);
        let node = self
            .scrollable
            .layout(&mut tree.children[0], renderer, limits);
        self.measure(tree, Layout::new(&node), renderer, restore_top);
        node
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.scrollable
            .operate(&mut tree.children[0], layout, renderer, op);
        // Track explicit navigation (e.g. jump to bottom) as well as layout and user scrolling.
        self.measure(tree, layout, renderer, None);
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
        let previous_top = tree.state.downcast_ref::<State>().top;
        self.scrollable.update(
            &mut tree.children[0],
            event,
            layout,
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        // Scroll notifications also fire on redraw and relayout. Only a gesture can page back.
        if matches!(event, Event::Mouse(_) | Event::Touch(_)) {
            let current = self.measure(tree, layout, renderer, None);
            // At the top Iced can consume the wheel event even without moving.
            let wheel_at_top = matches!(event, Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x, y } | mouse::ScrollDelta::Pixels { x, y },
            }) if *y > x.abs())
                && current.top <= 0.5
                && cursor.is_over(layout.bounds())
                && cursor.is_over(*viewport);
            if current.top < previous_top - 0.5 || wheel_at_top {
                let near_top = current.top <= current.height * 0.75;
                shell.publish(match &self.side_task {
                    Some(task_id) => Message::SideTranscript(task_id.clone(), SideTranscriptAction::ScrollUp { near_top }),
                    None => Message::ChatScrollUp { near_top },
                });
            }
        }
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
        self.scrollable.draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            layout,
            cursor,
            viewport,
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
        self.scrollable
            .mouse_interaction(&tree.children[0], layout, cursor, viewport, renderer)
    }

    fn overlay<'a>(
        &'a mut self,
        tree: &'a mut Tree,
        layout: Layout<'a>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'a, Message, Theme, Renderer>> {
        self.scrollable.overlay(
            &mut tree.children[0],
            layout,
            renderer,
            viewport,
            translation,
        )
    }
}
