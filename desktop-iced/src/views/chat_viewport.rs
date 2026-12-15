//! Preserve the top-relative reading position during local transcript disclosures
//! and while the user has manually scrolled up during live AI streaming.
use crate::state::{Message, SideTranscriptAction};
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
    widget::{Operation, Tree, operation::Scrollable, tree},
};
use iced::widget::{Id, Scrollable as ScrollWidget, scrollable::AbsoluteOffset};
use iced::{Element, Event, Length, Rectangle, Renderer, Size, Theme, Vector, mouse};

const BOTTOM_REATTACH_PX: f32 = 8.0;

pub(super) fn preserve_chat_viewport<'a>(
    scrollable: ScrollWidget<'a, Message>,
    disclosure_revision: u64,
    history_anchor: (usize, Option<i64>),
    scrolled_away: bool,
    task_id: Option<String>,
) -> Element<'a, Message> {
    Element::new(ChatViewport {
        scrollable,
        disclosure_revision,
        history_anchor,
        scrolled_away,
        task_key: task_id,
        side_task: None,
    })
}

pub(super) fn preserve_side_chat_viewport<'a>(
    scrollable: ScrollWidget<'a, Message>,
    disclosure_revision: u64,
    history_anchor: (usize, Option<i64>),
    task_id: String,
) -> Element<'a, Message> {
    Element::new(ChatViewport {
        scrollable,
        disclosure_revision,
        history_anchor,
        scrolled_away: false,
        task_key: Some(task_id.clone()),
        side_task: Some(task_id),
    })
}

struct ChatViewport<'a> {
    scrollable: ScrollWidget<'a, Message>,
    disclosure_revision: u64,
    history_anchor: (usize, Option<i64>),
    scrolled_away: bool,
    task_key: Option<String>,
    side_task: Option<String>,
}

#[derive(Default)]
struct State {
    task_key: Option<String>,
    revision: Option<u64>,
    history_anchor: Option<(usize, Option<i64>)>,
    top: f32,
    pinned_top: bool,
}

#[derive(Default)]
struct Measure {
    top: f32,
    max_top: f32,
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
        self.max_top = max_top;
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
        tree::State::new(State {
            task_key: self.task_key.clone(),
            ..State::default()
        })
    }
    fn children(&self) -> Vec<Tree> {
        vec![Tree::new(
            &self.scrollable as &dyn Widget<Message, Theme, Renderer>,
        )]
    }
    fn diff(&self, tree: &mut Tree) {
        let scroll = &self.scrollable as &dyn Widget<Message, Theme, Renderer>;
        let state = tree.state.downcast_mut::<State>();
        if state.task_key != self.task_key {
            *state = State {
                task_key: self.task_key.clone(),
                ..State::default()
            };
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
        let initialized = state.revision.is_some();
        let disclosure_changed = state
            .revision
            .is_some_and(|r| r != self.disclosure_revision);
        let history_changed = state
            .history_anchor
            .is_some_and(|prev| prev != self.history_anchor);
        // When the user scrolled up to read earlier messages, hold their exact top-relative
        // reading position as new AI output appends at the bottom (instead of letting
        // `anchor_bottom` pull the viewport downward). Skip holding whenever earlier turns
        // are prepended at the top — either locally (`history_start` decreases) OR via
        // server `before_seq` pagination (`events.head` moves earlier while `history_start`
        // stays `0`), where `anchor_bottom` keeps existing visible rows locked in place!
        let hold_reading_position = initialized
            && (disclosure_changed
                || ((self.scrolled_away || state.pinned_top) && !history_changed));
        let restore_top = hold_reading_position.then_some(state.top);
        state.revision = Some(self.disclosure_revision);
        state.history_anchor = Some(self.history_anchor);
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
        let measured = self.measure(tree, layout, renderer, None);
        if (measured.max_top - measured.top).max(0.0) <= BOTTOM_REATTACH_PX {
            tree.state.downcast_mut::<State>().pinned_top = false;
        }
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
            let distance_from_bottom = (current.max_top - current.top).max(0.0);
            let scrolled_up = current.top < previous_top - 0.5;
            let state = tree.state.downcast_mut::<State>();
            if scrolled_up && distance_from_bottom > 4.0 {
                state.pinned_top = true;
            } else if distance_from_bottom <= BOTTOM_REATTACH_PX {
                state.pinned_top = false;
            }
            // At the top Iced can consume the wheel event even without moving.
            let wheel_at_top = matches!(event, Event::Mouse(mouse::Event::WheelScrolled {
                delta: mouse::ScrollDelta::Lines { x, y } | mouse::ScrollDelta::Pixels { x, y },
            }) if *y > x.abs())
                && current.top <= 0.5
                && cursor.is_over(layout.bounds())
                && cursor.is_over(*viewport);
            if scrolled_up || wheel_at_top {
                let near_top = current.top <= current.height * 0.75;
                let away = distance_from_bottom > 4.0;
                shell.publish(match &self.side_task {
                    Some(task_id) => Message::SideTranscript(
                        task_id.clone(),
                        SideTranscriptAction::ScrollUp { near_top },
                    ),
                    None => Message::ChatScrollUp { near_top, away },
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
