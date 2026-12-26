//! Pure-Rust FromSoftware `FLVER2` mesh parser & Wavefront `.obj` exporter.
//! Allows QuickAgent SoulsMod Studio to extract Elden Ring / Convergence weapons,
//! armors, and characters (`.partsbnd.dcx`, `.chrbnd.dcx`, `.flver`) and send them
//! directly into QuickAgent Studio3D's live WGPU PBR viewport.

use std::path::Path;

use anyhow::{Context, Result, anyhow, bail};
use serde::{Deserialize, Serialize};

use crate::{
    bnd4::Bnd4Archive,
    dcx::{ExternalToolchain, clean_path_display, decompress_dcx, is_dcx},
};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct FlverExportReport {
    pub source_path: String,
    pub entry_name: String,
    pub output_obj_path: String,
    pub flver_version: String,
    pub mesh_count: usize,
    pub bone_count: usize,
    pub vertex_count: usize,
    pub triangle_count: usize,
    pub bbox_min: [f32; 3],
    pub bbox_max: [f32; 3],
}

#[derive(Clone, Copy, Debug)]
struct LayoutMember {
    struct_offset: usize,
    val_type: u32,
    semantic: u32,
    index: u32,
}

#[derive(Clone, Debug)]
struct VertexBufferInfo {
    layout_index: usize,
    vertex_size: usize,
    vertex_count: usize,
    buffer_offset: usize,
}

#[derive(Clone, Debug)]
struct FaceSetInfo {
    flags: u32,
    triangle_strip: bool,
    cull_backfaces: bool,
    index_count: usize,
    index_buffer_offset: usize,
    index_size: usize,
}

#[derive(Clone, Debug)]
struct MeshInfo {
    material_index: i32,
    face_set_indices: Vec<usize>,
    vertex_buffer_indices: Vec<usize>,
}

fn r_u8(b: &[u8], o: usize) -> Result<u8> {
    b.get(o).copied().ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))
}
fn r_u16(b: &[u8], o: usize) -> Result<u16> {
    Ok(u16::from_le_bytes(
        b.get(o..o + 2).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_i16(b: &[u8], o: usize) -> Result<i16> {
    Ok(i16::from_le_bytes(
        b.get(o..o + 2).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_u32(b: &[u8], o: usize) -> Result<u32> {
    Ok(u32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_i32(b: &[u8], o: usize) -> Result<i32> {
    Ok(i32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}
fn r_f32(b: &[u8], o: usize) -> Result<f32> {
    Ok(f32::from_le_bytes(
        b.get(o..o + 4).ok_or_else(|| anyhow!("FLVER EOF @ 0x{o:X}"))?.try_into()?,
    ))
}

fn read_str(b: &[u8], off: usize, unicode: bool) -> String {
    if off == 0 || off >= b.len() {
        return String::new();
    }
    if unicode {
        let mut units = Vec::new();
        let mut p = off;
        while p + 1 < b.len() {
            let u = u16::from_le_bytes([b[p], b[p + 1]]);
            if u == 0 {
                break;
            }
            units.push(u);
            p += 2;
        }
        String::from_utf16_lossy(&units)
    } else {
        let end = b[off..].iter().position(|&c| c == 0).map(|i| off + i).unwrap_or(b.len());
        String::from_utf8_lossy(&b[off..end]).into_owned()
    }
}

/// Convert raw `FLVER2` bytes into Wavefront `.obj` text + summary statistics.
pub fn flver2_to_obj(
    b: &[u8],
    source_path: &str,
    entry_name: &str,
    output_obj_path: &str,
) -> Result<(String, FlverExportReport)> {
    if b.len() < 0x80 || &b[0..6] != b"FLVER\0" {
        bail!("Not a valid FLVER2 binary (missing FLVER\\0 magic)");
    }
    if &b[6..8] != b"L\0" {
        bail!("Only little-endian FLVER2 files are supported");
    }
    let version = r_u32(b, 0x08)?;
    let data_offset = r_i32(b, 0x0C)? as usize;
    let dummy_count = r_i32(b, 0x14)?.max(0) as usize;
    let material_count = r_i32(b, 0x18)?.max(0) as usize;
    let bone_count = r_i32(b, 0x1C)?.max(0) as usize;
    let mesh_count = r_i32(b, 0x20)?.max(0) as usize;
    let vb_count = r_i32(b, 0x24)?.max(0) as usize;
    let bbox_min = [r_f32(b, 0x28)?, r_f32(b, 0x2C)?, r_f32(b, 0x30)?];
    let bbox_max = [r_f32(b, 0x34)?, r_f32(b, 0x38)?, r_f32(b, 0x3C)?];
    let header_index_size = r_u8(b, 0x48)? as usize; // 16 or 32
    let unicode = r_u8(b, 0x49)? != 0;
    let face_set_count = r_i32(b, 0x50)?.max(0) as usize;
    let layout_count = r_i32(b, 0x54)?.max(0) as usize;

    let mut cursor = 0x80usize;
    // Skip dummies (64B each)
    cursor = cursor.saturating_add(dummy_count * 64);

    // Materials (32B each): nameOffset @ +0x00, mtdOffset @ +0x04
    let mut mat_names = Vec::with_capacity(material_count);
    for i in 0..material_count {
        let base = cursor + i * 32;
        let name_off = r_i32(b, base).unwrap_or(0).max(0) as usize;
        let mut nm = read_str(b, name_off, unicode);
        if nm.trim().is_empty() {
            nm = format!("mat_{i}");
        }
        let clean: String = nm
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        mat_names.push(clean);
    }
    cursor = cursor.saturating_add(material_count * 32);

    // Skip bones (128B each)
    cursor = cursor.saturating_add(bone_count * 128);

    // Meshes (48B each: dynamic@0x00, materialIndex@0x04, unk08@0x08, unk0C@0x0C,
    // defaultBoneIndex@0x10, boneCount@0x14, bbOffset@0x18, boneOffset@0x1C,
    // faceSetCount@0x20, faceSetOffset@0x24, vertexBufferCount@0x28, vertexBufferOffset@0x2C)
    let mut meshes = Vec::with_capacity(mesh_count);
    for i in 0..mesh_count {
        let base = cursor + i * 48;
        let material_index = r_i32(b, base + 0x04)?;
        let fs_count = r_i32(b, base + 0x20)?.max(0) as usize;
        let fs_off = r_i32(b, base + 0x24)?.max(0) as usize;
        let m_vb_count = r_i32(b, base + 0x28)?.max(0) as usize;
        let m_vb_off = r_i32(b, base + 0x2C)?.max(0) as usize;
        let mut face_set_indices = Vec::with_capacity(fs_count);
        for k in 0..fs_count {
            face_set_indices.push(r_i32(b, fs_off + k * 4)?.max(0) as usize);
        }
        let mut vertex_buffer_indices = Vec::with_capacity(m_vb_count);
        for k in 0..m_vb_count {
            vertex_buffer_indices.push(r_i32(b, m_vb_off + k * 4)?.max(0) as usize);
        }
        meshes.push(MeshInfo {
            material_index,
            face_set_indices,
            vertex_buffer_indices,
        });
    }
    cursor = cursor.saturating_add(mesh_count * 48);

    // FaceSets (32B each)
    let mut face_sets = Vec::with_capacity(face_set_count);
    for i in 0..face_set_count {
        let base = cursor + i * 32;
        let flags = r_u32(b, base)?;
        let triangle_strip = r_u8(b, base + 0x04)? != 0;
        let cull_backfaces = r_u8(b, base + 0x05)? != 0;
        let index_count = r_i32(b, base + 0x08)?.max(0) as usize;
        let index_buffer_offset = r_i32(b, base + 0x0C)?.max(0) as usize;
        let fs_index_size = r_i32(b, base + 0x18).unwrap_or(0).max(0) as usize;
        let index_size = if fs_index_size == 16 || fs_index_size == 32 {
            fs_index_size
        } else if header_index_size == 16 || header_index_size == 32 {
            header_index_size
        } else {
            16
        };
        face_sets.push(FaceSetInfo {
            flags,
            triangle_strip,
            cull_backfaces,
            index_count,
            index_buffer_offset,
            index_size,
        });
    }
    cursor = cursor.saturating_add(face_set_count * 32);

    // VertexBuffers (32B each)
    let mut vbs = Vec::with_capacity(vb_count);
    for i in 0..vb_count {
        let base = cursor + i * 32;
        let layout_index = r_i32(b, base + 0x04)?.max(0) as usize;
        let vertex_size = r_i32(b, base + 0x08)?.max(0) as usize;
        let vertex_count = r_i32(b, base + 0x0C)?.max(0) as usize;
        let buffer_offset = r_i32(b, base + 0x1C)?.max(0) as usize;
        vbs.push(VertexBufferInfo {
            layout_index,
            vertex_size,
            vertex_count,
            buffer_offset,
        });
    }
    cursor = cursor.saturating_add(vb_count * 32);

    // BufferLayouts (16B each: memberCount @ 0x00, pad 8B, memberOffset @ 0x0C)
    let mut layouts = Vec::with_capacity(layout_count);
    for i in 0..layout_count {
        let base = cursor + i * 16;
        let member_count = r_i32(b, base)?.max(0) as usize;
        let member_off = r_i32(b, base + 0x0C)?.max(0) as usize;
        let mut members = Vec::with_capacity(member_count);
        let mut calc_off = 0usize;
        for m in 0..member_count {
            let mb = member_off + m * 20;
            let struct_offset_raw = r_i32(b, mb + 0x04).unwrap_or(-1);
            let val_type = r_u32(b, mb + 0x08)?;
            let semantic = r_u32(b, mb + 0x0C)?;
            let index = r_u32(b, mb + 0x10)?;
            let struct_offset = if struct_offset_raw >= 0 {
                struct_offset_raw as usize
            } else {
                calc_off
            };
            members.push(LayoutMember {
                struct_offset,
                val_type,
                semantic,
                index,
            });
            calc_off = struct_offset + layout_type_size(val_type);
        }
        layouts.push(members);
    }

    let uv_factor = if version >= 0x2000F { 2048.0f32 } else { 1024.0f32 };

    let mut obj = String::with_capacity(256 * 1024);
    obj.push_str(&format!(
        "# Extracted by QuickAgent SoulsMod Studio (FLVER2 v0x{version:X})\n# Source: {entry_name}\n"
    ));

    let mut total_verts = 0usize;
    let mut total_tris = 0usize;
    let mut base_v_index = 1usize; // OBJ 1-based

    for (mi, mesh) in meshes.iter().enumerate() {
        // Locate vertex buffer containing Position (semantic == 0)
        let mut pos_list: Vec<[f32; 3]> = Vec::new();
        let mut norm_list: Vec<[f32; 3]> = Vec::new();
        let mut uv_list: Vec<[f32; 2]> = Vec::new();

        for &vbi in &mesh.vertex_buffer_indices {
            let Some(vb) = vbs.get(vbi) else { continue };
            let Some(layout) = layouts.get(vb.layout_index) else { continue };
            let has_pos = layout.iter().any(|m| m.semantic == 0);
            let has_norm = layout.iter().any(|m| m.semantic == 3);
            let has_uv = layout.iter().any(|m| m.semantic == 5 && m.index == 0);

            if has_pos && pos_list.is_empty() {
                pos_list.reserve(vb.vertex_count);
                let pos_m = layout.iter().find(|m| m.semantic == 0).unwrap();
                for vi in 0..vb.vertex_count {
                    let vo = data_offset + vb.buffer_offset + vi * vb.vertex_size + pos_m.struct_offset;
                    if vo + 12 <= b.len() {
                        // Flip Z for right-handed OBJ / Studio3D preview consistency
                        let x = r_f32(b, vo).unwrap_or(0.0);
                        let y = r_f32(b, vo + 4).unwrap_or(0.0);
                        let z = r_f32(b, vo + 8).unwrap_or(0.0);
                        pos_list.push([x, y, z]);
                    }
                }
            }
            if has_norm && norm_list.is_empty() {
                norm_list.reserve(vb.vertex_count);
                let norm_m = layout.iter().find(|m| m.semantic == 3).unwrap();
                for vi in 0..vb.vertex_count {
                    let vo = data_offset + vb.buffer_offset + vi * vb.vertex_size + norm_m.struct_offset;
                    let n = decode_normal(b, vo, norm_m.val_type);
                    norm_list.push(n);
                }
            }
            if has_uv && uv_list.is_empty() {
                uv_list.reserve(vb.vertex_count);
                let uv_m = layout.iter().find(|m| m.semantic == 5 && m.index == 0).unwrap();
                for vi in 0..vb.vertex_count {
                    let vo = data_offset + vb.buffer_offset + vi * vb.vertex_size + uv_m.struct_offset;
                    let uv = decode_uv(b, vo, uv_m.val_type, uv_factor);
                    uv_list.push(uv);
                }
            }
        }

        if pos_list.is_empty() {
            continue;
        }
        let v_count = pos_list.len();
        let has_uv = uv_list.len() == v_count;
        let has_vn = norm_list.len() == v_count;

        // Pick primary LOD0 FaceSet (flags == 0); fall back to first non-empty FaceSet
        let mut chosen_fs: Vec<&FaceSetInfo> = mesh
            .face_set_indices
            .iter()
            .filter_map(|&idx| face_sets.get(idx))
            .filter(|fs| fs.flags == 0 && fs.index_count >= 3)
            .collect();
        if chosen_fs.is_empty() {
            if let Some(first) = mesh
                .face_set_indices
                .iter()
                .filter_map(|&idx| face_sets.get(idx))
                .find(|fs| fs.index_count >= 3)
            {
                chosen_fs.push(first);
            }
        }
        if chosen_fs.is_empty() {
            continue;
        }

        let mat_name = mat_names
            .get(mesh.material_index.max(0) as usize)
            .cloned()
            .unwrap_or_else(|| format!("mesh_{mi}"));
        obj.push_str(&format!("\no mesh_{mi}_{mat_name}\n"));

        for [x, y, z] in &pos_list {
            obj.push_str(&format!("v {x:.5} {y:.5} {z:.5}\n"));
        }
        if has_uv {
            for [u, v] in &uv_list {
                obj.push_str(&format!("vt {u:.5} {:.5}\n", 1.0 - *v));
            }
        }
        if has_vn {
            for [nx, ny, nz] in &norm_list {
                obj.push_str(&format!("vn {nx:.4} {ny:.4} {nz:.4}\n"));
            }
        }

        for fs in chosen_fs {
            let indices = read_indices(b, data_offset + fs.index_buffer_offset, fs.index_count, fs.index_size);
            let tris = triangulate(&indices, fs.triangle_strip, fs.index_size, v_count, fs.cull_backfaces);
            for [i0, i1, i2] in tris {
                let a = base_v_index + i0;
                let b_i = base_v_index + i1;
                let c = base_v_index + i2;
                if has_uv && has_vn {
                    obj.push_str(&format!("f {a}/{a}/{a} {b_i}/{b_i}/{b_i} {c}/{c}/{c}\n"));
                } else if has_vn {
                    obj.push_str(&format!("f {a}//{a} {b_i}//{b_i} {c}//{c}\n"));
                } else if has_uv {
                    obj.push_str(&format!("f {a}/{a} {b_i}/{b_i} {c}/{c}\n"));
                } else {
                    obj.push_str(&format!("f {a} {b_i} {c}\n"));
                }
                total_tris += 1;
            }
        }

        total_verts += v_count;
        base_v_index += v_count;
    }

    if total_verts == 0 || total_tris == 0 {
        bail!(
            "该容器中的 FLVER 仅含骨架/空节点（{mesh_count} 个网格，如玩家 c0000.chrbnd）；请打开 parts/*.partsbnd.dcx（武器/护甲）或 Boss chr/c2xxx.chrbnd.dcx 预览 3D 模型"
        );
    }

    let report = FlverExportReport {
        source_path: source_path.to_owned(),
        entry_name: entry_name.to_owned(),
        output_obj_path: output_obj_path.to_owned(),
        flver_version: format!("0x{version:X}"),
        mesh_count,
        bone_count,
        vertex_count: total_verts,
        triangle_count: total_tris,
        bbox_min,
        bbox_max,
    };
    Ok((obj, report))
}

fn layout_type_size(val_type: u32) -> usize {
    match val_type {
        0x01 => 8,  // Float2
        0x02 => 12, // Float3
        0x03 => 16, // Float4
        0x10 | 0x11 | 0x12 | 0x13 | 0x15 | 0x1A => 4,
        0x16 | 0x18 | 0x2E => 8,
        0x17 => 16,
        _ => 4,
    }
}

fn decode_normal(b: &[u8], off: usize, val_type: u32) -> [f32; 3] {
    match val_type {
        0x02 | 0x03 if off + 12 <= b.len() => [
            r_f32(b, off).unwrap_or(0.0),
            r_f32(b, off + 4).unwrap_or(1.0),
            r_f32(b, off + 8).unwrap_or(0.0),
        ],
        // Byte4B / Byte4C (0..255 mapped to -1..1)
        0x11 | 0x13 if off + 4 <= b.len() => {
            let nx = (b[off] as f32 - 127.0) / 127.0;
            let ny = (b[off + 1] as f32 - 127.0) / 127.0;
            let nz = (b[off + 2] as f32 - 127.0) / 127.0;
            let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
            [nx / len, ny / len, nz / len]
        }
        // Short4toFloat4A / B
        0x1A | 0x2E if off + 6 <= b.len() => {
            let nx = r_i16(b, off).unwrap_or(0) as f32 / 32767.0;
            let ny = r_i16(b, off + 2).unwrap_or(32767) as f32 / 32767.0;
            let nz = r_i16(b, off + 4).unwrap_or(0) as f32 / 32767.0;
            let len = (nx * nx + ny * ny + nz * nz).sqrt().max(1e-5);
            [nx / len, ny / len, nz / len]
        }
        _ => [0.0, 1.0, 0.0],
    }
}

fn decode_uv(b: &[u8], off: usize, val_type: u32, factor: f32) -> [f32; 2] {
    match val_type {
        0x01 | 0x02 | 0x03 if off + 8 <= b.len() => [
            r_f32(b, off).unwrap_or(0.0),
            r_f32(b, off + 4).unwrap_or(0.0),
        ],
        // UV (2x i16) or UVPair (4x i16)
        0x15 | 0x16 if off + 4 <= b.len() => [
            r_i16(b, off).unwrap_or(0) as f32 / factor,
            r_i16(b, off + 2).unwrap_or(0) as f32 / factor,
        ],
        _ => [0.0, 0.0],
    }
}

fn read_indices(b: &[u8], off: usize, count: usize, index_size: usize) -> Vec<u32> {
    let mut out = Vec::with_capacity(count);
    if index_size == 32 {
        for i in 0..count {
            let p = off + i * 4;
            if p + 4 <= b.len() {
                out.push(r_u32(b, p).unwrap_or(0));
            }
        }
    } else {
        for i in 0..count {
            let p = off + i * 2;
            if p + 2 <= b.len() {
                out.push(r_u16(b, p).unwrap_or(0) as u32);
            }
        }
    }
    out
}

fn triangulate(
    indices: &[u32],
    triangle_strip: bool,
    index_size: usize,
    v_count: usize,
    _cull: bool,
) -> Vec<[usize; 3]> {
    let restart = if index_size == 32 { u32::MAX } else { 0xFFFF };
    let mut tris = Vec::new();
    if !triangle_strip {
        for chunk in indices.chunks_exact(3) {
            let (a, b, c) = (chunk[0] as usize, chunk[1] as usize, chunk[2] as usize);
            if a < v_count && b < v_count && c < v_count && a != b && b != c && a != c {
                tris.push([a, b, c]);
            }
        }
    } else {
        let mut flip = false;
        let mut i = 0;
        while i + 2 < indices.len() {
            let (i0, i1, i2) = (indices[i], indices[i + 1], indices[i + 2]);
            if i0 == restart || i1 == restart || i2 == restart {
                flip = false;
                i += 1;
                continue;
            }
            let (a, b, c) = (i0 as usize, i1 as usize, i2 as usize);
            if a < v_count && b < v_count && c < v_count && a != b && b != c && a != c {
                if flip {
                    tris.push([a, c, b]);
                } else {
                    tris.push([a, b, c]);
                }
            }
            flip = !flip;
            i += 1;
        }
    }
    tris
}

/// Extract a FLVER2 mesh from either a raw `.flver` / `.flver.dcx` or a BND4 container
/// (`.partsbnd.dcx`, `.chrbnd.dcx`, `.mapbnd.dcx`) and write an `.obj` file ready for Studio3D!
pub fn extract_flver_to_obj(
    src_path: &Path,
    entry_index: Option<usize>,
    out_obj_path: &Path,
    tc: &ExternalToolchain,
) -> Result<FlverExportReport> {
    let raw = std::fs::read(src_path)
        .with_context(|| format!("failed to read {}", src_path.display()))?;
    let bytes = if is_dcx(&raw) {
        decompress_dcx(&raw, tc)?.0
    } else {
        raw
    };

    let (flver_bytes, entry_name) = if bytes.starts_with(b"FLVER\0") {
        let nm = src_path
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("model.flver")
            .to_owned();
        (bytes, nm)
    } else if bytes.starts_with(b"BND4") {
        let bnd = Bnd4Archive::parse(&bytes)?;
        let flver_entries: Vec<(usize, &crate::bnd4::Bnd4Entry)> = bnd
            .files
            .iter()
            .enumerate()
            .filter(|(_, e)| {
                e.name.to_ascii_lowercase().ends_with(".flver")
                    || e.data.starts_with(b"FLVER\0")
            })
            .collect();
        if flver_entries.is_empty() {
            bail!(
                "Container '{}' does not contain any FLVER2 mesh entries",
                src_path.display()
            );
        }
        let chosen = if let Some(idx) = entry_index {
            flver_entries
                .iter()
                .find(|(i, _)| *i == idx)
                .map(|(_, e)| *e)
                .or_else(|| flver_entries.get(idx).map(|(_, e)| *e))
                .ok_or_else(|| anyhow!("FLVER entry index {idx} not found"))?
        } else {
            // Prefer largest FLVER (highest-detail weapon/character body over tiny accessory)
            flver_entries
                .iter()
                .max_by_key(|(_, e)| e.data.len())
                .unwrap()
                .1
        };
        let inner = if is_dcx(&chosen.data) {
            decompress_dcx(&chosen.data, tc)?.0
        } else {
            chosen.data.clone()
        };
        (inner, chosen.name.clone())
    } else {
        bail!(
            "Unsupported file '{}': expected .flver, .partsbnd.dcx, or .chrbnd.dcx",
            src_path.display()
        );
    };

    if let Some(parent) = out_obj_path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let out_clean = clean_path_display(out_obj_path);
    let src_clean = clean_path_display(src_path);
    let (obj_text, report) = flver2_to_obj(&flver_bytes, &src_clean, &entry_name, &out_clean)?;
    std::fs::write(out_obj_path, obj_text)?;
    Ok(report)
}
