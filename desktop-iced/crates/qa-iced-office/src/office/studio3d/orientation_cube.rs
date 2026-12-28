//! Thin Studio 3D wrapper around the shared `qa_3d_iced::OrientationCube`.

use iced::widget::canvas;
use iced::{Point, Rectangle};
use qa_3d_core::{Camera3D, StandardView};
use qa_3d_iced::CubeLabels;

#[derive(Debug, Clone, Copy, Default)]
pub(super) struct OrientationCube(qa_3d_iced::OrientationCube);

impl OrientationCube {
    pub fn new(camera: Camera3D) -> Self {
        Self(
            qa_3d_iced::OrientationCube::new(camera)
                .with_labels(CubeLabels::CHINESE)
                .with_font(crate::views::semibold_font()),
        )
    }

    pub fn contains_region(image: Rectangle, pt: Point) -> bool {
        qa_3d_iced::OrientationCube::default().contains_region(image, pt)
    }

    pub fn hit(&self, image: Rectangle, pt: Point) -> Option<StandardView> {
        self.0.hit(image, pt)
    }

    pub fn draw(&self, frame: &mut canvas::Frame, image: Rectangle, hovered: Option<StandardView>) {
        self.0.draw(frame, image, hovered);
    }
}
