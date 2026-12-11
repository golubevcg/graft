//! Graft's library: the catalog (photos, the folders they were added from, groups, ratings,
//! flags), importing, `.graft` edit files next to each photo, and cached thumbnails.
//!
//! Photos are never moved or written; an import copies them only when asked to.

mod catalog;
mod formats;
pub mod import;
mod sidecar;
mod thumbs;

use std::io::{self, Write};
use std::path::{Path, PathBuf};

pub use catalog::{
    Catalog, CatalogError, Flag, Folder, FolderId, Group, GroupId, Imported, Photo, PhotoId,
    Removed, Sort, Source, View, day_of, year_of,
};
pub use formats::{EDITABLE, FileKind, RAW, file_kind};
pub use import::Found;
pub use sidecar::{EXTENSION, SidecarError, load_edit, save_edit, sidecar_path};
pub use thumbs::{PREVIEW_EDGE, THUMB_EDGE, ThumbnailCache, preview};

/// Graft's app-data folder: `GRAFT_HOME` if set, otherwise the platform's data folder
/// (`%APPDATA%\Graft` on Windows, `~/Library/Application Support/Graft` on macOS,
/// `~/.local/share/Graft` on Linux).
pub fn app_dir() -> PathBuf {
    if let Some(home) = std::env::var_os("GRAFT_HOME") {
        return PathBuf::from(home);
    }
    dirs::data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("Graft")
}

/// Writes `bytes` to a temporary file beside `path`, then renames it over `path`, so a crash
/// never leaves a half-written file.
pub(crate) fn write_atomically(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let mut tmp = path.as_os_str().to_owned();
    tmp.push(".tmp");
    let tmp = PathBuf::from(tmp);
    {
        let mut f = std::fs::File::create(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
    }
    std::fs::rename(&tmp, path)
}
