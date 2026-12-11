//! Which files Graft can open.

use std::path::Path;

/// Rendered image formats (8 or 16 bits per channel, colour-managed by their ICC profile).
pub const EDITABLE: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "webp"];

/// Camera RAW formats, decoded by LibRaw.
pub const RAW: &[&str] = &[
    "3fr", "arw", "cr2", "cr3", "crw", "dcr", "dng", "erf", "iiq", "kdc", "mef", "mos", "mrw",
    "nef", "nrw", "orf", "pef", "raf", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Editable,
    Raw,
    Other,
}

pub fn file_kind(path: &Path) -> FileKind {
    let Some(ext) = path.extension().map(|e| e.to_string_lossy().to_lowercase()) else {
        return FileKind::Other;
    };
    if EDITABLE.contains(&ext.as_str()) {
        FileKind::Editable
    } else if RAW.contains(&ext.as_str()) {
        FileKind::Raw
    } else {
        FileKind::Other
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds() {
        assert_eq!(file_kind(Path::new("a/B.JPG")), FileKind::Editable);
        assert_eq!(file_kind(Path::new("x.tiff")), FileKind::Editable);
        assert_eq!(file_kind(Path::new("R0001.DNG")), FileKind::Raw);
        assert_eq!(file_kind(Path::new("R0001.jpg.graft")), FileKind::Other);
        assert_eq!(file_kind(Path::new("noext")), FileKind::Other);
    }
}
