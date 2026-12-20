//! Export the five flow shapes and the three ink responses using real raster strokes.
use rust_design::{BrushPresetId, FlowShape, Rgba8, TiledBitmap};

fn main() -> anyhow::Result<()> {
    let output = std::env::args().nth(1).expect("supply an output PNG path");
    let mut paper = TiledBitmap::new();
    let mut brush = BrushPresetId::FlowLine.default_settings();
    brush.radius = 22.0;
    for (i, shape) in FlowShape::ALL.into_iter().enumerate() {
        let y = 62. + 100. * i as f32;
        brush.flow = shape.profile();
        for (col, ink) in [0., 0.85, -0.75].into_iter().enumerate() {
            brush.flow.ink = ink;
            let x = 28. + 400. * col as f32;
            let points: Vec<_> = (0..=100).map(|i| {
                let t = i as f32 / 100.;
                [x + 344. * t, y - 110. * t * (1. - t)]
            }).collect();
            paper.stroke_path_with_brush(&points, &brush, Rgba8::BLACK, false);
        }
    }
    brush.flow = FlowShape::Leaf.profile();
    let mut sample = TiledBitmap::new();
    sample.stroke_path_with_brush(&[[50., 32.], [1050., 32.]], &brush, Rgba8::BLACK, false);
    let widths = (0..=10).map(|i| {
        (0..64).filter(|y| sample.alpha_at((50 + 100 * i) as f32, *y as f32) >= 128).count()
    }).collect::<Vec<_>>();
    println!("Leaf widths at 10% intervals: {widths:?}");
    image::RgbImage::from_fn(1200, 500, |x, y| {
        let a = paper.alpha_at(x as f32, y as f32) as f32 / 255.;
        image::Rgb([248., 246., 240.].map(|bg| (bg * (1. - a) + 43. * a) as u8))
    }).save(output)?;
    Ok(())
}
