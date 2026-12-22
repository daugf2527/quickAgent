use crate::dicom_io::DecodedSlice;
use crate::model::{ProbeResult, RoiStats};

/// Compute physical distance in millimeters between two pixel coordinates `[x, y]`.
/// `pixel_spacing` is `[row_spacing_mm, col_spacing_mm]` per DICOM `(0028,0030)`.
pub fn distance_mm(p1: [f64; 2], p2: [f64; 2], pixel_spacing: [f64; 2]) -> f64 {
    let dx = (p2[0] - p1[0]) * pixel_spacing[1].max(1e-6);
    let dy = (p2[1] - p1[1]) * pixel_spacing[0].max(1e-6);
    (dx * dx + dy * dy).sqrt()
}

/// Compute angle in degrees formed by `p1 -> vertex -> p2` in physical space.
pub fn angle_deg(p1: [f64; 2], vertex: [f64; 2], p2: [f64; 2], pixel_spacing: [f64; 2]) -> f64 {
    let sx = pixel_spacing[1].max(1e-6);
    let sy = pixel_spacing[0].max(1e-6);
    let v1 = ((p1[0] - vertex[0]) * sx, (p1[1] - vertex[1]) * sy);
    let v2 = ((p2[0] - vertex[0]) * sx, (p2[1] - vertex[1]) * sy);
    let len1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
    let len2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
    if len1 < 1e-9 || len2 < 1e-9 {
        return 0.0;
    }
    let cos = ((v1.0 * v2.0 + v1.1 * v2.1) / (len1 * len2)).clamp(-1.0, 1.0);
    cos.acos().to_degrees()
}

/// Compute acute Cobb angle (0..=90 deg) between two directed line segments `(a1->a2)` and `(b1->b2)`.
pub fn cobb_angle_deg(
    a1: [f64; 2],
    a2: [f64; 2],
    b1: [f64; 2],
    b2: [f64; 2],
    pixel_spacing: [f64; 2],
) -> f64 {
    let sx = pixel_spacing[1].max(1e-6);
    let sy = pixel_spacing[0].max(1e-6);
    let v1 = ((a2[0] - a1[0]) * sx, (a2[1] - a1[1]) * sy);
    let v2 = ((b2[0] - b1[0]) * sx, (b2[1] - b1[1]) * sy);
    let len1 = (v1.0 * v1.0 + v1.1 * v1.1).sqrt();
    let len2 = (v2.0 * v2.0 + v2.1 * v2.1).sqrt();
    if len1 < 1e-9 || len2 < 1e-9 {
        return 0.0;
    }
    let cos = ((v1.0 * v2.0 + v1.1 * v2.1) / (len1 * len2))
        .abs()
        .clamp(0.0, 1.0);
    cos.acos().to_degrees()
}

/// Probe calibrated HU / modality value at integer pixel coordinate `(x, y)`.
pub fn probe_slice(slice: &DecodedSlice, series_id: &str, slice_index: usize, x: u32, y: u32) -> ProbeResult {
    let cx = x.min(slice.cols.saturating_sub(1));
    let cy = y.min(slice.rows.saturating_sub(1));
    let hu = slice.modality_value_at(cx, cy).unwrap_or(0.0) as f64;
    let slope = if slice.rescale_slope.abs() < 1e-9 {
        1.0
    } else {
        slice.rescale_slope
    };
    let raw_value = (hu - slice.rescale_intercept) / slope;
    let origin = slice.image_position.unwrap_or([0.0, 0.0, slice.slice_location.unwrap_or(0.0)]);
    let px = origin[0] + (cx as f64) * slice.pixel_spacing[1];
    let py = origin[1] + (cy as f64) * slice.pixel_spacing[0];
    let pz = origin[2];
    let unit = if slice.modality.eq_ignore_ascii_case("CT") {
        "HU".to_string()
    } else {
        "SI".to_string()
    };
    ProbeResult {
        series_id: series_id.to_string(),
        slice_index,
        x: cx,
        y: cy,
        hu: round2(hu),
        raw_value: round2(raw_value),
        physical_mm: [round2(px), round2(py), round2(pz)],
        unit,
    }
}

fn summarize_samples(samples: &[f64], pixel_spacing: [f64; 2]) -> RoiStats {
    if samples.is_empty() {
        return RoiStats {
            pixel_count: 0,
            area_mm2: 0.0,
            mean_hu: 0.0,
            min_hu: 0.0,
            max_hu: 0.0,
            std_hu: 0.0,
        };
    }
    let n = samples.len() as f64;
    let mut min_v = f64::INFINITY;
    let mut max_v = f64::NEG_INFINITY;
    let mut sum = 0.0;
    for &v in samples {
        if v < min_v {
            min_v = v;
        }
        if v > max_v {
            max_v = v;
        }
        sum += v;
    }
    let mean = sum / n;
    let var = samples.iter().map(|&v| (v - mean) * (v - mean)).sum::<f64>() / n;
    let pixel_area = pixel_spacing[0].max(1e-6) * pixel_spacing[1].max(1e-6);
    RoiStats {
        pixel_count: samples.len(),
        area_mm2: round2(n * pixel_area),
        mean_hu: round2(mean),
        min_hu: round2(min_v),
        max_hu: round2(max_v),
        std_hu: round2(var.sqrt()),
    }
}

/// Compute HU statistics inside an axis-aligned ellipse defined by bounding corners `[p1, p2]`.
pub fn roi_ellipse_stats(slice: &DecodedSlice, p1: [f64; 2], p2: [f64; 2]) -> RoiStats {
    let min_x = p1[0].min(p2[0]).floor().max(0.0) as u32;
    let max_x = p1[0].max(p2[0]).ceil().min((slice.cols.saturating_sub(1)) as f64) as u32;
    let min_y = p1[1].min(p2[1]).floor().max(0.0) as u32;
    let max_y = p1[1].max(p2[1]).ceil().min((slice.rows.saturating_sub(1)) as f64) as u32;
    let cx = (p1[0] + p2[0]) * 0.5;
    let cy = (p1[1] + p2[1]) * 0.5;
    let rx = ((p2[0] - p1[0]).abs() * 0.5).max(0.5);
    let ry = ((p2[1] - p1[1]).abs() * 0.5).max(0.5);

    let mut samples = Vec::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            let nx = (x as f64 + 0.5 - cx) / rx;
            let ny = (y as f64 + 0.5 - cy) / ry;
            if nx * nx + ny * ny <= 1.0 {
                if let Some(v) = slice.modality_value_at(x, y) {
                    samples.push(v as f64);
                }
            }
        }
    }
    summarize_samples(&samples, slice.pixel_spacing)
}

/// Compute HU statistics inside an axis-aligned rectangle `[p1, p2]`.
pub fn roi_rect_stats(slice: &DecodedSlice, p1: [f64; 2], p2: [f64; 2]) -> RoiStats {
    let min_x = p1[0].min(p2[0]).floor().max(0.0) as u32;
    let max_x = p1[0].max(p2[0]).ceil().min((slice.cols.saturating_sub(1)) as f64) as u32;
    let min_y = p1[1].min(p2[1]).floor().max(0.0) as u32;
    let max_y = p1[1].max(p2[1]).ceil().min((slice.rows.saturating_sub(1)) as f64) as u32;

    let mut samples = Vec::new();
    for y in min_y..=max_y {
        for x in min_x..=max_x {
            if let Some(v) = slice.modality_value_at(x, y) {
                samples.push(v as f64);
            }
        }
    }
    summarize_samples(&samples, slice.pixel_spacing)
}

/// Compute HU statistics inside an arbitrary closed polygon `pts`.
pub fn roi_polygon_stats(slice: &DecodedSlice, pts: &[[f64; 2]]) -> RoiStats {
    if pts.len() < 3 {
        return summarize_samples(&[], slice.pixel_spacing);
    }
    let min_x = pts.iter().map(|p| p[0]).fold(f64::INFINITY, f64::min).floor().max(0.0) as u32;
    let max_x = pts
        .iter()
        .map(|p| p[0])
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil()
        .min((slice.cols.saturating_sub(1)) as f64) as u32;
    let min_y = pts.iter().map(|p| p[1]).fold(f64::INFINITY, f64::min).floor().max(0.0) as u32;
    let max_y = pts
        .iter()
        .map(|p| p[1])
        .fold(f64::NEG_INFINITY, f64::max)
        .ceil()
        .min((slice.rows.saturating_sub(1)) as f64) as u32;

    let mut samples = Vec::new();
    for y in min_y..=max_y {
        let py = y as f64 + 0.5;
        for x in min_x..=max_x {
            let px = x as f64 + 0.5;
            if point_in_polygon(px, py, pts) {
                if let Some(v) = slice.modality_value_at(x, y) {
                    samples.push(v as f64);
                }
            }
        }
    }
    summarize_samples(&samples, slice.pixel_spacing)
}

fn point_in_polygon(px: f64, py: f64, pts: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let n = pts.len();
    let mut j = n - 1;
    for i in 0..n {
        let (xi, yi) = (pts[i][0], pts[i][1]);
        let (xj, yj) = (pts[j][0], pts[j][1]);
        let intersects = ((yi > py) != (yj > py))
            && (px < (xj - xi) * (py - yi) / ((yj - yi) + 1e-12) + xi);
        if intersects {
            inside = !inside;
        }
        j = i;
    }
    inside
}

/// Auto-window using 2nd and 98th percentile of calibrated pixel values.
pub fn auto_window(slice: &DecodedSlice) -> (f64, f64) {
    let mut vals: Vec<f32> = slice
        .modality_pixels
        .iter()
        .copied()
        .filter(|v| v.is_finite())
        .collect();
    if vals.is_empty() {
        return (40.0, 400.0);
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let lo = vals[(vals.len() as f64 * 0.02) as usize] as f64;
    let hi = vals[((vals.len() - 1) as f64 * 0.98) as usize] as f64;
    let width = (hi - lo).max(1.0);
    let center = (hi + lo) * 0.5;
    (round2(center), round2(width))
}

pub fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}
