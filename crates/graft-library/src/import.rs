//! Importing: finding the photos in what was dropped (or picked), reading when each was taken,
//! and, when asked, copying them into Graft's photo folder first. The catalog then references
//! them ([`crate::Catalog::import`]).

use std::io::{self, Read};
use std::path::{Path, PathBuf};

use crate::formats::{FileKind, file_kind};

/// A photo an import found.
#[derive(Clone, Debug, PartialEq)]
pub struct Found {
    pub path: PathBuf,
    /// The folder it is filed under: the dropped folder it was in, or its own folder.
    pub root: PathBuf,
    pub size: u64,
    /// When it was taken (wall clock, seconds since 1970; see [`crate::Photo::taken`]).
    pub taken: i64,
    /// It already has a `.graft` edit file.
    pub edited: bool,
    pub raw: bool,
}

/// What dropped paths hold, listed (quick: no file is opened).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listed {
    /// Each photo and the folder it is filed under.
    pub files: Vec<(PathBuf, PathBuf)>,
    /// Files that aren't photos Graft opens.
    pub other: usize,
    /// Where they come from: the folder dropped, or the folder holding the dropped files
    /// (their common folder, if several).
    pub from: PathBuf,
}

/// Lists the photos in dropped paths: folders with their subfolders (hidden ones skipped),
/// files as they are. In order: by folder, then name.
pub fn list(paths: &[PathBuf]) -> Listed {
    let mut listed = Listed::default();
    let mut roots = Vec::new();
    for path in paths {
        let path = std::path::absolute(path).unwrap_or_else(|_| path.clone());
        if path.is_dir() {
            let mut files = Vec::new();
            collect_files(&path, &mut files);
            files.sort();
            for f in files {
                match file_kind(&f) {
                    FileKind::Other => listed.other += 1,
                    _ => listed.files.push((f, path.clone())),
                }
            }
            roots.push(path);
        } else {
            let root = path
                .parent()
                .map_or_else(|| path.clone(), Path::to_path_buf);
            match file_kind(&path) {
                FileKind::Other => listed.other += 1,
                _ => listed.files.push((path, root.clone())),
            }
            roots.push(root);
        }
    }
    listed.from = common_folder(&roots).unwrap_or_default();
    listed
}

/// Reads each listed photo's size and when it was taken (the camera's clock, from the first
/// part of the file), and whether it has an edit file.
pub fn examine(listed: &Listed) -> Vec<Found> {
    listed
        .files
        .iter()
        .map(|(path, root)| {
            let (size, taken) = file_facts(path);
            Found {
                path: path.clone(),
                root: root.clone(),
                size,
                taken,
                edited: crate::sidecar_path(path).exists(),
                raw: file_kind(path) == FileKind::Raw,
            }
        })
        .collect()
}

/// The year most of the photos were taken in (where a copy goes).
pub fn main_year(found: &[Found]) -> Option<i32> {
    let mut years: Vec<(i32, usize)> = Vec::new();
    for f in found {
        let y = crate::catalog::year_of(f.taken);
        match years.iter_mut().find(|(year, _)| *year == y) {
            Some((_, n)) => *n += 1,
            None => years.push((y, 1)),
        }
    }
    years
        .into_iter()
        .max_by_key(|(y, n)| (*n, *y))
        .map(|(y, _)| y)
}

/// Copies photos into `dest`/<year taken>/<their folder's name>/ (subfolders kept), with
/// their edit files. A photo already there (same name and size) isn't copied again; a
/// different file of the same name gets "-2", "-3"… Returns the copies (filed under their new
/// folders) and the photos that couldn't be copied. `progress(done, of)` after each.
pub fn copy_into(
    found: &[Found],
    dest: &Path,
    mut progress: impl FnMut(usize, usize),
) -> (Vec<Found>, Vec<(PathBuf, io::Error)>) {
    let mut copies = Vec::new();
    let mut failed = Vec::new();
    for (i, f) in found.iter().enumerate() {
        let folder_name = f
            .root
            .file_name()
            .map_or_else(|| "Photos".into(), |n| n.to_os_string());
        let root = dest
            .join(crate::catalog::year_of(f.taken).to_string())
            .join(folder_name);
        let relative = f.path.strip_prefix(&f.root).map_or_else(
            |_| PathBuf::from(f.path.file_name().unwrap_or_default()),
            Path::to_path_buf,
        );
        match copy_one(&f.path, &root.join(relative), f.size) {
            Ok(path) => copies.push(Found {
                edited: f.edited || crate::sidecar_path(&path).exists(),
                path,
                root,
                ..f.clone()
            }),
            Err(e) => failed.push((f.path.clone(), e)),
        }
        progress(i + 1, found.len());
    }
    (copies, failed)
}

/// Copies `from` to `to` (or a free name beside it) through a `.part` file; its edit file too.
fn copy_one(from: &Path, to: &Path, size: u64) -> io::Result<PathBuf> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let mut target = to.to_path_buf();
    let mut n = 1;
    loop {
        match std::fs::metadata(&target) {
            Ok(m) if m.len() == size => return Ok(target), // Copied before.
            Ok(_) => {
                n += 1;
                let stem = to.file_stem().unwrap_or_default().to_string_lossy();
                let name = match to.extension() {
                    Some(ext) => format!("{stem}-{n}.{}", ext.to_string_lossy()),
                    None => format!("{stem}-{n}"),
                };
                target = to.with_file_name(name);
            }
            Err(_) => break,
        }
    }
    let mut part = target.clone().into_os_string();
    part.push(".part");
    let part = PathBuf::from(part);
    std::fs::copy(from, &part)?;
    std::fs::rename(&part, &target)?;
    let sidecar = crate::sidecar_path(from);
    if sidecar.exists() {
        let _ = std::fs::copy(&sidecar, crate::sidecar_path(&target));
    }
    Ok(target)
}

/// A file's size and when it was taken.
pub fn file_facts(path: &Path) -> (u64, i64) {
    let meta = std::fs::metadata(path).ok();
    let size = meta.as_ref().map_or(0, |m| m.len());
    let taken = exif_taken(path).unwrap_or_else(|| {
        // The file's time, as the local wall clock.
        meta.and_then(|m| m.modified().ok())
            .map(|t| {
                let local: chrono::DateTime<chrono::Local> = t.into();
                local.naive_local().and_utc().timestamp()
            })
            .unwrap_or(0)
    });
    (size, taken)
}

/// The camera's clock when the photo was taken (EXIF DateTimeOriginal, else DateTime), read
/// from the file's first megabyte: where JPEG and TIFF-based RAW files keep it.
fn exif_taken(path: &Path) -> Option<i64> {
    let mut head = Vec::new();
    std::fs::File::open(path)
        .ok()?
        .take(1 << 20)
        .read_to_end(&mut head)
        .ok()?;
    let mut reader = exif::Reader::new();
    reader.continue_on_error(true);
    let tiff = head.starts_with(b"II*\0") || head.starts_with(b"MM\0*");
    let result = if tiff {
        reader.read_raw(head)
    } else {
        reader.read_from_container(&mut io::Cursor::new(head))
    };
    let exif = match result {
        Ok(exif) => exif,
        Err(exif::Error::PartialResult(partial)) => partial.into_inner().0,
        Err(_) => return None,
    };
    [exif::Tag::DateTimeOriginal, exif::Tag::DateTime]
        .iter()
        .find_map(|tag| {
            let field = exif.get_field(*tag, exif::In::PRIMARY)?;
            match &field.value {
                exif::Value::Ascii(v) => v.first().and_then(|s| parse_exif_time(s)),
                _ => None,
            }
        })
}

/// "2026:03:14 10:22:01" as wall-clock seconds since 1970.
fn parse_exif_time(bytes: &[u8]) -> Option<i64> {
    let s = std::str::from_utf8(bytes)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    chrono::NaiveDateTime::parse_from_str(s, "%Y:%m:%d %H:%M:%S")
        .ok()
        .map(|t| t.and_utc().timestamp())
}

fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let hidden = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'));
        if hidden {
            continue;
        }
        if path.is_dir() {
            collect_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The deepest folder holding all of `dirs`.
fn common_folder(dirs: &[PathBuf]) -> Option<PathBuf> {
    let mut common = dirs.first()?.clone();
    for d in &dirs[1..] {
        while !d.starts_with(&common) {
            if !common.pop() {
                return None;
            }
        }
    }
    Some(common)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("graft-import-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    #[test]
    fn lists_folders_and_files() {
        let dir = temp_dir("list");
        let card = dir.join("DCIM").join("100RICOH");
        for f in ["a.jpg", "b.JPEG", "notes.txt", "raw/c.dng", ".hidden/e.jpg"] {
            touch(&card.join(f), b"x");
        }
        let loose = dir.join("DCIM").join("loose.tif");
        touch(&loose, b"x");

        let listed = list(std::slice::from_ref(&card));
        assert_eq!(listed.files.len(), 3);
        assert_eq!(listed.other, 1);
        assert_eq!(listed.from, card);
        assert!(listed.files.iter().all(|(_, root)| *root == card));

        let both = list(&[card.clone(), loose.clone()]);
        assert_eq!(both.files.len(), 4);
        assert_eq!(both.from, dir.join("DCIM"), "their common folder");
        assert_eq!(both.files[3], (loose, dir.join("DCIM")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_when_a_jpeg_was_taken() {
        let photos = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../reference/photos");
        let Some(jpeg) = std::fs::read_dir(&photos).ok().and_then(|d| {
            d.flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        }) else {
            eprintln!("skipping: no reference photos");
            return;
        };
        // Whatever it says, the file's time is the fallback: either way a sane year.
        let (size, taken) = file_facts(&jpeg);
        assert!(size > 0);
        let year = crate::catalog::year_of(taken);
        assert!((1990..=2100).contains(&year), "{year}");
        assert_eq!(
            parse_exif_time(b"2026:03:14 10:22:01\0"),
            Some(1_773_483_721)
        );
        assert_eq!(parse_exif_time(b"    :  :     :  :  "), None);
    }

    #[test]
    fn copies_by_year_and_folder_once() {
        let dir = temp_dir("copy");
        let card = dir.join("100RICOH");
        touch(&card.join("a.jpg"), b"aaaa");
        touch(&card.join("sub/b.jpg"), b"bb");
        let mut found = examine(&list(std::slice::from_ref(&card)));
        for f in &mut found {
            f.taken = 1_773_482_400; // 2026
        }
        assert_eq!(main_year(&found), Some(2026));
        let dest = dir.join("Graft");
        let mut steps = Vec::new();
        let (copies, failed) = copy_into(&found, &dest, |d, n| steps.push((d, n)));
        assert!(failed.is_empty());
        assert_eq!(steps, [(1, 2), (2, 2)]);
        let root = dest.join("2026").join("100RICOH");
        assert_eq!(copies[0].path, root.join("a.jpg"));
        assert_eq!(copies[1].path, root.join("sub").join("b.jpg"));
        assert!(copies.iter().all(|c| c.root == root));
        assert_eq!(std::fs::read(&copies[0].path).unwrap(), b"aaaa");
        assert!(card.join("a.jpg").exists(), "the original stays");

        // Again: nothing copied twice. A different file of the same name gets its own.
        let (again, _) = copy_into(&found, &dest, |_, _| {});
        assert_eq!(again[0].path, copies[0].path);
        touch(&card.join("a.jpg"), b"different");
        let changed = examine(&list(std::slice::from_ref(&card)));
        let changed = Found {
            taken: 1_773_482_400,
            ..changed[0].clone()
        };
        let (third, _) = copy_into(&[changed], &dest, |_, _| {});
        assert_eq!(third[0].path, root.join("a-2.jpg"));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
