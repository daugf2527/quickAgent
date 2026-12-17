//! Decode outside the UI thread. Copy pixels, not the file name or a scaled preview.
use super::{DownloadAssetSource, KernelClient, download_asset};
use anyhow::{Context, Result, ensure};
use arboard::{Clipboard, ImageData};
use std::io::{Cursor, Read};
use std::path::Path;

const MAX_BYTES: u64 = 128 * 1024 * 1024;

fn decode(path: &Path) -> Result<ImageData<'static>> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    ensure!(bytes.len() as u64 <= MAX_BYTES, "图片文件过大");
    let (width, height, rgba) = if image::guess_format(&bytes).is_ok() {
        let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
        let mut limits = image::Limits::default();
        limits.max_alloc = Some(MAX_BYTES);
        limits.max_image_width = Some(16384);
        limits.max_image_height = Some(16384);
        reader.limits(limits);
        let img = reader.decode()?.into_rgba8();
        (img.width(), img.height(), img.into_raw())
    } else {
        let mut options = resvg::usvg::Options::default();
        // A document may be untrusted; do not resolve external files named by an SVG.
        options.image_href_resolver.resolve_string = Box::new(|_, _| None);
        let tree = resvg::usvg::Tree::from_data(&bytes, &options).context("无法解码图片")?;
        let size = tree.size().to_int_size();
        let (w, h) = (size.width(), size.height());
        ensure!(u64::from(w) * u64::from(h) <= MAX_BYTES / 4, "图片尺寸过大");
        let mut pixmap = tiny_skia::Pixmap::new(w, h).context("无法创建图片")?;
        resvg::render(
            &tree,
            tiny_skia::Transform::identity(),
            &mut pixmap.as_mut(),
        );
        for px in pixmap.data_mut().chunks_exact_mut(4) {
            let alpha = u32::from(px[3]);
            if alpha != 0 && alpha != 255 {
                for channel in &mut px[..3] {
                    *channel = ((u32::from(*channel) * 255 + alpha / 2) / alpha) as u8;
                }
            }
        }
        (w, h, pixmap.take())
    };
    Ok(ImageData {
        width: width as usize,
        height: height as usize,
        bytes: rgba.into(),
    })
}

pub(crate) fn copy_image(
    client: Option<&KernelClient>,
    source: &DownloadAssetSource,
) -> Result<()> {
    let image = if let DownloadAssetSource::LocalFile { path, .. } = source {
        decode(path)?
    } else {
        // Reuse the existing task-scoped fetcher without adding a file to Downloads.
        let temp = tempfile::tempdir()?;
        let file = download_asset(client, temp.path(), source)?;
        decode(&file.saved_path)?
    };
    // On X11 the clipboard owner must stay alive after set_image returns.
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        static OWNER: std::sync::Mutex<Option<Clipboard>> = std::sync::Mutex::new(None);
        let mut owner = OWNER.lock().map_err(|_| anyhow::anyhow!("剪贴板不可用"))?;
        if owner.is_none() {
            *owner = Some(Clipboard::new()?);
        }
        owner.as_mut().context("剪贴板不可用")?.set_image(image)?;
    }
    #[cfg(any(windows, target_os = "macos"))]
    Clipboard::new()?.set_image(image)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_clipboard_decodes_pixels_not_a_filename() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("assets/icons/icon.png");
        let data = decode(&path).unwrap();
        assert_eq!((data.width, data.height), (512, 512));
        assert_eq!(data.bytes.len(), 512 * 512 * 4);
        assert_eq!(data.bytes[3], 0);
    }

    #[test]
    fn image_clipboard_svg_preserves_straight_alpha_and_rejects_oversize() {
        let file = tempfile::NamedTempFile::new().unwrap();
        std::fs::write(file.path(), r#"<svg xmlns="http://www.w3.org/2000/svg" width="2" height="1"><rect width="1" height="1" fill="red" opacity=".5"/></svg>"#).unwrap();
        let data = decode(file.path()).unwrap();
        assert_eq!((data.width, data.height), (2, 1));
        assert_eq!(data.bytes[0], 255);
        assert!(matches!(data.bytes[3], 127 | 128));
        assert_eq!(data.bytes[7], 0);
        std::fs::write(
            file.path(),
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="20000" height="20000"/>"#,
        )
        .unwrap();
        assert!(decode(file.path()).is_err());
        std::fs::write(file.path(), b"not an image").unwrap();
        assert!(decode(file.path()).is_err());
    }
}
