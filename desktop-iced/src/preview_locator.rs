use super::*;
use crate::state::Message;
use iced::advanced::widget::operation::{Outcome, Scrollable};
use iced::widget::{Id, operation};

struct Locate {
    offset: usize,
    target: usize,
    first_line: String,
    inside: bool,
    top: f32,
    found: Option<f32>,
}

impl Operation<f32> for Locate {
    fn scrollable(
        &mut self,
        id: Option<&Id>,
        bounds: Rectangle,
        _: Rectangle,
        _: Vector,
        _: &mut dyn Scrollable,
    ) {
        if id == Some(&Id::new("preview-rendered")) {
            self.inside = true;
            self.top = bounds.y;
        }
    }
    fn traverse(&mut self, visit: &mut dyn FnMut(&mut dyn Operation<f32>)) {
        if self.found.is_none() {
            visit(self);
        }
    }
    fn custom(&mut self, _: Option<&Id>, bounds: Rectangle, state: &mut dyn std::any::Any) {
        if !self.inside || self.found.is_some() || self.target == 0 {
            return;
        }
        let Some(block) = state.downcast_ref::<SelectableTextState>() else {
            return;
        };
        self.target -= 1;
        if self.target != 0 {
            return;
        }
        let Some(start) = self.match_start(&block.layout.plain_text) else {
            return;
        };
        let end = start + self.first_line.len();
        let rects = block.layout.selection_rects(start, end);
        let local = rects.first().map_or(0., |r| r.1);
        self.found = Some((bounds.y - self.top + local - 32.).max(0.));
        if let Ok(mut selection) = selection_coordinator().lock() {
            selection.set_exact(
                block.id,
                bounds.position(),
                bounds,
                start,
                end,
                self.first_line.clone(),
            );
        }
    }
    fn finish(&self) -> Outcome<f32> {
        self.found.map_or(Outcome::None, Outcome::Some)
    }
}

impl Locate {
    fn match_start(&self, line: &str) -> Option<usize> {
        line.get(self.offset..)?
            .starts_with(&self.first_line)
            .then_some(self.offset)
    }
}

pub(crate) fn reveal_preview_block(
    target: usize,
    offset: usize,
    text: String,
) -> iced::Task<Message> {
    let first_line = text.lines().next().unwrap_or_default().to_owned();
    iced_runtime::task::widget(Locate {
        offset,
        target,
        first_line,
        inside: false,
        top: 0.,
        found: None,
    })
    .then(|y| operation::scroll_to("preview-rendered", operation::AbsoluteOffset { x: 0., y }))
}

#[test]
fn preview_comments_same_sentence_repeated_phrase() {
    let loc = Locate {
        offset: "复核后再".len(),
        target: 1,
        first_line: "复核".into(),
        inside: false,
        top: 0.,
        found: None,
    };
    assert_eq!(loc.match_start("复核后再复核"), Some(12));
    assert_eq!(loc.match_start("复核后再确认"), None);
    assert_eq!(loc.match_start("复核"), None);
}
