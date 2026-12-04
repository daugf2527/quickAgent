use crate::inspect::{inherited, resolve};
use anyhow::{ensure, Context, Result};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use lopdf::{
    content::{Content, Operation},
    dictionary, Dictionary, Document, Object, ObjectId, Stream,
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, io::Cursor};

#[derive(Debug, Deserialize, Serialize)]
pub struct Annotation {
    pub page: u32,
    #[serde(flatten)]
    pub mark: Mark,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Mark {
    Highlight {
        rect: [f32; 4],
    },
    Box {
        rect: [f32; 4],
    },
    Arrow {
        from: [f32; 2],
        to: [f32; 2],
    },
    Pen {
        points: Vec<[f32; 2]>,
    },
    Png {
        #[serde(rename = "pngBase64")]
        png_base64: String,
        matrix: [f32; 6],
    },
    Text {
        at: [f32; 2],
        text: String,
        #[serde(default = "text_size")]
        size: f32,
    },
}
fn text_size() -> f32 {
    16.0
}
fn valid(coords: &[f32]) -> bool {
    coords
        .iter()
        .all(|n| n.is_finite() && n.abs() <= 1_000_000.0)
}
fn command(name: &str, values: &[f32]) -> Operation {
    Operation::new(name, values.iter().copied().map(Object::from).collect())
}
fn named(name: &str, value: Vec<u8>) -> Operation {
    Operation::new(name, vec![Object::Name(value)])
}

fn resource(doc: &Document, resources: &mut Dictionary, group: &str, id: ObjectId) -> Vec<u8> {
    let mut entries = resources
        .get_deref(group.as_bytes(), doc)
        .ok()
        .and_then(|v| v.as_dict().ok())
        .cloned()
        .unwrap_or_default();
    let mut i = entries.len();
    let key = loop {
        let key = format!("PdfStudio{i}").into_bytes();
        if !entries.has(&key) {
            break key;
        }
        i += 1;
    };
    entries.set(key.clone(), id);
    resources.set(group, entries);
    key
}

fn embed_png(doc: &mut Document, encoded: &str) -> Result<ObjectId> {
    ensure!(
        encoded.len() <= 16 * 1024 * 1024,
        "PNG appearance too large"
    );
    let bytes = STANDARD.decode(encoded)?;
    let mut reader = ImageReader::with_format(Cursor::new(bytes), ImageFormat::Png);
    let mut limits = Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let rgba = reader.decode()?.into_rgba8();
    let (width, height) = rgba.dimensions();
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    let mut alpha = Vec::with_capacity(width as usize * height as usize);
    for pixel in rgba.pixels() {
        rgb.extend_from_slice(&pixel.0[..3]);
        alpha.push(pixel.0[3]);
    }
    let mut mask = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>width,"Height"=>height,"ColorSpace"=>"DeviceGray","BitsPerComponent"=>8},
        alpha,
    );
    mask.compress()?;
    let mask = doc.add_object(mask);
    let mut stream = Stream::new(
        dictionary! {"Type"=>"XObject","Subtype"=>"Image","Width"=>width,"Height"=>height,"ColorSpace"=>"DeviceRGB","BitsPerComponent"=>8,"SMask"=>mask},
        rgb,
    );
    stream.compress()?;
    Ok(doc.add_object(stream))
}

pub fn add(doc: &mut Document, annotations: &[Annotation]) -> Result<()> {
    ensure!(annotations.len() <= 1000, "too many annotations");
    let pages = doc.get_pages();
    let mut grouped = BTreeMap::<ObjectId, Vec<&Mark>>::new();
    for a in annotations {
        grouped
            .entry(*pages.get(&a.page).context("invalid annotation page")?)
            .or_default()
            .push(&a.mark);
    }
    if !grouped.is_empty() && doc.version.as_str() < "1.4" {
        doc.version = "1.4".into();
    }
    for (id, marks) in grouped {
        let mut resources = inherited(doc, id, b"Resources")
            .and_then(|v| resolve(doc, &v)?.as_dict().ok().cloned())
            .unwrap_or_default();
        let mut ops = vec![command("Q", &[])];
        let (mut gs, mut font) = (None, None);
        for mark in marks {
            ops.push(command("q", &[]));
            ops.extend([
                command("RG", &[0.06, 0.42, 0.33]),
                command("w", &[2.4]),
                command("J", &[1.0]),
                command("j", &[1.0]),
            ]);
            match mark {
                Mark::Highlight { rect } | Mark::Box { rect } => {
                    ensure!(
                        valid(rect) && rect[2] > 0.0 && rect[3] > 0.0,
                        "invalid annotation rectangle"
                    );
                    if matches!(mark, Mark::Highlight { .. }) {
                        let key = gs.get_or_insert_with(|| {
                            let g = doc.add_object(
                                dictionary! {"Type"=>"ExtGState","ca"=>0.36f32,"BM"=>"Multiply"},
                            );
                            resource(doc, &mut resources, "ExtGState", g)
                        });
                        ops.push(named("gs", key.clone()));
                        ops.push(command("rg", &[1.0, 0.79, 0.15]));
                    }
                    ops.push(command("re", rect));
                    ops.push(command(
                        if matches!(mark, Mark::Highlight { .. }) {
                            "f"
                        } else {
                            "S"
                        },
                        &[],
                    ));
                }
                Mark::Arrow { from, to } => {
                    ensure!(valid(from) && valid(to), "invalid arrow coordinates");
                    let d = (to[1] - from[1]).atan2(to[0] - from[0]);
                    ops.extend([command("m", from), command("l", to)]);
                    for angle in [d - 0.5, d + 0.5] {
                        ops.push(command("m", to));
                        ops.push(command(
                            "l",
                            &[to[0] - 11.0 * angle.cos(), to[1] - 11.0 * angle.sin()],
                        ));
                    }
                    ops.push(command("S", &[]));
                }
                Mark::Pen { points } => {
                    ensure!(
                        (2..=20_000).contains(&points.len()) && points.iter().all(|p| valid(p)),
                        "invalid pen path"
                    );
                    for (i, p) in points.iter().enumerate() {
                        ops.push(command(if i == 0 { "m" } else { "l" }, p));
                    }
                    ops.push(command("S", &[]));
                }
                Mark::Png { png_base64, matrix } => {
                    ensure!(
                        valid(matrix)
                            && (matrix[0] * matrix[3] - matrix[1] * matrix[2]).abs() > 0.00001,
                        "invalid PNG matrix"
                    );
                    let image = embed_png(doc, png_base64)?;
                    let key = resource(doc, &mut resources, "XObject", image);
                    ops.push(command("cm", matrix));
                    ops.push(named("Do", key));
                }
                Mark::Text { at, text, size } => {
                    ensure!(
                        valid(at)
                            && (4.0..=144.0).contains(size)
                            && !text.is_empty()
                            && text.len() <= 1024
                            && text.bytes().all(|c| (32..=126).contains(&c)),
                        "text stamps require printable ASCII; use a PNG appearance for Unicode"
                    );
                    let key=font.get_or_insert_with(||{let font=doc.add_object(dictionary! {"Type"=>"Font","Subtype"=>"Type1","BaseFont"=>"Helvetica","Encoding"=>"WinAnsiEncoding"});resource(doc,&mut resources,"Font",font)});
                    ops.extend([
                        command("rg", &[0.06, 0.31, 0.26]),
                        command("BT", &[]),
                        Operation::new("Tf", vec![Object::Name(key.clone()), (*size).into()]),
                        command("Td", at),
                        Operation::new("Tj", vec![Object::string_literal(text.as_str())]),
                        command("ET", &[]),
                    ]);
                }
            }
            ops.push(command("Q", &[]));
        }
        // Save the graphics state around the original streams without modifying their bytes.
        let existing = doc
            .get_dictionary(id)?
            .get(b"Contents")
            .ok()
            .map(|v| match resolve(doc, v) {
                Some(Object::Array(items)) => items.clone(),
                _ => vec![v.clone()],
            })
            .unwrap_or_default();
        let prefix = doc.add_object(Stream::new(dictionary! {}, b"q\n".to_vec()));
        let suffix = doc.add_object(Stream::new(
            dictionary! {},
            Content { operations: ops }.encode()?,
        ));
        let mut contents = vec![Object::Reference(prefix)];
        contents.extend(existing);
        contents.push(Object::Reference(suffix));
        let page = doc.get_dictionary_mut(id)?;
        page.set("Contents", contents);
        page.set("Resources", resources);
    }
    Ok(())
}
