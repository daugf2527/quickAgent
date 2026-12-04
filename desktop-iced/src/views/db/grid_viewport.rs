//! Viewport cropping for the database grid. The Iced scrollables own the offsets.
use crate::state::Message;
use iced::advanced::{
    Clipboard, Layout, Shell, Widget, layout, overlay, renderer,
    widget::{Operation, Tree, operation::Scrollable as ScrollState, tree},
};
use iced::widget::{Id, Scrollable};
use iced::{Element, Event, Length, Point, Rectangle, Renderer, Size, Theme, Vector, mouse};
use std::{collections::HashMap, ops::Range};

#[derive(Clone, Default, PartialEq, Eq)]
pub(super) struct Crop {
    pub cols: Range<usize>,
    pub rows: Range<usize>,
    pub gutter: bool,
}

pub(super) struct Geometry {
    edges: Vec<f32>,
    rows: usize,
    row_height: f32,
}

impl Geometry {
    pub fn new(gutter: f32, widths: &[f32], rows: usize, row_height: f32) -> Self {
        let mut edges = Vec::with_capacity(widths.len() + 1);
        edges.push(gutter);
        edges.extend(widths.iter().scan(gutter, |x, w| {
            *x += w;
            Some(*x)
        }));
        Self {
            edges,
            rows,
            row_height,
        }
    }

    pub fn width(&self) -> f32 {
        *self.edges.last().unwrap()
    }

    pub fn height(&self) -> f32 {
        self.rows as f32 * self.row_height
    }

    pub fn column_x(&self, i: usize) -> f32 {
        self.edges[i]
    }

    fn limit(&self, crop: &mut Crop) {
        let cols = self.edges.len() - 1;
        crop.cols = crop.cols.start.min(cols)..crop.cols.end.min(cols);
        crop.rows = crop.rows.start.min(self.rows)..crop.rows.end.min(self.rows);
    }

    fn crop(&self, view: &Viewport<'_>) -> Crop {
        let cols = self.edges.len() - 1;
        let left = self.edges[1..].partition_point(|x| *x <= view.x);
        let right = self.edges[..cols].partition_point(|x| *x < view.x + view.width);
        let top = (view.y / self.row_height).floor() as usize;
        let bottom = ((view.y + view.height) / self.row_height).ceil() as usize;
        Crop {
            cols: if view.width > 0.0 {
                left.saturating_sub(1)..right.saturating_add(1).min(cols)
            } else {
                0..0
            },
            rows: if view.height > 0.0 {
                top.saturating_sub(2).min(self.rows)..bottom.saturating_add(2).min(self.rows)
            } else {
                0..0
            },
            gutter: view.width > 0.0 && view.x < self.edges[0],
        }
    }
}

pub(super) fn virtual_grid<'a>(
    tab_id: u64,
    horizontal: Id,
    vertical: Id,
    geometry: Geometry,
    build: impl Fn(&Geometry, &Crop) -> Scrollable<'a, Message> + 'a,
) -> Element<'a, Message> {
    Element::new(Grid {
        tab_id,
        horizontal,
        vertical,
        geometry,
        build,
        scroll: None,
        node: layout::Node::new(Size::ZERO),
        mounted: Crop::default(),
    })
}

struct Grid<'a, F> {
    tab_id: u64,
    horizontal: Id,
    vertical: Id,
    geometry: Geometry,
    build: F,
    scroll: Option<Scrollable<'a, Message>>,
    // Keep the inner layout here so a widget operation can change the crop immediately.
    node: layout::Node,
    mounted: Crop,
}

struct GridState {
    tab_id: u64,
    crop: Crop,
}

struct Viewport<'a> {
    horizontal: &'a Id,
    vertical: &'a Id,
    x: f32,
    y: f32,
    width: f32,
    height: f32,
}

impl Operation for Viewport<'_> {
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
        // The horizontal scrollable contains the vertical scrollable; stop below it.
        if self.height == 0.0 {
            visit(self);
        }
    }

    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        translation: Vector,
        _: &mut dyn ScrollState,
    ) {
        if id == Some(self.horizontal) {
            self.x = translation.x;
            self.width = bounds.width;
        } else if id == Some(self.vertical) {
            self.y = translation.y;
            self.height = bounds.height;
        }
    }
}

fn at<'a>(node: &'a layout::Node, parent: Layout<'_>) -> Layout<'a> {
    let p = parent.position();
    Layout::with_offset(Vector::new(p.x, p.y), node)
}

impl<'a, F> Grid<'a, F>
where
    F: Fn(&Geometry, &Crop) -> Scrollable<'a, Message>,
{
    fn mount(&mut self, tree: &mut Tree, renderer: &Renderer, size: Size, crop: Crop) {
        let mut scroll = (self.build)(&self.geometry, &crop);
        let child = &mut tree.children[0];
        child.diff(&scroll as &dyn Widget<Message, Theme, Renderer>);
        self.node = scroll.layout(child, renderer, &layout::Limits::new(Size::ZERO, size));
        self.scroll = Some(scroll);
        tree.state.downcast_mut::<GridState>().crop = crop.clone();
        self.mounted = crop;
    }

    fn sync_crop(&mut self, tree: &mut Tree, renderer: &Renderer, size: Size) -> bool {
        let mut view = Viewport {
            horizontal: &self.horizontal,
            vertical: &self.vertical,
            x: 0.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        self.scroll.as_mut().unwrap().operate(
            &mut tree.children[0],
            Layout::new(&self.node),
            renderer,
            &mut view,
        );
        let crop = self.geometry.crop(&view);
        if crop == self.mounted {
            false
        } else {
            self.mount(tree, renderer, size, crop);
            true
        }
    }
}

impl<'a, F> Widget<Message, Theme, Renderer> for Grid<'a, F>
where
    F: Fn(&Geometry, &Crop) -> Scrollable<'a, Message>,
{
    fn size(&self) -> Size<Length> {
        Size::new(Length::Fill, Length::Fill)
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<GridState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(GridState {
            tab_id: self.tab_id,
            crop: Crop::default(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        vec![Tree::empty()]
    }

    fn diff(&self, tree: &mut Tree) {
        if tree.state.downcast_ref::<GridState>().tab_id != self.tab_id {
            tree.state = self.state();
            tree.children[0] = Tree::empty();
        }
        // Reconcile the mounted children in layout, once their viewport is known.
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(Length::Fill, Length::Fill, Size::ZERO);
        let mut crop = tree.state.downcast_ref::<GridState>().crop.clone();
        self.geometry.limit(&mut crop);
        self.mount(tree, renderer, size, crop);
        self.sync_crop(tree, renderer, size);
        layout::Node::new(size)
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        self.scroll.as_mut().unwrap().operate(
            &mut tree.children[0],
            at(&self.node, layout),
            renderer,
            op,
        );
        self.sync_crop(tree, renderer, layout.bounds().size());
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
        self.scroll.as_mut().unwrap().update(
            &mut tree.children[0],
            event,
            at(&self.node, layout),
            cursor,
            renderer,
            clipboard,
            shell,
            viewport,
        );
        if self.sync_crop(tree, renderer, layout.bounds().size()) {
            shell.request_redraw();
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
        self.scroll.as_ref().unwrap().draw(
            &tree.children[0],
            renderer,
            theme,
            style,
            at(&self.node, layout),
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
        self.scroll.as_ref().unwrap().mouse_interaction(
            &tree.children[0],
            at(&self.node, layout),
            cursor,
            viewport,
            renderer,
        )
    }

    fn overlay<'b>(
        &'b mut self,
        tree: &'b mut Tree,
        layout: Layout<'b>,
        renderer: &Renderer,
        viewport: &Rectangle,
        translation: Vector,
    ) -> Option<overlay::Element<'b, Message, Theme, Renderer>> {
        self.scroll.as_mut().unwrap().overlay(
            &mut tree.children[0],
            at(&self.node, layout),
            renderer,
            viewport,
            translation,
        )
    }
}

/// A strip of widgets laid out at their full-content positions, even when its ends are absent.
pub(super) struct Band<'a> {
    size: Size,
    vertical: bool,
    page: Option<(usize, u64)>,
    items: Vec<(usize, f32, f32, Element<'a, Message>)>,
}

struct BandState {
    page: Option<(usize, u64)>,
    keys: Vec<usize>,
}

impl<'a> Band<'a> {
    pub fn horizontal(width: f32, height: f32) -> Self {
        Self {
            size: Size::new(width, height),
            vertical: false,
            page: None,
            items: vec![],
        }
    }

    pub fn body(width: f32, height: f32, page: (usize, u64)) -> Self {
        Self {
            size: Size::new(width, height),
            vertical: true,
            page: Some(page),
            items: vec![],
        }
    }

    pub fn push(
        &mut self,
        key: usize,
        start: f32,
        length: f32,
        child: impl Into<Element<'a, Message>>,
    ) {
        self.items.push((key, start, length, child.into()));
    }

    pub fn element(self) -> Element<'a, Message> {
        Element::new(self)
    }
}

impl Widget<Message, Theme, Renderer> for Band<'_> {
    fn size(&self) -> Size<Length> {
        Size::new(
            Length::Fixed(self.size.width),
            Length::Fixed(self.size.height),
        )
    }

    fn tag(&self) -> tree::Tag {
        tree::Tag::of::<BandState>()
    }

    fn state(&self) -> tree::State {
        tree::State::new(BandState {
            page: self.page,
            keys: self.items.iter().map(|item| item.0).collect(),
        })
    }

    fn children(&self) -> Vec<Tree> {
        self.items
            .iter()
            .map(|item| Tree::new(item.3.as_widget()))
            .collect()
    }

    fn diff(&self, tree: &mut Tree) {
        let state = tree.state.downcast_mut::<BandState>();
        if state.page != self.page {
            tree.children = self.children();
        } else if state
            .keys
            .iter()
            .copied()
            .eq(self.items.iter().map(|item| item.0))
        {
            for (state, item) in tree.children.iter_mut().zip(&self.items) {
                state.diff(item.3.as_widget());
            }
            return;
        } else {
            let mut old: HashMap<_, _> = state
                .keys
                .iter()
                .copied()
                .zip(std::mem::take(&mut tree.children))
                .collect();
            tree.children = self
                .items
                .iter()
                .map(|item| {
                    if let Some(mut state) = old.remove(&item.0) {
                        state.diff(item.3.as_widget());
                        state
                    } else {
                        Tree::new(item.3.as_widget())
                    }
                })
                .collect();
        }
        state.page = self.page;
        state.keys = self.items.iter().map(|item| item.0).collect();
    }

    fn layout(
        &mut self,
        tree: &mut Tree,
        renderer: &Renderer,
        limits: &layout::Limits,
    ) -> layout::Node {
        let size = limits.resolve(
            Length::Fixed(self.size.width),
            Length::Fixed(self.size.height),
            self.size,
        );
        let children = self.items.iter_mut().zip(&mut tree.children).map(
            |((_, start, length, child), state)| {
                let (child_size, position) = if self.vertical {
                    (Size::new(size.width, *length), Point::new(0.0, *start))
                } else {
                    (Size::new(*length, size.height), Point::new(*start, 0.0))
                };
                child
                    .as_widget_mut()
                    .layout(
                        state,
                        renderer,
                        &layout::Limits::new(Size::ZERO, child_size),
                    )
                    .move_to(position)
            },
        );
        layout::Node::with_children(size, children.collect())
    }

    fn operate(
        &mut self,
        tree: &mut Tree,
        layout: Layout<'_>,
        renderer: &Renderer,
        op: &mut dyn Operation,
    ) {
        op.container(None, layout.bounds());
        op.traverse(&mut |op| {
            for ((item, state), layout) in self
                .items
                .iter_mut()
                .zip(&mut tree.children)
                .zip(layout.children())
            {
                item.3.as_widget_mut().operate(state, layout, renderer, op);
            }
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
        for ((item, state), layout) in self
            .items
            .iter_mut()
            .zip(&mut tree.children)
            .zip(layout.children())
        {
            item.3.as_widget_mut().update(
                state, event, layout, cursor, renderer, clipboard, shell, viewport,
            );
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
        for ((item, state), layout) in self.items.iter().zip(&tree.children).zip(layout.children())
        {
            if viewport.intersection(&layout.bounds()).is_some() {
                item.3
                    .as_widget()
                    .draw(state, renderer, theme, style, layout, cursor, viewport);
            }
        }
    }

    fn mouse_interaction(
        &self,
        tree: &Tree,
        layout: Layout<'_>,
        cursor: mouse::Cursor,
        viewport: &Rectangle,
        renderer: &Renderer,
    ) -> mouse::Interaction {
        self.items
            .iter()
            .zip(&tree.children)
            .zip(layout.children())
            .filter(|(_, layout)| cursor.is_over(layout.bounds()) && cursor.is_over(*viewport))
            .map(|((item, state), layout)| {
                item.3
                    .as_widget()
                    .mouse_interaction(state, layout, cursor, viewport, renderer)
            })
            .max()
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn crop(g: &Geometry, x: f32, y: f32, width: f32, height: f32) -> Crop {
        let id = Id::new("test");
        g.crop(&Viewport {
            horizontal: &id,
            vertical: &id,
            x,
            y,
            width,
            height,
        })
    }

    #[test]
    fn crops_variable_width_columns_and_fixed_height_rows_at_cell_edges() {
        let g = Geometry::new(46.0, &[60.0, 120.0, 80.0, 200.0, 70.0], 500, 32.0);
        let c = crop(&g, 106.0, 320.0, 120.0, 96.0);
        assert_eq!(c.cols, 0..3);
        assert_eq!(c.rows, 8..15);
        assert!(!c.gutter);
        assert_eq!(g.column_x(3), 306.0);
    }

    #[test]
    fn large_jumps_mount_only_a_viewport_and_keep_full_extents() {
        let g = Geometry::new(46.0, &[80.0; 1_000], 500, 26.0);
        let c = crop(&g, g.width() - 240.0, g.height() - 260.0, 240.0, 260.0);
        assert_eq!(c.cols, 996..1000);
        assert_eq!(c.rows, 488..500);
        assert!(!c.gutter);
        let c = crop(&g, 0.0, 0.0, 240.0, 260.0);
        assert_eq!(c.cols, 0..4);
        assert_eq!(c.rows, 0..12);
        assert!(c.gutter);
    }

    #[test]
    fn shrunk_result_limits_the_previous_crop_and_empty_body_has_no_rows() {
        let g = Geometry::new(46.0, &[72.0], 0, 32.0);
        let mut old = Crop {
            cols: 10..20,
            rows: 20..40,
            gutter: false,
        };
        g.limit(&mut old);
        assert_eq!(old.cols, 1..1);
        assert_eq!(old.rows, 0..0);
        assert_eq!(crop(&g, 0.0, 0.0, 200.0, 300.0).rows, 0..0);
    }

    #[test]
    fn headless_grid_focus_jump_mounts_destination_and_keeps_header_fixed() {
        use crate::state::{DbColumn, DbStudioState, DbTabKind};
        use crate::theme::PaperTone;
        use crate::views::ui_font;
        use iced::Pixels;
        use iced::advanced::{
            renderer::Headless as _,
            widget::operation::scrollable::{AbsoluteOffset, scroll_to},
        };
        use iced_runtime::user_interface::{Cache, UserInterface};
        use serde_json::Value;

        #[derive(Default)]
        struct Nodes {
            handles: HashMap<Id, Rectangle>,
            texts: HashMap<String, Rectangle>,
        }

        impl Operation for Nodes {
            fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation)) {
                visit(self);
            }

            fn container(&mut self, id: Option<&Id>, bounds: Rectangle) {
                if let Some(id) = id {
                    self.handles.insert(id.clone(), bounds);
                }
            }

            fn text(&mut self, _: Option<&Id>, bounds: Rectangle, text: &str) {
                self.texts.insert(text.into(), bounds);
            }
        }

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let mut renderer = Renderer::new(ui_font(), Pixels(16.0), Some("tiny-skia"))
                .await
                .expect("headless renderer");
            let mut db = DbStudioState::default();
            let id = db.open(
                DbTabKind::Table,
                "wide".into(),
                String::new(),
                String::new(),
            );
            let tab = db.tab_mut().unwrap();
            tab.grid.columns = (0..64)
                .map(|c| DbColumn {
                    name: format!("column_{c}"),
                    ..Default::default()
                })
                .collect();
            tab.grid.col_widths = vec![100.0; 64];
            tab.grid.rows = (0..500)
                .map(|r| {
                    (0..64)
                        .map(|c| Value::String(format!("r{r}c{c}")))
                        .collect()
                })
                .collect();
            let mut ui = UserInterface::build(
                super::super::view_grid(tab, PaperTone::PureWhite.palette()),
                Size::new(380.0, 260.0),
                Cache::new(),
                &mut renderer,
            );
            let mut start = Nodes::default();
            ui.operate(&renderer, &mut start);
            assert!(start.texts.contains_key("r0c0"));
            assert!(!start.texts.contains_key("r0c55"));
            assert!(!start.texts.contains_key("r466c0"));

            let jump_x = 5500.0;
            let jump_y = 466.0 * tab.grid.row_height;
            ui.operate(
                &renderer,
                &mut scroll_to(
                    super::super::horizontal_id(id),
                    AbsoluteOffset {
                        x: Some(jump_x),
                        y: None,
                    },
                ),
            );
            let mut horizontal = Nodes::default();
            ui.operate(&renderer, &mut horizontal);
            let grip = Id::new("db-col-handle-55");
            assert_eq!(
                horizontal.handles[&grip].y,
                start.handles[&Id::new("db-col-handle-0")].y
            );
            assert!(horizontal.texts.contains_key("r0c55"));

            ui.operate(
                &renderer,
                &mut scroll_to(
                    super::super::vertical_id(id),
                    AbsoluteOffset {
                        x: None,
                        y: Some(jump_y),
                    },
                ),
            );
            let mut destination = Nodes::default();
            ui.operate(&renderer, &mut destination);
            assert_eq!(destination.handles[&grip], horizontal.handles[&grip]);
            assert!(!destination.texts.contains_key("r0c55"));
            assert!(!destination.texts.contains_key("r466c0"));
            assert!(destination.texts.len() < 150);
            let target = destination.texts["r466c55"];
            assert_eq!(target.x - jump_x, 52.0); // Gutter plus left padding.
            assert_eq!(target.y - jump_y, 37.0); // Fixed header plus top padding.
        });
    }
}
