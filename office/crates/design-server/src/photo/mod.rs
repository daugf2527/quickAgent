//! Pure-Rust deterministic Photoshop-grade photo processing engine:
//! - Non-destructive Camera Raw color grading (`grade`)
//! - GrabCut + RGB Guided-Filter fur-preserving subject matting (`matte`)
//! - Foreground-bleed-free depth-of-field lens bokeh blur (`bokeh`)
//! - Criminisi priority-driven exemplar content-aware fill + Poisson seamless clone stamp (`inpaint`)
//! - Lossless artboard & photo cropping (`crop_document`)

pub mod bokeh;
pub mod color_pro;
pub mod genfill;
pub mod grade;
pub mod inpaint;
pub mod liquify;
pub mod matte;
pub mod perspective;
pub mod retouch;

use crate::model::{DesignDocument, NodeKind};
use anyhow::{Context, Result, ensure};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::{Deserialize, Serialize};
use std::io::Cursor;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PhotoAdjustments {
    /// EV exposure shift (`-2.0..=2.0`).
    #[serde(default)]
    pub exposure: f32,
    /// S-curve contrast (`-1.0..=1.0`).
    #[serde(default)]
    pub contrast: f32,
    /// Highlight recovery / boost (`-1.0..=1.0`).
    #[serde(default)]
    pub highlights: f32,
    /// Shadow lift / deepen (`-1.0..=1.0`).
    #[serde(default)]
    pub shadows: f32,
    /// White balance warmth (`-1.0` cool .. `+1.0` warm golden).
    #[serde(default)]
    pub temperature: f32,
    /// Green-magenta tint (`-1.0..=1.0`).
    #[serde(default)]
    pub tint: f32,
    /// Color saturation / vibrance (`-1.0..=1.0`).
    #[serde(default)]
    pub saturation: f32,
    /// Local mid-tone contrast (`0.0..=1.0`).
    #[serde(default)]
    pub clarity: f32,
    /// Fine detail / fur unsharp mask (`0.0..=1.5`).
    #[serde(default)]
    pub sharpen: f32,
    /// Smooth elliptical edge vignette (`0.0..=1.0`).
    #[serde(default)]
    pub vignette: f32,
}

impl Default for PhotoAdjustments {
    fn default() -> Self {
        Self {
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            temperature: 0.0,
            tint: 0.0,
            saturation: 0.0,
            clarity: 0.0,
            sharpen: 0.0,
            vignette: 0.0,
        }
    }
}

impl PhotoAdjustments {
    pub fn is_identity(&self) -> bool {
        self.exposure.abs() < 1e-4
            && self.contrast.abs() < 1e-4
            && self.highlights.abs() < 1e-4
            && self.shadows.abs() < 1e-4
            && self.temperature.abs() < 1e-4
            && self.tint.abs() < 1e-4
            && self.saturation.abs() < 1e-4
            && self.clarity.abs() < 1e-4
            && self.sharpen.abs() < 1e-4
            && self.vignette.abs() < 1e-4
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct RgbaImageBuf {
    pub width: u32,
    pub height: u32,
    /// Straight RGBA8 pixel buffer (`width * height * 4`).
    pub data: Vec<u8>,
}

impl RgbaImageBuf {
    pub fn new(width: u32, height: u32) -> Self {
        Self {
            width,
            height,
            data: vec![0u8; (width as usize) * (height as usize) * 4],
        }
    }

    pub fn from_encoded_bytes(bytes: &[u8]) -> Result<Self> {
        let img = image::load_from_memory(bytes)
            .context("failed to decode image (supported: PNG/JPEG/WebP/GIF)")?
            .to_rgba8();
        let (width, height) = img.dimensions();
        ensure!(width > 0 && height > 0, "decoded image has zero dimensions");
        Ok(Self {
            width,
            height,
            data: img.into_raw(),
        })
    }

    pub fn from_png_base64(b64: &str) -> Result<Self> {
        let raw = STANDARD.decode(b64.trim()).context("invalid base64 PNG")?;
        Self::from_encoded_bytes(&raw)
    }

    pub fn to_png_bytes(&self) -> Result<Vec<u8>> {
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(Cursor::new(&mut buf), self.width, self.height);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header()?;
            w.write_image_data(&self.data)?;
        }
        Ok(buf)
    }

    pub fn to_png_base64(&self) -> Result<String> {
        Ok(STANDARD.encode(self.to_png_bytes()?))
    }

    /// Encode a single-channel alpha mask (`width * height`) as grayscale PNG base64.
    pub fn mask_to_png_base64(width: u32, height: u32, mask: &[u8]) -> Result<String> {
        ensure!(mask.len() == (width as usize) * (height as usize));
        let mut buf = Vec::new();
        {
            let mut enc = png::Encoder::new(Cursor::new(&mut buf), width, height);
            enc.set_color(png::ColorType::Grayscale);
            enc.set_depth(png::BitDepth::Eight);
            let mut w = enc.write_header()?;
            w.write_image_data(mask)?;
        }
        Ok(STANDARD.encode(buf))
    }

    /// Decode a grayscale or RGBA mask PNG base64 into a single-channel `0..=255` alpha slice.
    pub fn mask_from_png_base64(b64: &str) -> Result<(u32, u32, Vec<u8>)> {
        let raw = STANDARD.decode(b64.trim()).context("invalid mask base64")?;
        let img = image::load_from_memory(&raw)
            .context("failed to decode mask PNG")?
            .to_luma8();
        let (w, h) = img.dimensions();
        Ok((w, h, img.into_raw()))
    }

    #[inline]
    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let cx = x.min(self.width.saturating_sub(1)) as usize;
        let cy = y.min(self.height.saturating_sub(1)) as usize;
        let i = (cy * self.width as usize + cx) * 4;
        [self.data[i], self.data[i + 1], self.data[i + 2], self.data[i + 3]]
    }

    #[inline]
    pub fn set_pixel(&mut self, x: u32, y: u32, px: [u8; 4]) {
        if x < self.width && y < self.height {
            let i = ((y as usize) * (self.width as usize) + (x as usize)) * 4;
            self.data[i..i + 4].copy_from_slice(&px);
        }
    }

    pub fn crop(&self, x: u32, y: u32, w: u32, h: u32) -> Self {
        let x0 = x.min(self.width.saturating_sub(1));
        let y0 = y.min(self.height.saturating_sub(1));
        let cw = w.max(1).min(self.width.saturating_sub(x0));
        let ch = h.max(1).min(self.height.saturating_sub(y0));
        let mut out = Self::new(cw, ch);
        let src_stride = (self.width as usize) * 4;
        let dst_stride = (cw as usize) * 4;
        for row in 0..ch as usize {
            let s0 = (y0 as usize + row) * src_stride + (x0 as usize) * 4;
            let d0 = row * dst_stride;
            out.data[d0..d0 + dst_stride].copy_from_slice(&self.data[s0..s0 + dst_stride]);
        }
        out
    }

    pub fn resize_max_edge(&self, max_edge: u32) -> Self {
        let longest = self.width.max(self.height);
        if longest <= max_edge || max_edge == 0 {
            return self.clone();
        }
        let scale = max_edge as f32 / longest as f32;
        let nw = ((self.width as f32 * scale).round() as u32).max(1);
        let nh = ((self.height as f32 * scale).round() as u32).max(1);
        let Some(rgba_img) = image::RgbaImage::from_raw(self.width, self.height, self.data.clone())
        else {
            return self.clone();
        };
        let resized =
            image::imageops::resize(&rgba_img, nw, nh, image::imageops::FilterType::Lanczos3);
        Self {
            width: nw,
            height: nh,
            data: resized.into_raw(),
        }
    }
}

/// Crop a single-channel mask buffer cleanly to match a cropped photo.
pub fn crop_mask(src_w: u32, src_h: u32, mask: &[u8], x: u32, y: u32, w: u32, h: u32) -> Vec<u8> {
    let x0 = x.min(src_w.saturating_sub(1));
    let y0 = y.min(src_h.saturating_sub(1));
    let cw = w.max(1).min(src_w.saturating_sub(x0));
    let ch = h.max(1).min(src_h.saturating_sub(y0));
    let mut out = vec![0u8; (cw as usize) * (ch as usize)];
    for row in 0..ch as usize {
        let s0 = (y0 as usize + row) * (src_w as usize) + (x0 as usize);
        let d0 = row * (cw as usize);
        out[d0..d0 + cw as usize].copy_from_slice(&mask[s0..s0 + cw as usize]);
    }
    out
}

/// Crop the document artboard to `[cx, cy, cw, ch]` in artboard space, translating all layers
/// and physically trimming `NodeKind::Image` layers that span the crop box for clean lossless export.
pub fn crop_document(doc: &mut DesignDocument, cx: f32, cy: f32, cw: f32, ch: f32) -> Result<()> {
    let cw = cw.clamp(16.0, 8192.0);
    let ch = ch.clamp(16.0, 8192.0);
    doc.artboard.width = cw;
    doc.artboard.height = ch;

    for node in &mut doc.layers {
        if let NodeKind::Image {
            x,
            y,
            width,
            height,
            png_base64,
            img_width,
            img_height,
            mask_png_base64,
            ..
        } = &mut node.kind
        {
            // Compute intersection between crop box and this image layer in artboard space
            let ix0 = cx.max(*x);
            let iy0 = cy.max(*y);
            let ix1 = (cx + cw).min(*x + *width);
            let iy1 = (cy + ch).min(*y + *height);
            if ix1 > ix0 + 1.0 && iy1 > iy0 + 1.0 && *width > 1.0 && *height > 1.0 {
                let sx = *img_width as f32 / *width;
                let sy = *img_height as f32 / *height;
                let px0 = ((ix0 - *x) * sx).floor().max(0.0) as u32;
                let py0 = ((iy0 - *y) * sy).floor().max(0.0) as u32;
                let pw = ((ix1 - ix0) * sx).round().max(1.0) as u32;
                let ph = ((iy1 - iy0) * sy).round().max(1.0) as u32;
                if let Ok(buf) = RgbaImageBuf::from_png_base64(png_base64) {
                    let cropped = buf.crop(px0, py0, pw, ph);
                    if let Ok(b64) = cropped.to_png_base64() {
                        *png_base64 = b64;
                        if let Some(mb64) = mask_png_base64.as_ref()
                            && let Ok((mw, mh, mdata)) = RgbaImageBuf::mask_from_png_base64(mb64)
                            && mw == buf.width
                            && mh == buf.height
                        {
                            let cm = crop_mask(mw, mh, &mdata, px0, py0, cropped.width, cropped.height);
                            if let Ok(new_mb64) =
                                RgbaImageBuf::mask_to_png_base64(cropped.width, cropped.height, &cm)
                            {
                                *mask_png_base64 = Some(new_mb64);
                            }
                        }
                        *img_width = cropped.width;
                        *img_height = cropped.height;
                        *x = ix0 - cx;
                        *y = iy0 - cy;
                        *width = ix1 - ix0;
                        *height = iy1 - iy0;
                        continue;
                    }
                }
            }
            *x -= cx;
            *y -= cy;
        } else {
            node.translate(-cx, -cy);
        }
    }
    Ok(())
}

/// Helper: rasterize polygon(s) and/or brush strokes into a `0 / 255` pixel mask of size `(w, h)`.
pub fn rasterize_regions_mask(
    w: u32,
    h: u32,
    polygons: &[Vec<[f32; 2]>],
    strokes: &[(Vec<[f32; 2]>, f32)],
    rects: &[[f32; 4]],
) -> Vec<u8> {
    let mut mask = vec![0u8; (w as usize) * (h as usize)];
    // 1. Axis-aligned rects
    for &[rx, ry, rw, rh] in rects {
        let x0 = rx.floor().max(0.0) as u32;
        let y0 = ry.floor().max(0.0) as u32;
        let x1 = (rx + rw).ceil().min(w as f32) as u32;
        let y1 = (ry + rh).ceil().min(h as f32) as u32;
        for y in y0..y1 {
            let row = (y as usize) * (w as usize);
            for x in x0..x1 {
                mask[row + x as usize] = 255;
            }
        }
    }
    // 2. Scanline fill for polygons
    for poly in polygons {
        if poly.len() < 3 {
            continue;
        }
        let mut min_y = f32::MAX;
        let mut max_y = f32::MIN;
        for p in poly {
            min_y = min_y.min(p[1]);
            max_y = max_y.max(p[1]);
        }
        let y0 = min_y.floor().max(0.0) as u32;
        let y1 = max_y.ceil().min(h as f32) as u32;
        let mut xs = Vec::new();
        for y in y0..y1 {
            let fy = y as f32 + 0.5;
            xs.clear();
            let n = poly.len();
            for i in 0..n {
                let a = poly[i];
                let b = poly[(i + 1) % n];
                if (a[1] <= fy && b[1] > fy) || (b[1] <= fy && a[1] > fy) {
                    let t = (fy - a[1]) / (b[1] - a[1]);
                    xs.push(a[0] + t * (b[0] - a[0]));
                }
            }
            xs.sort_by(|a, b| a.total_cmp(b));
            let row = (y as usize) * (w as usize);
            for pair in xs.chunks_exact(2) {
                let sx0 = pair[0].floor().max(0.0) as u32;
                let sx1 = pair[1].ceil().min(w as f32) as u32;
                for x in sx0..sx1 {
                    mask[row + x as usize] = 255;
                }
            }
        }
    }
    // 3. Thick capsule strokes
    for (pts, radius) in strokes {
        let r = radius.max(1.0);
        let r2 = r * r;
        let stamp = |mask: &mut [u8], cx: f32, cy: f32| {
            let x0 = (cx - r).floor().max(0.0) as u32;
            let y0 = (cy - r).floor().max(0.0) as u32;
            let x1 = (cx + r).ceil().min(w as f32) as u32;
            let y1 = (cy + r).ceil().min(h as f32) as u32;
            for y in y0..y1 {
                let dy = y as f32 + 0.5 - cy;
                let row = (y as usize) * (w as usize);
                for x in x0..x1 {
                    let dx = x as f32 + 0.5 - cx;
                    if dx * dx + dy * dy <= r2 {
                        mask[row + x as usize] = 255;
                    }
                }
            }
        };
        if pts.len() == 1 {
            stamp(&mut mask, pts[0][0], pts[0][1]);
        } else {
            for seg in pts.windows(2) {
                let d = ((seg[1][0] - seg[0][0]).powi(2) + (seg[1][1] - seg[0][1]).powi(2)).sqrt();
                let steps = ((d / (r * 0.35).max(1.0)).ceil() as usize).max(1);
                for s in 0..=steps {
                    let t = s as f32 / steps as f32;
                    stamp(
                        &mut mask,
                        seg[0][0] + (seg[1][0] - seg[0][0]) * t,
                        seg[0][1] + (seg[1][1] - seg[0][1]) * t,
                    );
                }
            }
        }
    }
    mask
}
