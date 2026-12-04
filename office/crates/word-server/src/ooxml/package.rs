// Bounded OPC ZIP32 transport: ZIP metadata is regenerated; part payloads are not.
use anyhow::{Context, Result, bail, ensure};
use flate2::{Compression, read::DeflateDecoder, write::DeflateEncoder};
use std::{
    collections::BTreeMap,
    io::{Read, Write},
};

pub type Parts = BTreeMap<String, Vec<u8>>;
const MAX_UNPACKED: usize = 128 * 1024 * 1024;
const MAX_PARTS: usize = 8192;
fn at(bytes: &[u8], i: usize, n: usize) -> Result<&[u8]> {
    bytes.get(i..i + n).context("truncated ZIP")
}
fn u16at(bytes: &[u8], i: usize) -> Result<usize> {
    Ok(u16::from_le_bytes(at(bytes, i, 2)?.try_into()?) as usize)
}
fn u32at(bytes: &[u8], i: usize) -> Result<usize> {
    Ok(u32::from_le_bytes(at(bytes, i, 4)?.try_into()?) as usize)
}

pub fn read(bytes: &[u8]) -> Result<Parts> {
    let e = (bytes.len().saturating_sub(65_557)..bytes.len().saturating_sub(21))
        .rev()
        .find(|&i| {
            bytes.get(i..i + 4) == Some(b"PK\x05\x06")
                && u16at(bytes, i + 20).is_ok_and(|n| i + 22 + n == bytes.len())
        })
        .context("ZIP end record not found")?;
    let count = u16at(bytes, e + 10)?;
    let mut c = u32at(bytes, e + 16)?;
    ensure!(
        count <= MAX_PARTS
            && u16at(bytes, e + 4)? == 0
            && u16at(bytes, e + 6)? == 0
            && u16at(bytes, e + 8)? == count
            && c + u32at(bytes, e + 12)? == e,
        "unsupported ZIP directory"
    );
    let mut parts = Parts::new();
    let mut total = 0;
    for _ in 0..count {
        ensure!(
            at(bytes, c, 4)? == b"PK\x01\x02",
            "invalid ZIP directory entry"
        );
        ensure!(
            u16at(bytes, c + 8)? & (1 | 64) == 0 && u16at(bytes, c + 34)? == 0,
            "encrypted or split ZIP is unsupported"
        );
        let method = u16at(bytes, c + 10)?;
        let crc = u32at(bytes, c + 16)?;
        let compressed = u32at(bytes, c + 20)?;
        let size = u32at(bytes, c + 24)?;
        total += size;
        ensure!(total <= MAX_UNPACKED, "DOCX exceeds decompression budget");
        let name_len = u16at(bytes, c + 28)?;
        let name = std::str::from_utf8(at(bytes, c + 46, name_len)?)?;
        let local = u32at(bytes, c + 42)?;
        c += 46 + name_len + u16at(bytes, c + 30)? + u16at(bytes, c + 32)?;
        ensure!(c <= e, "invalid ZIP directory size");
        ensure!(
            at(bytes, local, 4)? == b"PK\x03\x04",
            "invalid ZIP local header"
        );
        let local_len = u16at(bytes, local + 26)?;
        ensure!(
            at(bytes, local + 30, local_len)? == name.as_bytes(),
            "inconsistent ZIP part name"
        );
        let data = at(
            bytes,
            local + 30 + local_len + u16at(bytes, local + 28)?,
            compressed,
        )?;
        let decoded = match method {
            0 => {
                ensure!(compressed == size, "invalid stored part size");
                data.to_vec()
            }
            8 => {
                let mut out = Vec::new();
                DeflateDecoder::new(data)
                    .take(size as u64 + 1)
                    .read_to_end(&mut out)?;
                out
            }
            _ => bail!("unsupported ZIP compression method {method}"),
        };
        ensure!(
            decoded.len() == size && crc32fast::hash(&decoded) as usize == crc,
            "invalid ZIP part checksum: {name}"
        );
        if name.ends_with('/') {
            continue;
        }
        ensure!(
            !name.contains(['\\', '\0'])
                && !name
                    .split('/')
                    .any(|n| n.is_empty() || n == "." || n == ".."),
            "invalid OPC part name"
        );
        ensure!(
            parts.insert(name.to_owned(), decoded).is_none(),
            "duplicate OPC part {name}"
        );
    }
    ensure!(c == e, "invalid ZIP directory size");
    Ok(parts)
}
fn p16(out: &mut Vec<u8>, n: usize) {
    out.extend((n as u16).to_le_bytes());
}
fn p32(out: &mut Vec<u8>, n: usize) {
    out.extend((n as u32).to_le_bytes());
}
pub fn write(parts: &Parts) -> Result<Vec<u8>> {
    ensure!(
        parts.len() <= MAX_PARTS && parts.values().map(Vec::len).sum::<usize>() <= MAX_UNPACKED,
        "DOCX exceeds package budget"
    );
    let mut out = Vec::new();
    let mut central = Vec::new();
    for (name, raw) in parts {
        ensure!(name.len() <= u16::MAX as usize, "OPC part name too long");
        let mut deflate = DeflateEncoder::new(Vec::new(), Compression::fast());
        deflate.write_all(raw)?;
        let compressed = deflate.finish()?;
        let offset = out.len();
        let mut common = Vec::new();
        p16(&mut common, 20);
        p16(&mut common, 0x800);
        p16(&mut common, 8);
        p16(&mut common, 0);
        p16(&mut common, 0x21);
        common.extend(crc32fast::hash(raw).to_le_bytes());
        p32(&mut common, compressed.len());
        p32(&mut common, raw.len());
        p16(&mut common, name.len());
        p16(&mut common, 0);
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(name.as_bytes());
        out.extend(compressed);
        central.extend(b"PK\x01\x02");
        p16(&mut central, 20);
        central.extend(&common);
        central.extend([0; 10]);
        p32(&mut central, offset);
        central.extend(name.as_bytes());
    }
    let e = out.len();
    let n = central.len();
    out.extend(central);
    out.extend(b"PK\x05\x06");
    p16(&mut out, 0);
    p16(&mut out, 0);
    p16(&mut out, parts.len());
    p16(&mut out, parts.len());
    p32(&mut out, n);
    p32(&mut out, e);
    p16(&mut out, 0);
    Ok(out)
}
