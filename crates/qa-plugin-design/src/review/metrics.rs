//! Measurements are descriptive, not a pass/fail policy. All features are in [0,1].
use anyhow::{Result, ensure};
use image::{
    Rgb, RgbImage,
    imageops::{FilterType, resize},
};
use serde_json::{Value, json};

pub(super) const NAMES: [&str; 7] = [
    "luminance",
    "color",
    "structure",
    "edge_density",
    "edge_softness",
    "texture",
    "spatial_frequency",
];
type Values = [f64; NAMES.len()];

pub(super) struct Options {
    pub scales: Vec<f64>,
    selected: Vec<usize>,
    heat: Option<usize>,
    pub heatmap: bool,
}

impl Options {
    pub fn parse(args: &Value) -> Result<Self> {
        let mut scales: Vec<f64> = match args.get("scales") {
            Some(v) => serde_json::from_value(v.clone())?,
            None => vec![1., 0.5, 0.25],
        };
        ensure!(
            (1..=4).contains(&scales.len()) && scales.iter().all(|s| (0.0625..=1.).contains(s)),
            "invalid scales"
        );
        scales.sort_by(|a, b| b.total_cmp(a));
        scales.dedup();
        let names: Vec<String> = match args.get("metrics") {
            Some(v) => serde_json::from_value(v.clone())?,
            None => NAMES.iter().map(|s| s.to_string()).collect(),
        };
        let selected: Vec<_> = (0..NAMES.len())
            .filter(|&i| names.iter().any(|s| s == NAMES[i]))
            .collect();
        ensure!(
            !selected.is_empty() && selected.len() == names.len(),
            "empty, duplicate or unknown metric"
        );
        let heat = match args.get("heatmap_metric") {
            None => None,
            Some(v) => Some(
                *selected
                    .iter()
                    .find(|&&i| v == NAMES[i])
                    .ok_or_else(|| anyhow::anyhow!("heatmap_metric must be selected"))?,
            ),
        };
        Ok(Self {
            scales,
            selected,
            heat,
            heatmap: args["heatmap"].as_bool() == Some(true) || heat.is_some(),
        })
    }
}

pub(super) fn luma([r, g, b]: [u8; 3]) -> f64 {
    (0.2126 * r as f64 + 0.7152 * g as f64 + 0.0722 * b as f64) / 255.
}

// Four-neighbour differences: gradient strength, edge occupancy, soft-edge response,
// local contrast range and absolute high-pass residual. Flat areas contribute no edges.
fn features(img: &RgbImage, x: u32, y: u32) -> Values {
    let at = |i, j| luma(img.get_pixel(i, j).0);
    let c = at(x, y);
    let l = at(x.saturating_sub(1), y);
    let r = at((x + 1).min(img.width() - 1), y);
    let t = at(x, y.saturating_sub(1));
    let b = at(x, (y + 1).min(img.height() - 1));
    let gradient = (r - c).abs().max((b - c).abs());
    let edge = if gradient >= 0.04 { 1. } else { 0. };
    let contrast = c.max(l).max(r).max(t).max(b) - c.min(l).min(r).min(t).min(b);
    [
        c,
        0.,
        gradient,
        edge,
        edge * (1. - gradient),
        contrast,
        (c - (l + r + t + b) * 0.25).abs(),
    ]
}

#[derive(Default, Clone)]
struct Stats {
    pixels: u32,
    reference: Values,
    canvas: Values,
    error: Values,
    rgb: [[f64; 3]; 2],
}
impl Stats {
    fn add(&mut self, a: Values, b: Values, err: Values, colors: [[u8; 3]; 2]) {
        self.pixels += 1;
        for i in 0..NAMES.len() {
            self.reference[i] += a[i];
            self.canvas[i] += b[i];
            self.error[i] += err[i];
        }
        for (dst, src) in self.rgb.iter_mut().zip(colors) {
            for (sum, c) in dst.iter_mut().zip(src) {
                *sum += c as f64;
            }
        }
    }
    fn report(&self, opts: &Options) -> Value {
        let n = self.pixels as f64;
        let mut out = json!({});
        for &i in &opts.selected {
            let error = self.error[i] / n;
            out[NAMES[i]] = if i == 1 {
                let [a, b] = self.rgb.map(|v| v.map(|c| c / n));
                json!({"reference":a,"canvas":b,"error":error})
            } else {
                let avg = |s: Values| if i == 4 { s[i] / s[3].max(1.) } else { s[i] / n };
                let (a, b) = (avg(self.reference), avg(self.canvas));
                json!({"reference":a,"canvas":b,"delta":b-a,"error":error})
            };
        }
        out
    }
}

fn scaled(src: &RgbImage, scale: f64) -> std::borrow::Cow<'_, RgbImage> {
    if scale == 1. {
        return std::borrow::Cow::Borrowed(src);
    }
    let len = |n: u32| (n as f64 * scale).round().max(1.) as u32;
    std::borrow::Cow::Owned(resize(
        src,
        len(src.width()),
        len(src.height()),
        FilterType::Triangle,
    ))
}

pub(super) fn measure(
    reference: &RgbImage,
    canvas: &RgbImage,
    rect: [u32; 4],
    opts: &Options,
    heatmap: bool,
) -> (Vec<Value>, Option<RgbImage>) {
    let mut results = vec![];
    let mut map = None;
    for &scale in &opts.scales {
        let a = scaled(reference, scale);
        let b = scaled(canvas, scale);
        let (w, h) = a.dimensions();
        let (nx, ny) = (w.min(8), h.min(8));
        let mut tiles = vec![Stats::default(); (nx * ny) as usize];
        let mut total = Stats::default();
        let mut heat = (heatmap && results.is_empty()).then(|| RgbImage::new(w, h));
        for y in 0..h {
            for x in 0..w {
                let (fa, fb) = (features(&a, x, y), features(&b, x, y));
                let (ca, cb) = (a.get_pixel(x, y).0, b.get_pixel(x, y).0);
                let mut err = std::array::from_fn(|i| (fa[i] - fb[i]).abs());
                err[1] = ca.iter().zip(cb).map(|(&u, v)| u.abs_diff(v) as f64).sum::<f64>() / 765.;
                total.add(fa, fb, err, [ca, cb]);
                tiles[((y * ny / h) * nx + x * nx / w) as usize].add(fa, fb, err, [ca, cb]);
                if let Some(img) = &mut heat {
                    let e = opts.heat.map_or_else(
                        || opts.selected.iter().map(|&i| err[i]).sum::<f64>() / opts.selected.len() as f64,
                        |i| err[i],
                    );
                    let v = (e.sqrt() * 510.).round();
                    img.put_pixel(x, y, Rgb([v as u8, (v - 255.) as u8, 0]));
                }
            }
        }
        if heat.is_some() {
            map = heat;
        }
        let mut worst = vec![];
        for (k, tile) in tiles.iter().enumerate() {
            let score = opts.selected.iter().map(|&i| tile.error[i]).sum::<f64>()
                / (opts.selected.len() as f64 * tile.pixels as f64);
            if score == 0. {
                continue;
            }
            let &dominant = opts
                .selected
                .iter()
                .max_by(|&&i, &&j| tile.error[i].total_cmp(&tile.error[j]))
                .unwrap();
            let (x, y) = (k as u32 % nx, k as u32 / nx);
            let bounds = |k: u32, n: u32, pixels: u32, size: u32| {
                let at = |i: u32| (i * pixels).div_ceil(n) * size / pixels;
                (at(k), at(k + 1) - at(k))
            };
            let (left, width) = bounds(x, nx, w, rect[2]);
            let (top, height) = bounds(y, ny, h, rect[3]);
            let region = [rect[0] + left, rect[1] + top, width, height];
            worst.push((
                score,
                json!({"rect":region,"score":score,"dominant_error":NAMES[dominant]}),
            ));
        }
        worst.sort_by(|a, b| b.0.total_cmp(&a.0));
        let regions: Vec<_> = worst.into_iter().take(3).map(|(_, v)| v).collect();
        results
            .push(json!({"scale":scale,"size":[w,h],"metrics":total.report(opts),"worst_regions":regions}));
    }
    (results, map)
}

pub(super) fn add_changes(after: &mut [Value], before: Vec<Value>, opts: &Options) {
    for (now, old) in after.iter_mut().zip(before) {
        for &i in &opts.selected {
            let stat = &mut now["metrics"][NAMES[i]];
            let initial = old["metrics"][NAMES[i]]["error"].as_f64().unwrap();
            let gain = initial - stat["error"].as_f64().unwrap();
            stat["before_error"] = json!(initial);
            stat["improvement"] = json!(gain);
        }
    }
}
