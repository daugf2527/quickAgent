//! Photoshop-grade Subject Layer Extraction & AI Generative Fill Compositor.
//!
//! Architecture:
//! 1. `extract_subject_cutout`: splits a photo layer into an independent transparent RGBA
//!    foreground layer (100% original subject pixels preserved, subtle edge halo decontamination
//!    on semi-transparent fur/hair fringes) + an editable background layer underneath.
//! 2. `prepare_generative_fill`: builds an OpenAI `/images/edits`-compatible RGBA image +
//!    transparent-hole mask (`alpha = 0` inside fill selection, `alpha = 255` outside),
//!    optionally subtracting the subject matte and cropping a high-resolution context ROI.
//! 3. `composite_generative_fill`: takes the AI-generated image, resizes it to exact ROI
//!    dimensions, discards 100% of out-of-selection pixels, runs optional Poisson gradient-domain
//!    seamless blending to eliminate lighting/color seams, and hard-locks subject pixels.

use super::{RgbaImageBuf, crop_mask, inpaint::poisson_seamless_blend};
use crate::model::{DesignDocument, DesignNode, NodeKind};
use anyhow::{Result, ensure};

/// Prepared payload for an AI Generative Fill (`/images/edits`) call.
#[derive(Debug, Clone)]
pub struct GenFillPrepared {
    pub roi_x: u32,
    pub roi_y: u32,
    pub roi_w: u32,
    pub roi_h: u32,
    /// Full-image effective mask (`width * height`), `255` = fill, `0` = keep original.
    pub effective_mask: Vec<u8>,
    /// ROI-cropped binary/soft mask (`roi_w * roi_h`), `255` = fill, `0` = keep original.
    pub roi_mask: Vec<u8>,
    /// Encoded RGBA PNG of the source ROI to send as `image`.
    pub image_png: Vec<u8>,
    /// Encoded RGBA PNG mask where `alpha = 0` marks editable pixels (OpenAI `/images/edits` spec).
    pub mask_png: Vec<u8>,
    /// Number of pixels targeted for generative fill.
    pub fill_pixel_count: usize,
}

/// Extract a straight-RGBA transparent cutout of the subject using `subject_mask` (`0..=255`),
/// preserving 100% of interior subject pixels verbatim and gently pulling semi-transparent
/// fringe pixels toward nearby opaque subject color to avoid dark/colored background halos.
pub fn extract_subject_cutout(
    src: &RgbaImageBuf,
    subject_mask: &[u8],
    decontaminate_fringe: bool,
) -> Result<RgbaImageBuf> {
    let w = src.width as usize;
    let h = src.height as usize;
    ensure!(
        subject_mask.len() == w * h,
        "subject mask dimensions must match source image"
    );

    let mut out = RgbaImageBuf::new(src.width, src.height);
    for idx in 0..(w * h) {
        let a_mask = subject_mask[idx] as u32;
        let p = idx * 4;
        let orig_a = src.data[p + 3] as u32;
        let out_a = ((orig_a * a_mask + 127) / 255) as u8;
        out.data[p] = src.data[p];
        out.data[p + 1] = src.data[p + 1];
        out.data[p + 2] = src.data[p + 2];
        out.data[p + 3] = out_a;
    }

    if !decontaminate_fringe {
        return Ok(out);
    }

    // For semi-transparent edge pixels (fur/hair alpha in 12..235), blend RGB slightly toward
    // the average of nearby solid foreground pixels (alpha >= 235) within a 2px radius so
    // background colors don't leave a colored fringe when placed over a new/re-generated backdrop.
    let orig = out.data.clone();
    for y in 0..h {
        for x in 0..w {
            let idx = y * w + x;
            let a = orig[idx * 4 + 3];
            if a <= 12 || a >= 235 {
                continue;
            }
            let mut sum_r = 0u32;
            let mut sum_g = 0u32;
            let mut sum_b = 0u32;
            let mut cnt = 0u32;
            let y0 = y.saturating_sub(2);
            let y1 = (y + 2).min(h - 1);
            let x0 = x.saturating_sub(2);
            let x1 = (x + 2).min(w - 1);
            for ny in y0..=y1 {
                for nx in x0..=x1 {
                    let ni = (ny * w + nx) * 4;
                    if orig[ni + 3] >= 235 {
                        sum_r += orig[ni] as u32;
                        sum_g += orig[ni + 1] as u32;
                        sum_b += orig[ni + 2] as u32;
                        cnt += 1;
                    }
                }
            }
            if cnt > 0 {
                let fr = sum_r as f32 / cnt as f32;
                let fg = sum_g as f32 / cnt as f32;
                let fb = sum_b as f32 / cnt as f32;
                // Stronger decontamination on thinner edge pixels, zero on solid interior.
                let t = (1.0 - (a as f32 / 235.0)).clamp(0.0, 0.72);
                let p = idx * 4;
                out.data[p] = ((orig[p] as f32) * (1.0 - t) + fr * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out.data[p + 1] = ((orig[p + 1] as f32) * (1.0 - t) + fg * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
                out.data[p + 2] = ((orig[p + 2] as f32) * (1.0 - t) + fb * t)
                    .round()
                    .clamp(0.0, 255.0) as u8;
            }
        }
    }

    Ok(out)
}

/// Split a masked photo layer inside `doc` into:
/// - the existing background layer (kept underneath so background can be edited/inpainted freely),
/// - a new independent transparent foreground `NodeKind::Image` layer directly above it.
///
/// Returns `(subject_layer_id, background_layer_id)`.
pub fn split_subject_layer_in_doc(
    doc: &mut DesignDocument,
    layer_id: &str,
    subject_name: Option<&str>,
    decontaminate_fringe: bool,
) -> Result<(String, String)> {
    let idx = doc
        .layers
        .iter()
        .position(|n| n.id == layer_id)
        .ok_or_else(|| anyhow::anyhow!("photo layer `{layer_id}` not found"))?;

    let (
        x,
        y,
        width,
        height,
        png_b64,
        mask_b64,
        adjustments,
        orig_name,
        opacity,
        blend,
    ) = match &doc.layers[idx].kind {
        NodeKind::Image {
            x,
            y,
            width,
            height,
            png_base64,
            mask_png_base64,
            adjustments,
            ..
        } => {
            let mask_b64 = mask_png_base64
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .ok_or_else(|| {
                    anyhow::anyhow!(
                        "photo layer `{layer_id}` has no subject mask yet; call `design__build_mask` first"
                    )
                })?;
            (
                *x,
                *y,
                *width,
                *height,
                png_base64.clone(),
                mask_b64.to_owned(),
                adjustments.clone(),
                doc.layers[idx].name.clone(),
                doc.layers[idx].opacity,
                doc.layers[idx].blend_mode,
            )
        }
        _ => anyhow::bail!("layer `{layer_id}` is not a photo image layer"),
    };

    let src = RgbaImageBuf::from_png_base64(&png_b64)?;
    let (mw, mh, mask) = RgbaImageBuf::mask_from_png_base64(&mask_b64)?;
    ensure!(
        mw == src.width && mh == src.height,
        "subject mask dimensions ({mw}x{mh}) do not match photo ({}x{})",
        src.width,
        src.height
    );

    let cutout = extract_subject_cutout(&src, &mask, decontaminate_fringe)?;
    let cutout_b64 = cutout.to_png_base64()?;
    let fg_name = subject_name
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{orig_name} · 主体层"));

    let mut fg_node = DesignNode::new(
        fg_name,
        NodeKind::Image {
            x,
            y,
            width,
            height,
            png_base64: cutout_b64,
            img_width: cutout.width,
            img_height: cutout.height,
            mask_png_base64: Some(mask_b64.to_owned()),
            adjustments,
        },
    );
    let new_id = fg_node.id.clone();
    fg_node.opacity = opacity;
    fg_node.blend_mode = blend;

    // Insert directly above the background layer (end of `doc.layers` = top of stack).
    let insert_pos = (idx + 1).min(doc.layers.len());
    doc.layers.insert(insert_pos, fg_node);
    Ok((new_id, layer_id.to_owned()))
}

/// Prepare image + transparent-hole mask PNGs for an AI Generative Fill (`/images/edits`) call.
pub fn prepare_generative_fill(
    src: &RgbaImageBuf,
    raw_fill_mask: &[u8],
    subject_mask: Option<&[u8]>,
    protect_subject: bool,
    crop_roi: bool,
    roi_padding: u32,
) -> Result<GenFillPrepared> {
    let w = src.width as usize;
    let h = src.height as usize;
    ensure!(
        raw_fill_mask.len() == w * h,
        "fill mask length does not match source image"
    );

    let mut effective = raw_fill_mask.to_vec();
    if protect_subject
        && let Some(subj) = subject_mask
        && subj.len() == w * h
    {
        for i in 0..(w * h) {
            let keep = 255u32.saturating_sub(subj[i] as u32);
            effective[i] = ((effective[i] as u32 * keep + 127) / 255) as u8;
        }
    }

    let mut min_x = src.width;
    let mut min_y = src.height;
    let mut max_x = 0u32;
    let mut max_y = 0u32;
    let mut fill_pixel_count = 0usize;

    for y in 0..src.height {
        for x in 0..src.width {
            if effective[(y as usize) * w + (x as usize)] > 16 {
                min_x = min_x.min(x);
                min_y = min_y.min(y);
                max_x = max_x.max(x);
                max_y = max_y.max(y);
                fill_pixel_count += 1;
            }
        }
    }
    ensure!(
        fill_pixel_count > 0,
        "generative fill selection is empty (or completely covered by protected subject mask)"
    );

    let (roi_x, roi_y, roi_w, roi_h) = if crop_roi {
        let sel_w = max_x - min_x + 1;
        let sel_h = max_y - min_y + 1;
        let pad_x = roi_padding.max((sel_w / 2).clamp(64, 256));
        let pad_y = roi_padding.max((sel_h / 2).clamp(64, 256));
        let x0 = min_x.saturating_sub(pad_x);
        let y0 = min_y.saturating_sub(pad_y);
        let x1 = (max_x + 1 + pad_x).min(src.width);
        let y1 = (max_y + 1 + pad_y).min(src.height);
        (x0, y0, (x1 - x0).max(16), (y1 - y0).max(16))
    } else {
        (0, 0, src.width, src.height)
    };

    let roi_img = src.crop(roi_x, roi_y, roi_w, roi_h);
    let roi_mask = crop_mask(src.width, src.height, &effective, roi_x, roi_y, roi_w, roi_h);

    // OpenAI `/images/edits` mask convention:
    // RGBA PNG of identical size where `alpha == 0` marks the hole to regenerate
    // and `alpha == 255` marks pixels to preserve.
    let mut mask_rgba = RgbaImageBuf::new(roi_w, roi_h);
    for i in 0..((roi_w as usize) * (roi_h as usize)) {
        let p = i * 4;
        if roi_mask[i] > 16 {
            // Transparent hole -> regenerate
            mask_rgba.data[p] = 0;
            mask_rgba.data[p + 1] = 0;
            mask_rgba.data[p + 2] = 0;
            mask_rgba.data[p + 3] = 0;
        } else {
            // Opaque -> preserve context
            mask_rgba.data[p] = roi_img.data[p];
            mask_rgba.data[p + 1] = roi_img.data[p + 1];
            mask_rgba.data[p + 2] = roi_img.data[p + 2];
            mask_rgba.data[p + 3] = 255;
        }
    }

    Ok(GenFillPrepared {
        roi_x,
        roi_y,
        roi_w,
        roi_h,
        effective_mask: effective,
        roi_mask,
        image_png: roi_img.to_png_bytes()?,
        mask_png: mask_rgba.to_png_bytes()?,
        fill_pixel_count,
    })
}

/// Composite an AI-generated patch back into `base` **strictly inside `prepared.effective_mask`**.
///
/// Guarantees:
/// - Every pixel outside `effective_mask` remains 100% bit-identical to `base`.
/// - Optional Poisson gradient-domain blending matches lighting & white balance across boundaries.
/// - Optional `preserve_subject_mask` restores 100% of original subject pixels on top.
pub fn composite_generative_fill(
    base: &RgbaImageBuf,
    generated_bytes: &[u8],
    prepared: &GenFillPrepared,
    feather_px: u32,
    poisson_blend: bool,
    preserve_subject_mask: Option<&[u8]>,
) -> Result<RgbaImageBuf> {
    let decoded = RgbaImageBuf::from_encoded_bytes(generated_bytes)?;
    let patch_roi = if decoded.width == prepared.roi_w && decoded.height == prepared.roi_h {
        decoded
    } else {
        let rgba = image::RgbaImage::from_raw(decoded.width, decoded.height, decoded.data)
            .ok_or_else(|| anyhow::anyhow!("invalid decoded generative patch buffer"))?;
        let resized = image::imageops::resize(
            &rgba,
            prepared.roi_w,
            prepared.roi_h,
            image::imageops::FilterType::Lanczos3,
        );
        RgbaImageBuf {
            width: prepared.roi_w,
            height: prepared.roi_h,
            data: resized.into_raw(),
        }
    };

    let base_roi = base.crop(
        prepared.roi_x,
        prepared.roi_y,
        prepared.roi_w,
        prepared.roi_h,
    );

    let blended_roi = if poisson_blend {
        poisson_seamless_blend(
            &base_roi,
            &patch_roi,
            &prepared.roi_mask,
            180,
        )
    } else {
        patch_roi
    };

    // Build feathered blend weight strictly bounded by `roi_mask` so zero pixels outside
    // the selection are modified while the interior border transitions smoothly.
    let rw = prepared.roi_w as usize;
    let rh = prepared.roi_h as usize;
    let soft_alpha = if feather_px > 0 {
        let blurred = box_blur_mask(&prepared.roi_mask, rw, rh, feather_px.min(24) as usize);
        // Clamp to zero anywhere outside the original mask to preserve strict pixel isolation.
        blurred
            .into_iter()
            .zip(prepared.roi_mask.iter())
            .map(|(b, &orig)| if orig == 0 { 0 } else { b.min(orig) })
            .collect::<Vec<u8>>()
    } else {
        prepared.roi_mask.clone()
    };

    let mut out = base.clone();
    for ry in 0..rh {
        for rx in 0..rw {
            let a = soft_alpha[ry * rw + rx];
            if a == 0 {
                continue;
            }
            let gx = prepared.roi_x + rx as u32;
            let gy = prepared.roi_y + ry as u32;
            let src_px = blended_roi.pixel(rx as u32, ry as u32);
            let dst_px = out.pixel(gx, gy);
            let w_new = a as f32 / 255.0;
            let w_old = 1.0 - w_new;
            let mixed = [
                (dst_px[0] as f32 * w_old + src_px[0] as f32 * w_new).round().clamp(0.0, 255.0) as u8,
                (dst_px[1] as f32 * w_old + src_px[1] as f32 * w_new).round().clamp(0.0, 255.0) as u8,
                (dst_px[2] as f32 * w_old + src_px[2] as f32 * w_new).round().clamp(0.0, 255.0) as u8,
                dst_px[3],
            ];
            out.set_pixel(gx, gy, mixed);
        }
    }

    // Hard subject lock: ensure original subject pixels remain 100% untouched.
    if let Some(subj) = preserve_subject_mask
        && subj.len() == (base.width as usize) * (base.height as usize)
    {
        for i in 0..subj.len() {
            let sa = subj[i];
            if sa == 0 {
                continue;
            }
            let p = i * 4;
            if sa == 255 {
                out.data[p..p + 4].copy_from_slice(&base.data[p..p + 4]);
            } else {
                let wf = sa as f32 / 255.0;
                let wb = 1.0 - wf;
                for c in 0..3 {
                    out.data[p + c] = (out.data[p + c] as f32 * wb + base.data[p + c] as f32 * wf)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                }
            }
        }
    }

    Ok(out)
}

fn box_blur_mask(mask: &[u8], w: usize, h: usize, radius: usize) -> Vec<u8> {
    if radius == 0 || w == 0 || h == 0 {
        return mask.to_vec();
    }
    let mut tmp = vec![0.0f32; w * h];
    let mut out = vec![0u8; w * h];
    // Horizontal pass
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let x0 = x.saturating_sub(radius);
            let x1 = (x + radius).min(w - 1);
            let mut sum = 0u32;
            for nx in x0..=x1 {
                sum += mask[row + nx] as u32;
            }
            tmp[row + x] = sum as f32 / (x1 - x0 + 1) as f32;
        }
    }
    // Vertical pass
    for y in 0..h {
        let y0 = y.saturating_sub(radius);
        let y1 = (y + radius).min(h - 1);
        let denom = (y1 - y0 + 1) as f32;
        for x in 0..w {
            let mut sum = 0.0f32;
            for ny in y0..=y1 {
                sum += tmp[ny * w + x];
            }
            out[y * w + x] = (sum / denom).round().clamp(0.0, 255.0) as u8;
        }
    }
    out
}
