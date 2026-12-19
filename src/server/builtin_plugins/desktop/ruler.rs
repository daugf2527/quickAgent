//! Precision offscreen pixel ruler, subtle grid, and crop/zoom renderer for desktop captures.
use anyhow::{Result, ensure};
use image::{ImageFormat, ImageReader, Rgba, RgbaImage};
use std::io::Cursor;

pub(super) const DEFAULT_STEP: u32 = 100;
pub(super) const RULER_LEFT: u32 = 42;
pub(super) const RULER_TOP: u32 = 22;

/// Crisp 5x7 bitmap font for digits 0-9.
const DIGITS_5X7: [[u8; 7]; 10] = [
    [0x0E, 0x11, 0x13, 0x15, 0x19, 0x11, 0x0E], // 0
    [0x04, 0x0C, 0x04, 0x04, 0x04, 0x04, 0x0E], // 1
    [0x0E, 0x11, 0x01, 0x06, 0x08, 0x10, 0x1F], // 2
    [0x1F, 0x02, 0x04, 0x06, 0x01, 0x11, 0x0E], // 3
    [0x02, 0x06, 0x0A, 0x12, 0x1F, 0x02, 0x02], // 4
    [0x1F, 0x10, 0x1E, 0x01, 0x01, 0x11, 0x0E], // 5
    [0x06, 0x08, 0x10, 0x1E, 0x11, 0x11, 0x0E], // 6
    [0x1F, 0x01, 0x02, 0x04, 0x08, 0x08, 0x08], // 7
    [0x0E, 0x11, 0x11, 0x0E, 0x11, 0x11, 0x0E], // 8
    [0x0E, 0x11, 0x11, 0x0F, 0x01, 0x02, 0x0C], // 9
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct CropRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct RenderOptions {
    pub crop: Option<CropRect>,
    pub zoom: u32,
    pub ruler: bool,
    pub step_px: Option<u32>,
}

impl Default for RenderOptions {
    fn default() -> Self {
        Self {
            crop: None,
            zoom: 1,
            ruler: true,
            step_px: None,
        }
    }
}

pub(super) struct RenderedCapture {
    pub png_bytes: Vec<u8>,
    pub orig_width: u32,
    pub orig_height: u32,
    pub crop: CropRect,
    pub zoom: u32,
    pub ruler: bool,
    pub step_px: u32,
    pub image_width: u32,
    pub image_height: u32,
}

pub(super) fn decode_png(bytes: &[u8]) -> Result<RgbaImage> {
    ensure!(
        bytes.len() <= crate::media::visual_artifacts::MAX_ORIGINAL_BYTES,
        "desktop capture exceeds image budget"
    );
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(16384);
    limits.max_image_height = Some(16384);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?.into_rgba8())
}

pub(super) fn choose_step(crop_w: u32, crop_h: u32, zoom: u32, explicit: Option<u32>) -> u32 {
    if let Some(step) = explicit {
        return step.clamp(10, 500);
    }
    let span = crop_w.max(crop_h);
    if zoom >= 3 || span <= 260 {
        25
    } else if zoom == 2 || span <= 520 {
        50
    } else {
        DEFAULT_STEP
    }
}

pub(super) fn clamp_crop(img_w: u32, img_h: u32, crop: Option<CropRect>) -> Result<CropRect> {
    ensure!(img_w > 0 && img_h > 0, "empty capture image");
    match crop {
        None => Ok(CropRect {
            x: 0,
            y: 0,
            width: img_w,
            height: img_h,
        }),
        Some(c) => {
            ensure!(c.width > 0 && c.height > 0, "crop width/height must be positive");
            let x = c.x.min(img_w.saturating_sub(1));
            let y = c.y.min(img_h.saturating_sub(1));
            let width = c.width.min(img_w - x).max(1);
            let height = c.height.min(img_h - y).max(1);
            Ok(CropRect {
                x,
                y,
                width,
                height,
            })
        }
    }
}

/// Render an offscreen PNG with optional crop, crisp nearest-neighbor zoom,
/// and dark-slate pixel rulers + subtle guide grid labeled in ORIGINAL window-relative pixels.
pub(super) fn render(source: &RgbaImage, opts: RenderOptions) -> Result<RenderedCapture> {
    let (orig_width, orig_height) = source.dimensions();
    let crop = clamp_crop(orig_width, orig_height, opts.crop)?;
    let zoom = opts.zoom.clamp(1, 4);
    let step_px = choose_step(crop.width, crop.height, zoom, opts.step_px);

    let content_w = crop.width.checked_mul(zoom).ok_or_else(|| anyhow::anyhow!("image width overflow"))?;
    let content_h = crop.height.checked_mul(zoom).ok_or_else(|| anyhow::anyhow!("image height overflow"))?;
    ensure!(content_w <= 8192 && content_h <= 8192, "zoomed capture exceeds 8192px limit");

    let (margin_l, margin_t) = if opts.ruler {
        (RULER_LEFT, RULER_TOP)
    } else {
        (0, 0)
    };
    let out_w = content_w + margin_l;
    let out_h = content_h + margin_t;

    let mut canvas = RgbaImage::from_pixel(out_w, out_h, Rgba([22, 27, 34, 255]));

    // Copy cropped pixels with crisp nearest-neighbor zoom.
    for sy in 0..crop.height {
        for sx in 0..crop.width {
            let px = *source.get_pixel(crop.x + sx, crop.y + sy);
            let base_x = margin_l + sx * zoom;
            let base_y = margin_t + sy * zoom;
            for zy in 0..zoom {
                for zx in 0..zoom {
                    canvas.put_pixel(base_x + zx, base_y + zy, px);
                }
            }
        }
    }

    if opts.ruler {
        draw_rulers_and_grid(&mut canvas, crop, zoom, step_px, margin_l, margin_t);
    }

    let mut output = Cursor::new(Vec::new());
    image::DynamicImage::ImageRgba8(canvas).write_to(&mut output, ImageFormat::Png)?;
    let png_bytes = output.into_inner();
    ensure!(
        png_bytes.len() <= crate::media::visual_artifacts::MAX_ORIGINAL_BYTES,
        "rendered ruler PNG exceeds image budget"
    );

    Ok(RenderedCapture {
        png_bytes,
        orig_width,
        orig_height,
        crop,
        zoom,
        ruler: opts.ruler,
        step_px,
        image_width: out_w,
        image_height: out_h,
    })
}

fn draw_rulers_and_grid(
    canvas: &mut RgbaImage,
    crop: CropRect,
    zoom: u32,
    step_px: u32,
    margin_l: u32,
    margin_t: u32,
) {
    let (out_w, out_h) = canvas.dimensions();

    // Ruler separator borders
    for x in 0..out_w {
        put_solid(canvas, x, margin_t.saturating_sub(1), [68, 76, 86]);
    }
    for y in 0..out_h {
        put_solid(canvas, margin_l.saturating_sub(1), y, [68, 76, 86]);
    }

    let minor_step = (step_px / 5).max(5);

    // Horizontal ticks & vertical subtle guide lines (X axis)
    let first_x_minor = ((crop.x + minor_step - 1) / minor_step) * minor_step;
    let end_x = crop.x + crop.width;
    let mut ox = first_x_minor;
    while ox < end_x {
        let cx = margin_l + (ox - crop.x) * zoom;
        let is_major = ox % step_px == 0;
        let is_half = !is_major && (step_px % 2 == 0) && (ox % (step_px / 2) == 0);
        if is_major {
            // Major tick in top ruler
            for y in 2..margin_t {
                put_solid(canvas, cx, y, [88, 196, 255]);
            }
            // Subtle vertical guide line across image
            for y in margin_t..out_h {
                blend(canvas, cx, y, [0, 210, 255], 68);
            }
            // Numeric label in original pixel coordinates
            draw_number(canvas, cx.saturating_add(3), 4, ox, [240, 246, 252]);
        } else if is_half {
            for y in margin_t.saturating_sub(9)..margin_t {
                put_solid(canvas, cx, y, [139, 148, 158]);
            }
            // Faint dashed halfway guide
            for y in (margin_t..out_h).step_by(4) {
                blend(canvas, cx, y, [0, 210, 255], 34);
            }
        } else {
            for y in margin_t.saturating_sub(5)..margin_t {
                put_solid(canvas, cx, y, [110, 118, 129]);
            }
        }
        ox += minor_step;
    }

    // Vertical ticks & horizontal subtle guide lines (Y axis)
    let first_y_minor = ((crop.y + minor_step - 1) / minor_step) * minor_step;
    let end_y = crop.y + crop.height;
    let mut oy = first_y_minor;
    while oy < end_y {
        let cy = margin_t + (oy - crop.y) * zoom;
        let is_major = oy % step_px == 0;
        let is_half = !is_major && (step_px % 2 == 0) && (oy % (step_px / 2) == 0);
        if is_major {
            // Major tick in left ruler
            for x in margin_l.saturating_sub(8)..margin_l {
                put_solid(canvas, x, cy, [88, 196, 255]);
            }
            // Subtle horizontal guide line across image
            for x in margin_l..out_w {
                blend(canvas, x, cy, [0, 210, 255], 68);
            }
            // Numeric label right-aligned inside left ruler
            let digits = oy.to_string();
            let text_w = digits.len() as u32 * 6;
            let lx = margin_l.saturating_sub(10).saturating_sub(text_w).max(2);
            let ly = cy.saturating_add(2).min(out_h.saturating_sub(9));
            draw_number(canvas, lx, ly, oy, [240, 246, 252]);
        } else if is_half {
            for x in margin_l.saturating_sub(6)..margin_l {
                put_solid(canvas, x, cy, [139, 148, 158]);
            }
            for x in (margin_l..out_w).step_by(4) {
                blend(canvas, x, cy, [0, 210, 255], 34);
            }
        } else {
            for x in margin_l.saturating_sub(4)..margin_l {
                put_solid(canvas, x, cy, [110, 118, 129]);
            }
        }
        oy += minor_step;
    }

    // Crisp intersection crosshairs at major grid crossings for quick eye-locking
    let first_x_major = ((crop.x + step_px - 1) / step_px) * step_px;
    let first_y_major = ((crop.y + step_px - 1) / step_px) * step_px;
    let mut mx = first_x_major;
    while mx < end_x {
        let cx = margin_l + (mx - crop.x) * zoom;
        let mut my = first_y_major;
        while my < end_y {
            let cy = margin_t + (my - crop.y) * zoom;
            for d in -3i32..=3i32 {
                if let Some(px) = cx.checked_add_signed(d)
                    && px >= margin_l
                    && px < out_w
                {
                    blend(canvas, px, cy, [255, 200, 64], 150);
                }
                if let Some(py) = cy.checked_add_signed(d)
                    && py >= margin_t
                    && py < out_h
                {
                    blend(canvas, cx, py, [255, 200, 64], 150);
                }
            }
            my += step_px;
        }
        mx += step_px;
    }
}

fn put_solid(image: &mut RgbaImage, x: u32, y: u32, rgb: [u8; 3]) {
    if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
        *pixel = Rgba([rgb[0], rgb[1], rgb[2], 255]);
    }
}

fn blend(image: &mut RgbaImage, x: u32, y: u32, rgb: [u8; 3], alpha: u16) {
    if let Some(pixel) = image.get_pixel_mut_checked(x, y) {
        *pixel = Rgba(std::array::from_fn(|i| {
            if i == 3 {
                pixel.0[i]
            } else {
                ((u16::from(pixel.0[i]) * (255 - alpha) + u16::from(rgb[i]) * alpha) / 255) as u8
            }
        }));
    }
}

fn draw_number(image: &mut RgbaImage, x: u32, y: u32, number: u32, rgb: [u8; 3]) {
    let digits = number.to_string();
    for (i, ch) in digits.bytes().enumerate() {
        let idx = (ch - b'0') as usize;
        let glyph = &DIGITS_5X7[idx];
        let gx = x + i as u32 * 6;
        for (row, &bits) in glyph.iter().enumerate() {
            for col in 0..5u32 {
                if (bits & (1 << (4 - col))) != 0 {
                    put_solid(image, gx + col, y + row as u32, rgb);
                }
            }
        }
    }
}
