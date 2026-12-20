//! Export three real, constant-pressure charcoal strokes for inspecting nib rotation.
use rust_design::{BrushPresetId, Rgba8, TiledBitmap, raster::AngleProfile};

fn main() -> anyhow::Result<()> {
    let output = std::env::args().nth(1).expect("supply an output PNG path");
    let mut paper = TiledBitmap::default();
    let mut brush = BrushPresetId::CharcoalPencil.default_settings();
    brush.radius = 28.0;
    brush.roundness = 0.19;
    brush.opacity = 0.32;
    brush.angle_deg = 0.0;
    brush.taper = false;
    brush.spacing = 0.09;
    brush.scatter = 0.0;
    let profile = AngleProfile::new(vec![
        [0., 0.], [0.18, 78.], [0.36, 12.], [0.54, 54.], [0.7, 0.], [0.9, 88.], [1., 35.],
    ])?;
    for (y, turn, curve) in [(56., 0., None), (168., 90., None), (280., 0., Some(&profile))] {
        brush.turn_deg = turn;
        paper.stroke_path_with_profiles(
            &[[50., y], [1070., y]], &brush, None, Rgba8::BLACK, false, false, None, curve,
        );
        let widths: Vec<_> = [78, 234, 418, 560, 764, 970, 1042].map(|x| {
            (-36..=36).filter(|dy| paper.alpha_at(x as f32, y + *dy as f32) > 18).count()
        }).to_vec();
        println!("y={y}: {widths:?}");
    }
    image::RgbImage::from_fn(1120, 336, |x, y| {
        let opacity = paper.alpha_at(x as f32, y as f32) as f32 / 255.;
        image::Rgb([248., 246., 240.].map(|bg| (bg * (1. - opacity) + 48. * opacity) as u8))
    }).save(output)?;
    Ok(())
}
