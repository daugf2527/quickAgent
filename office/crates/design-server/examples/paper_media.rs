//! Render identical graphite and wash studies on two revisions of the brush engine.
//! cargo run -p rust-design --example paper_media -- study.png [previous.png comparison.png]
use rust_design::{BrushPresetId, Rgba8, TILE_SIZE, TiledBitmap, raster::PressureProfile};
use image::{Rgb, RgbImage};

fn main() -> anyhow::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    anyhow::ensure!(matches!(args.len(), 1 | 3), "supply output.png [previous.png comparison.png]");
    let mut sheet = TiledBitmap::new();
    let mut pencil = BrushPresetId::CharcoalPencil.default_settings();
    let graphite = Rgba8::new(43, 39, 41, 255);
    pencil.grain = 0.82;
    pencil.radius = 38.;
    pencil.opacity = 0.56;
    pencil.scatter = 0.025;
    pencil.taper = false;
    let ramp = PressureProfile::new(vec![[0., 0.16], [0.84, 1.], [1., 0.93]])?;
    sheet.stroke_path_with_dynamics(
        &[[45., 83.], [291., 59.], [600., 71.]], &pencil, None, graphite, false, false, Some(&ramp),
    );
    // One set of overlapping side strokes; a second oblique pass over the right half.
    pencil.radius = 8.;
    pencil.opacity = 0.23;
    pencil.scatter = 0.09;
    pencil.taper = true;
    for j in 0..86 {
        let x = 44. + 6. * j as f32;
        let y = 243. + 5. * (x * 0.13).sin();
        sheet.stroke_path_with_brush(&[[x, y], [x+39., 171.], [x+68., 117.]], &pencil, graphite, false);
    }
    for j in 0..40 {
        let x = 316. + 6. * j as f32;
        sheet.stroke_path_with_brush(&[[x, 119.], [x+14., 172.], [x+44., 243.]], &pencil, graphite, false);
    }
    let mut wash = BrushPresetId::Watercolor.default_settings();
    wash.grain = 0.48;
    wash.scatter = 0.;
    wash.opacity = 0.74;
    wash.radius = 82.;
    wash.wet_mix = 0.94;
    let mut paint = |points: &[[f32; 2]], c: [u8; 3]| {
        sheet.stroke_path_with_brush(points, &wash, Rgba8::new(c[0], c[1], c[2], 255), false);
    };
    paint(&[[124., 391.], [252., 353.], [313., 369.]], [10, 157, 155]);
    paint(&[[537., 381.], [430., 371.], [319., 401.]], [37, 55, 165]);
    paint(&[[120., 582.], [236., 560.], [330., 571.]], [253, 167, 10]);
    paint(&[[530., 543.], [438., 560.], [316., 565.]], [204, 15, 66]);
    let paper = Rgb([250, 248, 241]);
    let image = RgbImage::from_fn(660, 700, |x, y| {
        let (x, y) = (x as i32, y as i32);
        let Some(tile) = sheet.tiles.get(&(x / TILE_SIZE, y / TILE_SIZE)) else { return paper };
        let idx = ((y % TILE_SIZE) * TILE_SIZE + x % TILE_SIZE) as usize * 4;
        let alpha = tile[idx+3] as f32 / 255.;
        Rgb(std::array::from_fn(|i| (paper.0[i] as f32 * (1.-alpha) + tile[idx+i] as f32 * alpha).round() as u8))
    });
    image.save(&args[0])?;
    if args.len() == 3 {
        let prev = image::open(&args[1])?.to_rgb8();
        anyhow::ensure!(prev.dimensions() == image.dimensions(), "mismatched study sizes");
        let mut pair = RgbImage::from_pixel(1323, 700, Rgb([206, 201, 190]));
        image::imageops::replace(&mut pair, &prev, 0, 0);
        image::imageops::replace(&mut pair, &image, 663, 0);
        pair.save(&args[2])?;
    }
    Ok(())
}
