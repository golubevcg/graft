//! `.graft` edit files, saved next to each photo (`R0000462.jpg` → `R0000462.jpg.graft`).
//!
//! The photo itself is never written. The file holds the edit (the `graft-core` document
//! format) plus the photo's file name and size, to notice a different photo under the same name.

use std::io;
use std::path::{Path, PathBuf};

use graft_core::{Document, LoadError};
use serde::{Deserialize, Serialize};

pub const EXTENSION: &str = "graft";

/// Where the edit of `photo` is saved.
pub fn sidecar_path(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".");
    name.push(EXTENSION);
    PathBuf::from(name)
}

#[derive(Serialize, Deserialize)]
struct SidecarFile {
    /// Sidecar format.
    graft: u32,
    photo: PhotoInfo,
    edit: serde_json::Value,
}

#[derive(Serialize, Deserialize)]
struct PhotoInfo {
    file: String,
    bytes: u64,
}

const FORMAT: u32 = 1;

#[derive(Debug)]
pub enum SidecarError {
    Io(io::Error),
    Json(serde_json::Error),
    Format(u32),
    Edit(LoadError),
}

impl std::fmt::Display for SidecarError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            SidecarError::Io(e) => write!(f, "cannot read the edit file: {e}"),
            SidecarError::Json(e) => write!(f, "the edit file is damaged: {e}"),
            SidecarError::Format(v) => write!(f, "edit file format {v} is newer than this build"),
            SidecarError::Edit(e) => write!(f, "the edit can't be loaded: {e}"),
        }
    }
}

impl std::error::Error for SidecarError {}

/// The saved edit of `photo`, or `None` if it was never edited.
pub fn load_edit(photo: &Path) -> Result<Option<Document>, SidecarError> {
    let json = match std::fs::read_to_string(sidecar_path(photo)) {
        Ok(json) => json,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(SidecarError::Io(e)),
    };
    let file: SidecarFile = serde_json::from_str(&json).map_err(SidecarError::Json)?;
    if file.graft > FORMAT {
        return Err(SidecarError::Format(file.graft));
    }
    Document::from_json(&file.edit.to_string())
        .map(Some)
        .map_err(SidecarError::Edit)
}

/// Saves the edit of `photo` next to it (atomically) and returns the file's path.
pub fn save_edit(photo: &Path, doc: &Document) -> io::Result<PathBuf> {
    let edit: serde_json::Value = serde_json::from_str(&doc.to_json()).map_err(io::Error::other)?;
    let file = SidecarFile {
        graft: FORMAT,
        photo: PhotoInfo {
            file: photo
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default(),
            bytes: std::fs::metadata(photo).map_or(0, |m| m.len()),
        },
        edit,
    };
    let json = serde_json::to_string_pretty(&file).map_err(io::Error::other)?;
    let path = sidecar_path(photo);
    crate::write_atomically(&path, json.as_bytes())?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::{Command, Graph, NodeId, NodeKind, Params};

    #[test]
    fn round_trip_next_to_the_photo() {
        let dir = std::env::temp_dir().join(format!("graft-sidecar-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let photo = dir.join("R0000462.jpg");
        std::fs::write(&photo, b"original bytes").unwrap();
        assert_eq!(sidecar_path(&photo), dir.join("R0000462.jpg.graft"));
        assert!(load_edit(&photo).unwrap().is_none(), "never edited");

        let mut doc =
            Document::new(Graph::chain(&[(NodeKind::Exposure, Params::default())]).unwrap());
        doc.apply(Command::SetParam {
            id: NodeId(1),
            key: "ev".into(),
            value: 0.35.into(),
        })
        .unwrap();
        let path = save_edit(&photo, &doc).unwrap();
        assert!(path.exists());
        let loaded = load_edit(&photo).unwrap().unwrap();
        assert_eq!(**loaded.graph(), **doc.graph());
        assert_eq!(
            std::fs::read(&photo).unwrap(),
            b"original bytes",
            "the photo is untouched"
        );
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.contains("\"file\": \"R0000462.jpg\""), "{text}");

        std::fs::write(&path, "{ not json").unwrap();
        assert!(matches!(load_edit(&photo), Err(SidecarError::Json(_))));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
