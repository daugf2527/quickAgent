//! Pure-Rust FromSoftware `BND4` archive parser & writer.
//!
//! Handles Elden Ring / Sekiro / DS3 BND4 containers including:
//! `regulation.bin`, `*.behbnd.dcx`, `*.anibnd.dcx`, `*.msgbnd.dcx`, `*.matbinbnd.dcx`, etc.

use std::io::Read;

use anyhow::{Result, anyhow, bail};
use flate2::read::ZlibDecoder;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug)]
pub struct Bnd4Archive {
    pub version: String,
    pub format: u8,
    pub extended: u8,
    pub unicode: bool,
    pub big_endian: bool,
    pub bit_big_endian: bool,
    pub files: Vec<Bnd4Entry>,
}

#[derive(Clone, Debug)]
pub struct Bnd4Entry {
    pub id: i32,
    pub flags: u8,
    pub name: String,
    pub data: Vec<u8>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Bnd4EntrySummary {
    pub id: i32,
    pub name: String,
    pub size: usize,
    pub kind: String,
}

fn reverse_bits(b: u8) -> u8 {
    b.reverse_bits()
}

fn decode_format(raw: u8, bit_big_endian: bool) -> u8 {
    if bit_big_endian {
        reverse_bits(raw)
    } else {
        raw
    }
}

fn read_u32(data: &[u8], off: usize, be: bool) -> Result<u32> {
    let b: [u8; 4] = data
        .get(off..off + 4)
        .ok_or_else(|| anyhow!("BND4 truncated at 0x{off:x}"))?
        .try_into()?;
    Ok(if be { u32::from_be_bytes(b) } else { u32::from_le_bytes(b) })
}

fn read_i32(data: &[u8], off: usize, be: bool) -> Result<i32> {
    Ok(read_u32(data, off, be)? as i32)
}

fn read_u64(data: &[u8], off: usize, be: bool) -> Result<u64> {
    let b: [u8; 8] = data
        .get(off..off + 8)
        .ok_or_else(|| anyhow!("BND4 truncated at 0x{off:x}"))?
        .try_into()?;
    Ok(if be { u64::from_be_bytes(b) } else { u64::from_le_bytes(b) })
}

fn read_utf16_z(data: &[u8], off: usize, be: bool) -> String {
    let mut units = Vec::new();
    let mut pos = off;
    while pos + 1 < data.len() {
        let u = if be {
            u16::from_be_bytes([data[pos], data[pos + 1]])
        } else {
            u16::from_le_bytes([data[pos], data[pos + 1]])
        };
        if u == 0 {
            break;
        }
        units.push(u);
        pos += 2;
    }
    String::from_utf16_lossy(&units)
}

fn read_ascii_z(data: &[u8], off: usize) -> String {
    let end = data[off..]
        .iter()
        .position(|&b| b == 0)
        .map(|i| off + i)
        .unwrap_or(data.len());
    String::from_utf8_lossy(&data[off..end]).into_owned()
}

pub fn is_bnd4(data: &[u8]) -> bool {
    data.len() >= 64 && &data[0..4] == b"BND4"
}

impl Bnd4Archive {
    pub fn parse(data: &[u8]) -> Result<Self> {
        if !is_bnd4(data) {
            bail!("Not a BND4 archive (magic={:?})", data.get(0..4));
        }
        let big_endian = data[9] != 0;
        let bit_big_endian = data[10] != 0;
        let file_count = read_u32(data, 12, big_endian)? as usize;
        let header_size = read_u64(data, 16, big_endian)? as usize;
        if header_size != 64 {
            bail!("Unexpected BND4 header size {header_size}");
        }
        let version = String::from_utf8_lossy(&data[24..32])
            .trim_end_matches('\0')
            .to_owned();
        let entry_header_size = read_u64(data, 32, big_endian)? as usize;
        let unicode = data[48] != 0;
        let raw_format = data[49];
        let format = decode_format(raw_format, bit_big_endian);
        let extended = data[50];

        // SoulsFormats BND4 format bit flags (in canonical big-endian bit order):
        // bit 1 (0x02): HasIDs
        // bit 2 (0x04): HasNames1
        // bit 3 (0x08): HasNames2
        // bit 4 (0x10): LongOffsets (u64 data_offset vs u32)
        // bit 5 (0x20): HasCompression (uncompressed_size present)
        let has_ids = (format & 0x02) != 0;
        let has_names = (format & 0x0C) != 0;
        let long_offsets = (format & 0x10) != 0;
        let has_compression = (format & 0x20) != 0;

        let mut files = Vec::with_capacity(file_count);
        let mut cursor = 64usize;
        for idx in 0..file_count {
            let entry_start = cursor;
            if entry_start + entry_header_size > data.len() {
                bail!("BND4 entry {idx} header out of bounds");
            }
            let raw_flags = data[cursor];
            let flags = decode_format(raw_flags, bit_big_endian);
            cursor += 8; // flags(1) + pad(3) + minus_one(4)

            let compressed_size = read_u64(data, cursor, big_endian)? as usize;
            cursor += 8;

            let uncompressed_size = if has_compression {
                let sz = read_u64(data, cursor, big_endian)? as usize;
                cursor += 8;
                sz
            } else {
                compressed_size
            };

            let data_offset = if long_offsets {
                let off = read_u64(data, cursor, big_endian)? as usize;
                cursor += 8;
                off
            } else {
                let off = read_u32(data, cursor, big_endian)? as usize;
                cursor += 4;
                off
            };

            let id = if has_ids {
                let v = read_i32(data, cursor, big_endian)?;
                cursor += 4;
                v
            } else {
                idx as i32
            };

            let name = if has_names {
                let name_off = read_u32(data, cursor, big_endian)? as usize;
                if name_off > 0 && name_off < data.len() {
                    if unicode {
                        read_utf16_z(data, name_off, big_endian)
                    } else {
                        read_ascii_z(data, name_off)
                    }
                } else {
                    format!("entry_{id}")
                }
            } else {
                format!("entry_{id}")
            };

            cursor = entry_start + entry_header_size;

            let slice = data
                .get(data_offset..data_offset.saturating_add(compressed_size))
                .ok_or_else(|| anyhow!("BND4 entry '{name}' data out of bounds"))?;
            let is_compressed = (flags & 0x01) != 0;
            let bytes = if is_compressed {
                let mut dec = ZlibDecoder::new(slice);
                let mut out = Vec::with_capacity(uncompressed_size);
                dec.read_to_end(&mut out)?;
                out
            } else {
                slice.to_vec()
            };

            files.push(Bnd4Entry {
                id,
                flags: flags & !0x01, // store uncompressed cleanly
                name,
                data: bytes,
            });
        }

        Ok(Self {
            version,
            format,
            extended,
            unicode,
            big_endian,
            bit_big_endian,
            files,
        })
    }

    /// Serialize this BND4 archive back into standard Elden Ring BND4 bytes with
    /// FromSoftware `Extended = 4` bucket hash table (`Format = IDs|Names1|Names2|Compression`,
    /// 32-bit offsets when < 4 GiB, 64-bit offsets otherwise).
    pub fn write(&self) -> Vec<u8> {
        let be = self.big_endian;
        let total_raw: usize = self.files.iter().map(|f| align16(f.data.len())).sum();
        let long_offsets = total_raw > (u32::MAX as usize - 64 * 1024 * 1024);
        // Canonical ER format: IDs(0x02) | Names1(0x04) | Names2(0x08) | Compression(0x20)
        // (+ LongOffsets(0x10) only if archive > ~4GB).
        let format: u8 = if long_offsets { 0x3E } else { 0x2E };
        let has_ids = true;
        let has_names = true;
        let has_compression = true;
        // flags+pad+minus1 (8) + comp_size (8) + uncomp_size (8) + data_off (4|8) + id (4) + name_off (4)
        let entry_header_size: usize = 8 + 8 + 8 + (if long_offsets { 8 } else { 4 }) + 4 + 4;

        let names_start = 64 + self.files.len() * entry_header_size;
        let mut name_blob = Vec::new();
        let mut name_offsets = Vec::with_capacity(self.files.len());
        for f in &self.files {
            name_offsets.push((names_start + name_blob.len()) as u32);
            if self.unicode {
                for u in f.name.encode_utf16() {
                    if be {
                        name_blob.extend_from_slice(&u.to_be_bytes());
                    } else {
                        name_blob.extend_from_slice(&u.to_le_bytes());
                    }
                }
                name_blob.extend_from_slice(&[0u8, 0u8]);
            } else {
                name_blob.extend_from_slice(f.name.as_bytes());
                name_blob.push(0);
            }
        }

        // Build FromSoftware Extended = 4 bucket hash table (aligned to 8 bytes after names)
        let hash_table_offset = align8(names_start + name_blob.len());
        let hash_table_blob = build_bnd4_hash_table(&self.files, hash_table_offset, be);

        // Pad data section start to 16-byte alignment
        let data_start = align16(hash_table_offset + hash_table_blob.len());
        let mut data_offsets = Vec::with_capacity(self.files.len());
        let mut data_blob = Vec::new();
        for f in &self.files {
            let aligned = align16(data_blob.len());
            data_blob.resize(aligned, 0);
            data_offsets.push((data_start + data_blob.len()) as u64);
            data_blob.extend_from_slice(&f.data);
        }

        let mut out = Vec::with_capacity(data_start + data_blob.len());
        // 64-byte header
        out.extend_from_slice(b"BND4");
        out.extend_from_slice(&[0, 0, 0, 0, 0]);
        out.push(if be { 1 } else { 0 });
        out.push(if self.bit_big_endian { 1 } else { 0 });
        out.push(0);
        push_u32(&mut out, self.files.len() as u32, be);
        push_u64(&mut out, 64, be);
        let mut ver = [0u8; 8];
        let vb = self.version.as_bytes();
        let vlen = vb.len().min(8);
        ver[..vlen].copy_from_slice(&vb[..vlen]);
        out.extend_from_slice(&ver);
        push_u64(&mut out, entry_header_size as u64, be);
        push_u64(&mut out, data_start as u64, be);
        out.push(if self.unicode { 1 } else { 0 });
        out.push(if self.bit_big_endian { reverse_bits(format) } else { format });
        out.push(4); // extended = 4 (FromSoftware bucket hash table!)
        out.push(0);
        push_u32(&mut out, 0, be);
        push_u64(&mut out, hash_table_offset as u64, be);

        // Entry headers
        for (i, f) in self.files.iter().enumerate() {
            let raw_flags = if self.bit_big_endian {
                reverse_bits(0x40)
            } else {
                0x40
            };
            out.push(raw_flags);
            out.extend_from_slice(&[0, 0, 0]);
            push_i32(&mut out, -1, be);
            push_u64(&mut out, f.data.len() as u64, be);
            if has_compression {
                push_u64(&mut out, f.data.len() as u64, be);
            }
            if long_offsets {
                push_u64(&mut out, data_offsets[i], be);
            } else {
                push_u32(&mut out, data_offsets[i] as u32, be);
            }
            if has_ids {
                push_i32(&mut out, f.id, be);
            }
            if has_names {
                push_u32(&mut out, name_offsets[i], be);
            }
        }

        out.extend_from_slice(&name_blob);
        out.resize(hash_table_offset, 0);
        out.extend_from_slice(&hash_table_blob);
        out.resize(data_start, 0);
        out.extend_from_slice(&data_blob);
        out
    }

    pub fn summaries(&self) -> Vec<Bnd4EntrySummary> {
        self.files
            .iter()
            .map(|f| {
                let lower = f.name.to_ascii_lowercase();
                let kind = if lower.ends_with(".param") {
                    "param"
                } else if lower.ends_with(".hks") || lower.ends_with(".lua") {
                    "hks_lua"
                } else if lower.ends_with(".tae") {
                    "tae_anim_event"
                } else if lower.ends_with(".hkx") {
                    "havok_hkx"
                } else if lower.ends_with(".fmg") {
                    "text_fmg"
                } else if lower.ends_with(".tpf") || lower.ends_with(".matbin") {
                    "material_texture"
                } else if lower.ends_with(".flver") {
                    "mesh_flver"
                } else {
                    "binary"
                };
                Bnd4EntrySummary {
                    id: f.id,
                    name: f.name.clone(),
                    size: f.data.len(),
                    kind: kind.into(),
                }
            })
            .collect()
    }
}

fn align8(n: usize) -> usize {
    (n + 7) & !7
}

fn align16(n: usize) -> usize {
    (n + 15) & !15
}

/// Exact FromSoftware `SFUtil.FromPathHash` (37-multiplier over `/`-prefixed lowercase POSIX path).
pub fn from_path_hash(path: &str) -> u32 {
    let norm = path.trim().replace('\\', "/").to_ascii_lowercase();
    let with_slash = if norm.starts_with('/') {
        norm
    } else {
        format!("/{norm}")
    };
    with_slash
        .bytes()
        .fold(0u32, |h, b| h.wrapping_mul(37).wrapping_add(b as u32))
}

fn is_prime(n: usize) -> bool {
    if n < 2 {
        return false;
    }
    if n == 2 || n == 3 {
        return true;
    }
    if n % 2 == 0 || n % 3 == 0 {
        return false;
    }
    let mut i = 5usize;
    while i * i <= n {
        if n % i == 0 || n % (i + 2) == 0 {
            return false;
        }
        i += 6;
    }
    true
}

fn bnd4_bucket_count(file_count: usize) -> usize {
    let mut c = (file_count / 7).max(2);
    while !is_prime(c) {
        c += 1;
    }
    c
}

/// Build FromSoftware `Extended = 4` BND4 bucket hash table bytes.
fn build_bnd4_hash_table(files: &[Bnd4Entry], hash_table_offset: usize, be: bool) -> Vec<u8> {
    let bucket_count = bnd4_bucket_count(files.len());
    let mut buckets: Vec<Vec<(u32, u32)>> = vec![Vec::new(); bucket_count];
    for (idx, f) in files.iter().enumerate() {
        let h = from_path_hash(&f.name);
        let b = (h as usize) % bucket_count;
        buckets[b].push((h, idx as u32));
    }

    let hashes_offset = hash_table_offset + 16 + bucket_count * 8;
    let mut out = Vec::with_capacity(16 + bucket_count * 8 + files.len() * 8);
    // 16-byte hash table header
    push_u64(&mut out, hashes_offset as u64, be);
    push_u32(&mut out, bucket_count as u32, be);
    out.push(0x10); // header_size
    out.push(0x08); // bucket_size
    out.push(0x08); // hash_size
    out.push(0x00);

    // Bucket descriptors: (count: u32, start_index: u32)
    let mut flat_hashes: Vec<(u32, u32)> = Vec::with_capacity(files.len());
    for group in buckets {
        let start = flat_hashes.len() as u32;
        let count = group.len() as u32;
        push_u32(&mut out, count, be);
        push_u32(&mut out, start, be);
        flat_hashes.extend(group);
    }

    // Path hash entries: (hash: u32, file_index: u32)
    for (h, file_idx) in flat_hashes {
        push_u32(&mut out, h, be);
        push_u32(&mut out, file_idx, be);
    }
    out
}

fn push_u32(out: &mut Vec<u8>, v: u32, be: bool) {
    if be {
        out.extend_from_slice(&v.to_be_bytes());
    } else {
        out.extend_from_slice(&v.to_le_bytes());
    }
}

fn push_i32(out: &mut Vec<u8>, v: i32, be: bool) {
    push_u32(out, v as u32, be);
}

fn push_u64(out: &mut Vec<u8>, v: u64, be: bool) {
    if be {
        out.extend_from_slice(&v.to_be_bytes());
    } else {
        out.extend_from_slice(&v.to_le_bytes());
    }
}
