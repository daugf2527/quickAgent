//! Pure-Rust in-process Linux X11 / XWayland clipboard reader via `x11rb`.
//!
//! Works without any external `xclip` or `wl-paste` binary installed on the host,
//! including `INCR` chunked transfer for large screenshot PNGs (> 256 KB).

use std::path::Path;
use std::time::{Duration, Instant};

use x11rb::connection::Connection;
use x11rb::protocol::Event;
use x11rb::protocol::xproto::{
    Atom, AtomEnum, ConnectionExt, CreateWindowAux, EventMask, Property, Window, WindowClass,
};

const MAX_CLIPBOARD_BYTES: usize = 32 * 1024 * 1024;

struct X11Clipboard {
    conn: x11rb::rust_connection::RustConnection,
    win: Window,
    clipboard: Atom,
    targets: Atom,
    incr: Atom,
    prop: Atom,
}

impl X11Clipboard {
    fn connect() -> Option<Self> {
        let (conn, screen_num) = x11rb::connect(None).ok()?;
        let screen = conn.setup().roots.get(screen_num)?;
        let win = conn.generate_id().ok()?;
        let aux = CreateWindowAux::new().event_mask(EventMask::PROPERTY_CHANGE);
        conn.create_window(
            x11rb::COPY_DEPTH_FROM_PARENT,
            win,
            screen.root,
            0,
            0,
            1,
            1,
            0,
            WindowClass::INPUT_OUTPUT,
            0,
            &aux,
        )
        .ok()?;

        let clipboard = Self::intern(&conn, b"CLIPBOARD")?;
        let targets = Self::intern(&conn, b"TARGETS")?;
        let incr = Self::intern(&conn, b"INCR")?;
        let prop = Self::intern(&conn, b"QUICKAGENT_CLIP_PROP")?;
        conn.flush().ok()?;

        Some(Self {
            conn,
            win,
            clipboard,
            targets,
            incr,
            prop,
        })
    }

    fn intern(conn: &x11rb::rust_connection::RustConnection, name: &[u8]) -> Option<Atom> {
        let reply = conn.intern_atom(false, name).ok()?.reply().ok()?;
        (reply.atom != 0).then_some(reply.atom)
    }

    fn read_selection(&self, target: Atom, timeout: Duration) -> Option<Vec<u8>> {
        self.conn.delete_property(self.win, self.prop).ok()?;
        self.conn
            .convert_selection(
                self.win,
                self.clipboard,
                target,
                self.prop,
                x11rb::CURRENT_TIME,
            )
            .ok()?;
        self.conn.flush().ok()?;

        let deadline = Instant::now() + timeout;
        loop {
            while let Ok(Some(ev)) = self.conn.poll_for_event() {
                if let Event::SelectionNotify(notify) = ev
                    && notify.requestor == self.win
                    && notify.selection == self.clipboard
                {
                    if notify.property == 0 {
                        return None;
                    }
                    return self.read_property_or_incr(deadline);
                }
            }
            if Instant::now() >= deadline {
                return None;
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn read_property_or_incr(&self, deadline: Instant) -> Option<Vec<u8>> {
        let reply = self
            .conn
            .get_property(
                true,
                self.win,
                self.prop,
                AtomEnum::ANY,
                0,
                (MAX_CLIPBOARD_BYTES / 4) as u32,
            )
            .ok()?
            .reply()
            .ok()?;

        if reply.type_ != self.incr {
            return Some(reply.value);
        }

        // Incremental transfer (`INCR`) for large images/files.
        let mut buf = Vec::new();
        let incr_deadline = deadline.max(Instant::now() + Duration::from_secs(2));
        loop {
            while let Ok(Some(ev)) = self.conn.poll_for_event() {
                if let Event::PropertyNotify(pn) = ev
                    && pn.window == self.win
                    && pn.atom == self.prop
                    && pn.state == Property::NEW_VALUE
                {
                    let chunk = self
                        .conn
                        .get_property(
                            true,
                            self.win,
                            self.prop,
                            AtomEnum::ANY,
                            0,
                            (MAX_CLIPBOARD_BYTES / 4) as u32,
                        )
                        .ok()?
                        .reply()
                        .ok()?;
                    if chunk.value.is_empty() {
                        return Some(buf);
                    }
                    if buf.len().saturating_add(chunk.value.len()) > MAX_CLIPBOARD_BYTES {
                        return None;
                    }
                    buf.extend_from_slice(&chunk.value);
                }
            }
            if Instant::now() >= incr_deadline {
                return (!buf.is_empty()).then_some(buf);
            }
            std::thread::sleep(Duration::from_millis(4));
        }
    }

    fn list_target_atoms(&self) -> Vec<Atom> {
        let Some(raw) = self.read_selection(self.targets, Duration::from_millis(450)) else {
            return Vec::new();
        };
        raw.chunks_exact(4)
            .map(|c| u32::from_ne_bytes([c[0], c[1], c[2], c[3]]))
            .filter(|&a| a != 0)
            .collect()
    }
}

impl Drop for X11Clipboard {
    fn drop(&mut self) {
        let _ = self.conn.destroy_window(self.win);
        let _ = self.conn.flush();
    }
}

/// Read copied local files (`text/uri-list` / `x-special/gnome-copied-files`) or clipboard images
/// (`image/png`, `image/jpeg`, `image/webp`) directly via pure-Rust X11/XWayland protocol.
/// Returns `Some(paths)` when X11 clipboard was reachable (empty vec if clipboard holds plain text),
/// or `None` when X11 connection is unavailable.
pub(crate) fn read_x11_clipboard_files_or_image(ts: u128) -> Option<Vec<String>> {
    let clip = X11Clipboard::connect()?;
    let atoms = clip.list_target_atoms();
    if atoms.is_empty() {
        return Some(Vec::new());
    }
    let has_atom = |name: &[u8]| -> Option<Atom> {
        let atom = X11Clipboard::intern(&clip.conn, name)?;
        atoms.contains(&atom).then_some(atom)
    };

    for uri_mime in [b"text/uri-list".as_slice(), b"x-special/gnome-copied-files".as_slice()] {
        if let Some(atom) = has_atom(uri_mime)
            && let Some(raw) = clip.read_selection(atom, Duration::from_millis(600))
        {
            let files: Vec<String> = super::parse_clipboard_file_uri_list(&String::from_utf8_lossy(&raw))
                .into_iter()
                .filter(|p| Path::new(p).is_file())
                .collect();
            if !files.is_empty() {
                return Some(files);
            }
        }
    }

    let has_text = has_atom(b"UTF8_STRING").is_some()
        || has_atom(b"text/plain;charset=utf-8").is_some()
        || has_atom(b"text/plain").is_some();
    if !has_text {
        for (mime, ext) in [
            (b"image/png".as_slice(), "png"),
            (b"image/jpeg".as_slice(), "jpg"),
            (b"image/webp".as_slice(), "webp"),
        ] {
            if let Some(atom) = has_atom(mime)
                && let Some(bytes) = clip.read_selection(atom, Duration::from_millis(1200))
                && bytes.len() > 32
            {
                let img_file = std::env::temp_dir().join(format!("quickagent-paste-{ts}.{ext}"));
                if std::fs::write(&img_file, &bytes).is_ok() {
                    return Some(vec![img_file.to_string_lossy().replace('\\', "/")]);
                }
            }
        }
    }

    Some(Vec::new())
}

/// Pure-Rust X11/XWayland plain-text clipboard fallback (zero `xclip` dependency).
pub(crate) fn read_x11_clipboard_text() -> Option<String> {
    let clip = X11Clipboard::connect()?;
    for mime in [
        b"UTF8_STRING".as_slice(),
        b"text/plain;charset=utf-8".as_slice(),
        b"text/plain".as_slice(),
    ] {
        if let Some(atom) = X11Clipboard::intern(&clip.conn, mime)
            && let Some(bytes) = clip.read_selection(atom, Duration::from_millis(500))
        {
            let s = String::from_utf8_lossy(&bytes).into_owned();
            if !s.is_empty() {
                return Some(s);
            }
        }
    }
    None
}
