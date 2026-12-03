//! Shared, lossless in-memory storage for tool details. Cloning a transcript
//! shares these bytes rather than duplicating them in the companion dock.

use flate2::{Compression, read::ZlibDecoder, write::ZlibEncoder};
use std::{
    borrow::Cow,
    io::{Read, Write},
    sync::Arc,
};

#[derive(Clone)]
pub enum CompactText {
    Raw(Arc<str>),
    Compressed { bytes: Arc<[u8]>, len: usize },
}

impl std::fmt::Debug for CompactText {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompactText")
            .field("len", &self.len())
            .finish()
    }
}

impl Default for CompactText {
    fn default() -> Self {
        Self::Raw(Arc::from(""))
    }
}

impl From<String> for CompactText {
    fn from(text: String) -> Self {
        let len = text.len();
        if len > 1024 {
            let mut encoder = ZlibEncoder::new(Vec::new(), Compression::fast());
            if encoder.write_all(text.as_bytes()).is_ok()
                && let Ok(bytes) = encoder.finish()
                && bytes.len() < len
            {
                return Self::Compressed {
                    bytes: bytes.into(),
                    len,
                };
            }
        }
        Self::Raw(text.into())
    }
}

impl CompactText {
    pub fn len(&self) -> usize {
        match self {
            Self::Raw(text) => text.len(),
            Self::Compressed { len, .. } => *len,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn to_string_lossy(&self) -> Cow<'_, str> {
        match self {
            Self::Raw(text) => Cow::Borrowed(text),
            Self::Compressed { bytes, len } => {
                let mut text = String::with_capacity(*len);
                match ZlibDecoder::new(bytes.as_ref()).read_to_string(&mut text) {
                    Ok(_) => Cow::Owned(text),
                    Err(_) => Cow::Borrowed("[Unable to decode tool payload]"),
                }
            }
        }
    }

    pub(super) fn value(&self) -> serde_json::Value {
        Self::parse(&self.to_string_lossy())
    }

    pub(crate) fn parse(raw: &str) -> serde_json::Value {
        if raw.is_empty() {
            serde_json::Value::Null
        } else if raw.trim_start().starts_with(['{', '[']) {
            serde_json::from_str(raw).unwrap_or_else(|_| serde_json::Value::String(raw.into()))
        } else {
            serde_json::Value::String(raw.into())
        }
    }
}
