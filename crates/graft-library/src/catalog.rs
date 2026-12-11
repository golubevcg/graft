//! The catalog: the photos Graft knows about, the folders they were added from, the groups the
//! user sorted them into, and each photo's rating, flag and whether it has been edited.
//!
//! Stored in SQLite (`catalog.sqlite` in Graft's app-data folder). Photos are referenced where
//! they are: the catalog stores paths, and never moves, renames or writes a photo. The whole
//! catalog is also kept in memory (thousands of rows), so reading it is instant; every change
//! is written through to the database straight away.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use rusqlite::{Connection, params};

use crate::import::Found;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PhotoId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FolderId(pub u64);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GroupId(pub u64);

/// A photo's flag: picked (a keeper), rejected (shown faded), or neither.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Flag {
    #[default]
    None,
    Picked,
    Rejected,
}

impl Flag {
    fn to_db(self) -> i64 {
        match self {
            Flag::None => 0,
            Flag::Picked => 1,
            Flag::Rejected => -1,
        }
    }

    fn from_db(v: i64) -> Self {
        match v {
            1 => Flag::Picked,
            -1 => Flag::Rejected,
            _ => Flag::None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Photo {
    pub id: PhotoId,
    pub path: PathBuf,
    /// The folder it was added from (a folder the catalog references).
    pub folder: Option<FolderId>,
    /// When it was added (Unix seconds), and in which import.
    pub added: i64,
    pub batch: i64,
    /// When it was taken: the camera's clock (EXIF), else the file's time, as wall-clock
    /// seconds since 1970 (no time zone: the year and day are read straight off it).
    pub taken: i64,
    /// The file's size in bytes when it was added (with the name and `taken`, how a copy of
    /// a photo already in the catalog is recognised).
    pub size: u64,
    /// 0 (none) to 5 stars.
    pub rating: u8,
    pub flag: Flag,
    /// It has a `.graft` edit file.
    pub edited: bool,
    /// The preset it starts from when opened without an edit (`None`: the app's default).
    pub preset: Option<String>,
}

impl Photo {
    /// File name without the extension, e.g. "R0000462".
    pub fn name(&self) -> String {
        self.path
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// File name with the extension, e.g. "R0000462.DNG".
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// The year it was taken.
    pub fn year(&self) -> i32 {
        year_of(self.taken)
    }
}

/// A folder photos were added from. Its photos are the ones added from it (and its
/// subfolders), not everything in it.
#[derive(Clone, Debug, PartialEq)]
pub struct Folder {
    pub id: FolderId,
    pub path: PathBuf,
    pub name: String,
}

/// A group: photos the user collected, from any folders. A photo can be in several.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: GroupId,
    pub name: String,
    /// In the order they were added.
    pub photos: Vec<PhotoId>,
}

/// What the strip and the drawer's grid show.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Source {
    Folder(FolderId),
    Group(GroupId),
    /// RECENT: the photos imported today, or (none today) the last import.
    Recent,
}

/// The drawer's filter and sort, applied to the strip too.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct View {
    /// Only photos with at least this many stars (0: any).
    pub min_rating: u8,
    pub picked: bool,
    pub edited: bool,
    /// Part of the file name (any case).
    pub search: String,
    pub sort: Sort,
}

impl View {
    /// Whether anything is filtered out.
    pub fn filters(&self) -> bool {
        self.min_rating > 0 || self.picked || self.edited || !self.search.trim().is_empty()
    }

    pub fn shows(&self, p: &Photo) -> bool {
        if p.rating < self.min_rating {
            return false;
        }
        if self.picked && p.flag != Flag::Picked {
            return false;
        }
        if self.edited && !p.edited {
            return false;
        }
        let search = self.search.trim();
        search.is_empty()
            || p.file_name()
                .to_lowercase()
                .contains(&search.to_lowercase())
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sort {
    /// When taken, oldest first (then by name).
    #[default]
    Date,
    Name,
    /// Most stars first (then by date).
    Rating,
}

impl Sort {
    pub const ALL: [Sort; 3] = [Sort::Date, Sort::Name, Sort::Rating];

    pub fn label(self) -> &'static str {
        match self {
            Sort::Date => "Date",
            Sort::Name => "Name",
            Sort::Rating => "Rating",
        }
    }
}

/// What was taken out of the catalog, or out of a group, as it was: [`Catalog::restore`] puts
/// it back (undo).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Removed {
    /// The photos taken out of the catalog (none when they only left a group).
    photos: Vec<Photo>,
    /// Where each was in a group it left: the group, its place in the group's order, the photo.
    places: Vec<(GroupId, usize, PhotoId)>,
}

impl Removed {
    /// How many photos it took out (of the catalog, or of the group).
    pub fn len(&self) -> usize {
        if self.photos.is_empty() {
            self.places.len()
        } else {
            self.photos.len()
        }
    }

    pub fn is_empty(&self) -> bool {
        self.photos.is_empty() && self.places.is_empty()
    }

    /// A photo it took out of the catalog, as it was.
    pub fn photo(&self, id: PhotoId) -> Option<&Photo> {
        self.photos.iter().find(|p| p.id == id)
    }
}

/// What [`Catalog::import`] did.
#[derive(Debug, Default, PartialEq)]
pub struct Imported {
    /// The photos added, in order.
    pub photos: Vec<PhotoId>,
    /// Photos left out because the catalog already has them (the same file, or a copy of it).
    pub skipped: usize,
    /// Folders the catalog references now that it didn't.
    pub folders: Vec<FolderId>,
}

#[derive(Debug)]
pub enum CatalogError {
    Sql(rusqlite::Error),
    /// Made by a newer build of Graft.
    Format(i64),
}

impl std::fmt::Display for CatalogError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CatalogError::Sql(e) => write!(f, "cannot read the catalog: {e}"),
            CatalogError::Format(v) => write!(f, "catalog format {v} is newer than this build"),
        }
    }
}

impl std::error::Error for CatalogError {}

impl From<rusqlite::Error> for CatalogError {
    fn from(e: rusqlite::Error) -> Self {
        CatalogError::Sql(e)
    }
}

/// The catalog's schema version (`PRAGMA user_version`).
const FORMAT: i64 = 1;

const SCHEMA: &str = "
CREATE TABLE folders (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    key TEXT NOT NULL UNIQUE,
    name TEXT NOT NULL
);
CREATE TABLE photos (
    id INTEGER PRIMARY KEY,
    path TEXT NOT NULL,
    key TEXT NOT NULL UNIQUE,
    folder INTEGER REFERENCES folders(id) ON DELETE SET NULL,
    added INTEGER NOT NULL,
    batch INTEGER NOT NULL DEFAULT 0,
    taken INTEGER NOT NULL,
    size INTEGER NOT NULL DEFAULT 0,
    rating INTEGER NOT NULL DEFAULT 0,
    flag INTEGER NOT NULL DEFAULT 0,
    edited INTEGER NOT NULL DEFAULT 0,
    preset TEXT
);
CREATE TABLE groups (
    id INTEGER PRIMARY KEY,
    name TEXT NOT NULL,
    position INTEGER NOT NULL
);
CREATE TABLE group_photos (
    grp INTEGER NOT NULL REFERENCES groups(id) ON DELETE CASCADE,
    photo INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (grp, photo)
);
CREATE TABLE settings (
    key TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
";

pub struct Catalog {
    db: Connection,
    photos: Vec<Photo>,
    index: HashMap<PhotoId, usize>,
    folders: Vec<Folder>,
    groups: Vec<Group>,
    settings: HashMap<String, String>,
}

impl std::fmt::Debug for Catalog {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Catalog")
            .field("photos", &self.photos.len())
            .field("folders", &self.folders.len())
            .field("groups", &self.groups.len())
            .finish()
    }
}

impl Catalog {
    /// A catalog that is never saved (benchmarks, tests, `--ephemeral`).
    pub fn in_memory() -> Self {
        let db = Connection::open_in_memory().expect("an in-memory database");
        Self::from_connection(db).expect("a fresh in-memory catalog")
    }

    /// Opens the catalog at `file`, or makes it.
    pub fn open(file: &Path) -> Result<Self, CatalogError> {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        Self::from_connection(Connection::open(file)?)
    }

    /// Opens `catalog.sqlite` in `dir`. The first time, the photos and groups of the library
    /// Graft kept before (`library.json`, left as it is) are brought in.
    pub fn open_in(dir: &Path) -> Result<Self, CatalogError> {
        let file = dir.join("catalog.sqlite");
        let fresh = !file.exists();
        let mut catalog = Self::open(&file)?;
        let old = dir.join("library.json");
        if fresh && old.exists() {
            match std::fs::read_to_string(&old) {
                Ok(json) => {
                    if let Err(e) = catalog.bring_in_library(&json) {
                        eprintln!("[graft] cannot bring in {}: {e}", old.display());
                    }
                }
                Err(e) => eprintln!("[graft] cannot read {}: {e}", old.display()),
            }
        }
        Ok(catalog)
    }

    fn from_connection(db: Connection) -> Result<Self, CatalogError> {
        db.pragma_update(None, "foreign_keys", true)?;
        // Every change is one small transaction; WAL makes them cheap.
        let _ = db.pragma_update(None, "journal_mode", "WAL");
        let version: i64 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        if version > FORMAT {
            return Err(CatalogError::Format(version));
        }
        if version == 0 {
            db.execute_batch(SCHEMA)?;
            db.pragma_update(None, "user_version", FORMAT)?;
        }
        let mut catalog = Catalog {
            db,
            photos: Vec::new(),
            index: HashMap::new(),
            folders: Vec::new(),
            groups: Vec::new(),
            settings: HashMap::new(),
        };
        catalog.load()?;
        Ok(catalog)
    }

    fn load(&mut self) -> rusqlite::Result<()> {
        self.folders = self
            .db
            .prepare("SELECT id, path, name FROM folders ORDER BY id")?
            .query_map([], |r| {
                Ok(Folder {
                    id: FolderId(r.get::<_, i64>(0)? as u64),
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    name: r.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        self.photos = self
            .db
            .prepare(
                "SELECT id, path, folder, added, batch, taken, size, rating, flag, edited, preset
                 FROM photos ORDER BY id",
            )?
            .query_map([], |r| {
                Ok(Photo {
                    id: PhotoId(r.get::<_, i64>(0)? as u64),
                    path: PathBuf::from(r.get::<_, String>(1)?),
                    folder: r.get::<_, Option<i64>>(2)?.map(|f| FolderId(f as u64)),
                    added: r.get(3)?,
                    batch: r.get(4)?,
                    taken: r.get(5)?,
                    size: r.get::<_, i64>(6)? as u64,
                    rating: r.get::<_, i64>(7)?.clamp(0, 5) as u8,
                    flag: Flag::from_db(r.get(8)?),
                    edited: r.get(9)?,
                    preset: r.get(10)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        self.reindex();
        let mut groups: Vec<Group> = self
            .db
            .prepare("SELECT id, name FROM groups ORDER BY position, id")?
            .query_map([], |r| {
                Ok(Group {
                    id: GroupId(r.get::<_, i64>(0)? as u64),
                    name: r.get(1)?,
                    photos: Vec::new(),
                })
            })?
            .collect::<Result<_, _>>()?;
        {
            let mut stmt = self
                .db
                .prepare("SELECT photo FROM group_photos WHERE grp = ?1 ORDER BY position")?;
            for g in &mut groups {
                g.photos = stmt
                    .query_map([g.id.0 as i64], |r| Ok(PhotoId(r.get::<_, i64>(0)? as u64)))?
                    .collect::<Result<_, _>>()?;
            }
        }
        self.groups = groups;
        self.settings = self
            .db
            .prepare("SELECT key, value FROM settings")?
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(())
    }

    fn reindex(&mut self) {
        self.index = self
            .photos
            .iter()
            .enumerate()
            .map(|(i, p)| (p.id, i))
            .collect();
    }

    // ── Reading ────────────────────────────────────────────────────────────────────────

    pub fn photos(&self) -> &[Photo] {
        &self.photos
    }

    pub fn photo(&self, id: PhotoId) -> Option<&Photo> {
        self.index.get(&id).map(|i| &self.photos[*i])
    }

    pub fn folders(&self) -> &[Folder] {
        &self.folders
    }

    pub fn folder(&self, id: FolderId) -> Option<&Folder> {
        self.folders.iter().find(|f| f.id == id)
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn group(&self, id: GroupId) -> Option<&Group> {
        self.groups.iter().find(|g| g.id == id)
    }

    /// Whether the source still exists (a folder or group may have been removed).
    pub fn has(&self, source: Source) -> bool {
        match source {
            Source::Folder(f) => self.folder(f).is_some(),
            Source::Group(g) => self.group(g).is_some(),
            Source::Recent => true,
        }
    }

    /// The folders by the year most of their photos were taken in: newest year first, the
    /// folders in each by name.
    pub fn folders_by_year(&self) -> Vec<(i32, Vec<FolderId>)> {
        let mut years: HashMap<FolderId, HashMap<i32, usize>> = HashMap::new();
        for p in &self.photos {
            if let Some(f) = p.folder {
                *years.entry(f).or_default().entry(p.year()).or_default() += 1;
            }
        }
        let mut by_year: Vec<(i32, Vec<FolderId>)> = Vec::new();
        let mut folders: Vec<&Folder> = self.folders.iter().collect();
        folders.sort_by_key(|f| f.name.to_lowercase());
        for f in folders {
            // The most common year; ties go to the later one. An empty folder: this year.
            let year = years
                .get(&f.id)
                .and_then(|y| y.iter().max_by_key(|(year, n)| (**n, **year)))
                .map_or_else(this_year, |(year, _)| *year);
            match by_year.iter_mut().find(|(y, _)| *y == year) {
                Some((_, list)) => list.push(f.id),
                None => by_year.push((year, vec![f.id])),
            }
        }
        by_year.sort_by_key(|(y, _)| std::cmp::Reverse(*y));
        by_year
    }

    /// RECENT's name and photos: those added today (local time), else the last import; or
    /// nothing, before any import.
    pub fn recent(&self) -> Option<(&'static str, Vec<PhotoId>)> {
        let today = today_start();
        let photos: Vec<PhotoId> = self
            .photos
            .iter()
            .filter(|p| p.added >= today)
            .map(|p| p.id)
            .collect();
        if !photos.is_empty() {
            return Some(("Imported today", photos));
        }
        let last = self.photos.iter().map(|p| p.batch).max()?;
        let photos = self
            .photos
            .iter()
            .filter(|p| p.batch == last)
            .map(|p| p.id)
            .collect();
        Some(("Last import", photos))
    }

    /// The photos in a source, unfiltered (a group in its order; otherwise as added).
    pub fn photos_in(&self, source: Source) -> Vec<PhotoId> {
        match source {
            Source::Folder(f) => self
                .photos
                .iter()
                .filter(|p| p.folder == Some(f))
                .map(|p| p.id)
                .collect(),
            Source::Group(g) => self.group(g).map_or_else(Vec::new, |g| {
                g.photos
                    .iter()
                    .copied()
                    .filter(|p| self.index.contains_key(p))
                    .collect()
            }),
            Source::Recent => self.recent().map_or_else(Vec::new, |(_, p)| p),
        }
    }

    /// The source's name: the folder's, the group's, or RECENT's.
    pub fn source_name(&self, source: Source) -> String {
        match source {
            Source::Folder(f) => self.folder(f).map_or_else(String::new, |f| f.name.clone()),
            Source::Group(g) => self.group(g).map_or_else(String::new, |g| g.name.clone()),
            Source::Recent => self
                .recent()
                .map_or("Imported today", |(name, _)| name)
                .to_string(),
        }
    }

    /// What the strip and the grid show: the source's photos through the view's filter, in
    /// its order.
    pub fn query(&self, source: Source, view: &View) -> Vec<PhotoId> {
        let mut photos: Vec<&Photo> = self
            .photos_in(source)
            .into_iter()
            .filter_map(|id| self.photo(id))
            .filter(|p| view.shows(p))
            .collect();
        sort(&mut photos, view.sort);
        photos.into_iter().map(|p| p.id).collect()
    }

    /// A setting the app keeps here (the drawer's source, filter, sort…).
    pub fn setting(&self, key: &str) -> Option<&str> {
        self.settings.get(key).map(String::as_str)
    }

    // ── Changing ───────────────────────────────────────────────────────────────────────

    pub fn set_setting(&mut self, key: &str, value: &str) {
        if self.settings.get(key).map(String::as_str) == Some(value) {
            return;
        }
        self.settings.insert(key.to_string(), value.to_string());
        self.write(|db| {
            db.execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                params![key, value],
            )
            .map(|_| ())
        });
    }

    /// Whether a photo found by an import is already in the catalog: the same file, or a copy
    /// of one (the same name, size and time taken).
    pub fn has_photo(&self, found: &Found) -> bool {
        self.known()
            .contains(&Known::of(&found.path, found.size, found.taken))
            || self.by_key(&found.path).is_some()
    }

    fn known(&self) -> HashSet<Known> {
        self.photos
            .iter()
            .map(|p| Known::of(&p.path, p.size, p.taken))
            .collect()
    }

    fn by_key(&self, path: &Path) -> Option<PhotoId> {
        let key = path_key(path);
        self.photos
            .iter()
            .find(|p| path_key(&p.path) == key)
            .map(|p| p.id)
    }

    /// Adds what an import found (one batch): photos already in the catalog are skipped. Each
    /// photo is filed under its folder (made if new; a folder inside one the catalog already
    /// has goes into that one), and into `group` if given. `preset`: what they start from.
    pub fn import(
        &mut self,
        found: &[Found],
        group: Option<GroupId>,
        preset: Option<&str>,
    ) -> Imported {
        let mut imported = Imported::default();
        let now = now();
        let batch = self.photos.iter().map(|p| p.batch).max().unwrap_or(0) + 1;
        let mut known = self.known();
        let mut keys: HashSet<String> = self.photos.iter().map(|p| path_key(&p.path)).collect();
        let tx = self.db.transaction().expect("a transaction");
        let mut new_photos = Vec::new();
        let mut new_folders: Vec<Folder> = Vec::new();
        for f in found {
            let key = path_key(&f.path);
            let k = Known::of(&f.path, f.size, f.taken);
            if keys.contains(&key) || known.contains(&k) {
                imported.skipped += 1;
                continue;
            }
            // Its folder: one the catalog has that holds it, else its root (made now).
            let folder = self
                .folders
                .iter()
                .chain(new_folders.iter())
                .filter(|d| is_within(&f.root, &d.path))
                .max_by_key(|d| d.path.as_os_str().len())
                .map(|d| d.id);
            let folder = match folder {
                Some(id) => id,
                None => {
                    let name = f
                        .root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| f.root.display().to_string());
                    let path = f.root.to_string_lossy().into_owned();
                    if tx
                        .execute(
                            "INSERT INTO folders (path, key, name) VALUES (?1, ?2, ?3)",
                            params![path, path_key(&f.root), name],
                        )
                        .is_err()
                    {
                        continue;
                    }
                    let id = FolderId(tx.last_insert_rowid() as u64);
                    new_folders.push(Folder {
                        id,
                        path: f.root.clone(),
                        name,
                    });
                    imported.folders.push(id);
                    id
                }
            };
            let path = f.path.to_string_lossy().into_owned();
            let ok = tx.execute(
                "INSERT INTO photos (path, key, folder, added, batch, taken, size, edited, preset)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                params![
                    path,
                    key,
                    folder.0 as i64,
                    now,
                    batch,
                    f.taken,
                    f.size as i64,
                    f.edited,
                    preset
                ],
            );
            if let Err(e) = ok {
                eprintln!("[graft] cannot add {}: {e}", f.path.display());
                continue;
            }
            let id = PhotoId(tx.last_insert_rowid() as u64);
            keys.insert(key);
            known.insert(k);
            new_photos.push(Photo {
                id,
                path: f.path.clone(),
                folder: Some(folder),
                added: now,
                batch,
                taken: f.taken,
                size: f.size,
                rating: 0,
                flag: Flag::None,
                edited: f.edited,
                preset: preset.map(str::to_string),
            });
            imported.photos.push(id);
        }
        if let Err(e) = tx.commit() {
            eprintln!("[graft] cannot save the import: {e}");
            return Imported {
                skipped: imported.skipped,
                ..Default::default()
            };
        }
        self.folders.extend(new_folders);
        self.photos.extend(new_photos);
        self.reindex();
        if let Some(g) = group {
            self.add_to_group(&imported.photos, g);
        }
        imported
    }

    pub fn create_group(&mut self, name: impl Into<String>) -> GroupId {
        let name = name.into();
        let position = self.groups.len() as i64;
        let id = self
            .write(|db| {
                db.execute(
                    "INSERT INTO groups (name, position) VALUES (?1, ?2)",
                    params![name, position],
                )?;
                Ok(db.last_insert_rowid())
            })
            .unwrap_or_else(|| self.groups.iter().map(|g| g.id.0 as i64).max().unwrap_or(0) + 1);
        let id = GroupId(id as u64);
        self.groups.push(Group {
            id,
            name,
            photos: Vec::new(),
        });
        id
    }

    /// A free default name: "Group 1", "Group 2", …
    pub fn next_group_name(&self) -> String {
        (1..)
            .map(|i| format!("Group {i}"))
            .find(|n| !self.groups.iter().any(|g| &g.name == n))
            .expect("unbounded")
    }

    pub fn rename_group(&mut self, id: GroupId, name: &str) -> bool {
        let name = name.trim();
        let Some(g) = self.groups.iter_mut().find(|g| g.id == id) else {
            return false;
        };
        if name.is_empty() || g.name == name {
            return false;
        }
        g.name = name.to_string();
        self.write(|db| {
            db.execute(
                "UPDATE groups SET name = ?1 WHERE id = ?2",
                params![name, id.0 as i64],
            )
            .map(|_| ())
        });
        true
    }

    /// Deletes the group; its photos stay in the catalog.
    pub fn delete_group(&mut self, id: GroupId) -> bool {
        let before = self.groups.len();
        self.groups.retain(|g| g.id != id);
        if self.groups.len() == before {
            return false;
        }
        self.write(|db| {
            db.execute("DELETE FROM groups WHERE id = ?1", [id.0 as i64])
                .map(|_| ())
        });
        true
    }

    /// Adds photos to a group (those not in it yet, at its end). Returns how many.
    pub fn add_to_group(&mut self, photos: &[PhotoId], group: GroupId) -> usize {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return 0;
        };
        let mut new = Vec::new();
        for p in photos {
            if self.index.contains_key(p) && !g.photos.contains(p) && !new.contains(p) {
                new.push(*p);
            }
        }
        let start = g.photos.len();
        g.photos.extend(&new);
        self.write(|db| {
            let tx = db.unchecked_transaction()?;
            for (i, p) in new.iter().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO group_photos (grp, photo, position) VALUES (?1, ?2, ?3)",
                    params![group.0 as i64, p.0 as i64, (start + i) as i64],
                )?;
            }
            tx.commit()
        });
        new.len()
    }

    /// Takes photos out of a group (they stay in the catalog). Returns where they were.
    pub fn remove_from_group(&mut self, photos: &[PhotoId], group: GroupId) -> Removed {
        let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
            return Removed::default();
        };
        let places = g
            .photos
            .iter()
            .enumerate()
            .filter(|(_, p)| photos.contains(p))
            .map(|(i, p)| (group, i, *p))
            .collect();
        g.photos.retain(|p| !photos.contains(p));
        let removed = Removed {
            photos: Vec::new(),
            places,
        };
        self.write(|db| {
            let tx = db.unchecked_transaction()?;
            for p in photos {
                tx.execute(
                    "DELETE FROM group_photos WHERE grp = ?1 AND photo = ?2",
                    params![group.0 as i64, p.0 as i64],
                )?;
            }
            tx.commit()
        });
        removed
    }

    pub fn set_rating(&mut self, photos: &[PhotoId], rating: u8) {
        let rating = rating.min(5);
        self.update(
            photos,
            |p| p.rating = rating,
            |db, id| {
                db.execute(
                    "UPDATE photos SET rating = ?1 WHERE id = ?2",
                    params![rating as i64, id],
                )
            },
        );
    }

    pub fn set_flag(&mut self, photos: &[PhotoId], flag: Flag) {
        self.update(
            photos,
            |p| p.flag = flag,
            |db, id| {
                db.execute(
                    "UPDATE photos SET flag = ?1 WHERE id = ?2",
                    params![flag.to_db(), id],
                )
            },
        );
    }

    /// Notes whether the photo has an edit file. Returns whether that changed.
    pub fn set_edited(&mut self, photo: PhotoId, edited: bool) -> bool {
        if self.photo(photo).is_none_or(|p| p.edited == edited) {
            return false;
        }
        self.update(
            &[photo],
            |p| p.edited = edited,
            |db, id| {
                db.execute(
                    "UPDATE photos SET edited = ?1 WHERE id = ?2",
                    params![edited, id],
                )
            },
        );
        true
    }

    /// Takes photos out of the catalog (and every group). Their files are not touched. Returns
    /// them as they were, with their places in groups.
    pub fn remove_photos(&mut self, photos: &[PhotoId]) -> Removed {
        let mut removed = Removed::default();
        let (gone, kept) = std::mem::take(&mut self.photos)
            .into_iter()
            .partition(|p| photos.contains(&p.id));
        removed.photos = gone;
        self.photos = kept;
        for g in &mut self.groups {
            for (i, p) in g.photos.iter().enumerate() {
                if photos.contains(p) {
                    removed.places.push((g.id, i, *p));
                }
            }
            g.photos.retain(|p| !photos.contains(p));
        }
        self.reindex();
        self.write(|db| {
            let tx = db.unchecked_transaction()?;
            for p in photos {
                tx.execute("DELETE FROM photos WHERE id = ?1", [p.0 as i64])?;
            }
            tx.commit()
        });
        removed
    }

    /// Puts back what [`Catalog::remove_photos`] or [`Catalog::remove_from_group`] took out:
    /// each photo as it was (its rating, flag and folder, if that is still here; its id, unless
    /// that has been given to another photo since), at its place in each group it was in (if
    /// the group is still here). A photo the catalog has again (added anew since) stays as it
    /// is. Returns the photos back, by the ids they have now.
    pub fn restore(&mut self, removed: &Removed) -> Vec<PhotoId> {
        let mut back = Vec::new();
        // The ids they have now (a photo given a new one: its places follow it).
        let mut ids: HashMap<PhotoId, PhotoId> = HashMap::new();
        let keys: HashSet<String> = self.photos.iter().map(|p| path_key(&p.path)).collect();
        let mut restored = Vec::new();
        if !removed.photos.is_empty() {
            let Ok(tx) = self.db.transaction() else {
                return back;
            };
            for p in &removed.photos {
                let key = path_key(&p.path);
                if keys.contains(&key) {
                    continue;
                }
                let folder = p.folder.filter(|f| self.folders.iter().any(|d| d.id == *f));
                let id = (!self.index.contains_key(&p.id)).then_some(p.id.0 as i64);
                let ok = tx.execute(
                    "INSERT INTO photos (id, path, key, folder, added, batch, taken, size, rating,
                     flag, edited, preset) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                    params![
                        id,
                        p.path.to_string_lossy(),
                        key,
                        folder.map(|f| f.0 as i64),
                        p.added,
                        p.batch,
                        p.taken,
                        p.size as i64,
                        p.rating as i64,
                        p.flag.to_db(),
                        p.edited,
                        p.preset
                    ],
                );
                if let Err(e) = ok {
                    eprintln!("[graft] cannot put back {}: {e}", p.path.display());
                    continue;
                }
                let now = PhotoId(tx.last_insert_rowid() as u64);
                ids.insert(p.id, now);
                restored.push(Photo {
                    id: now,
                    folder,
                    ..p.clone()
                });
            }
            if let Err(e) = tx.commit() {
                eprintln!("[graft] cannot put the photos back: {e}");
                return back;
            }
            back.extend(restored.iter().map(|p| p.id));
            self.photos.extend(restored);
            self.photos.sort_by_key(|p| p.id);
            self.reindex();
        }
        // Their places, first to last (so each goes where it was among the others).
        let mut places = removed.places.clone();
        places.sort_by_key(|(_, i, _)| *i);
        let mut touched: Vec<GroupId> = Vec::new();
        for (group, i, photo) in places {
            let photo = if removed.photos.is_empty() {
                photo
            } else {
                match ids.get(&photo) {
                    Some(p) => *p,
                    None => continue,
                }
            };
            let Some(g) = self.groups.iter_mut().find(|g| g.id == group) else {
                continue;
            };
            if !self.index.contains_key(&photo) || g.photos.contains(&photo) {
                continue;
            }
            g.photos.insert(i.min(g.photos.len()), photo);
            if removed.photos.is_empty() {
                back.push(photo);
            }
            if !touched.contains(&group) {
                touched.push(group);
            }
        }
        // The groups' order, written again whole.
        let orders: Vec<(GroupId, Vec<PhotoId>)> = touched
            .iter()
            .filter_map(|id| self.groups.iter().find(|g| g.id == *id))
            .map(|g| (g.id, g.photos.clone()))
            .collect();
        self.write(|db| {
            let tx = db.unchecked_transaction()?;
            for (group, photos) in &orders {
                for (i, p) in photos.iter().enumerate() {
                    tx.execute(
                        "INSERT INTO group_photos (grp, photo, position) VALUES (?1, ?2, ?3)
                         ON CONFLICT (grp, photo) DO UPDATE SET position = excluded.position",
                        params![group.0 as i64, p.0 as i64, i as i64],
                    )?;
                }
            }
            tx.commit()
        });
        back
    }

    /// Stops referencing a folder: it and its photos leave the catalog (the files stay).
    pub fn remove_folder(&mut self, folder: FolderId) -> bool {
        if self.folder(folder).is_none() {
            return false;
        }
        let photos = self.photos_in(Source::Folder(folder));
        self.remove_photos(&photos);
        self.folders.retain(|f| f.id != folder);
        self.write(|db| {
            db.execute("DELETE FROM folders WHERE id = ?1", [folder.0 as i64])
                .map(|_| ())
        });
        true
    }

    fn update(
        &mut self,
        photos: &[PhotoId],
        change: impl Fn(&mut Photo),
        sql: impl Fn(&Connection, i64) -> rusqlite::Result<usize>,
    ) {
        for id in photos {
            if let Some(i) = self.index.get(id) {
                change(&mut self.photos[*i]);
            }
        }
        self.write(|db| {
            let tx = db.unchecked_transaction()?;
            for id in photos {
                sql(&tx, id.0 as i64)?;
            }
            tx.commit()
        });
    }

    /// Runs a write; a failure is reported, not fatal (the catalog in memory has the change,
    /// and the next write tries again with its own).
    fn write<T>(&self, f: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Option<T> {
        match f(&self.db) {
            Ok(v) => Some(v),
            Err(e) => {
                eprintln!("[graft] cannot save the catalog: {e}");
                None
            }
        }
    }

    /// Brings in the library Graft kept before the catalog (`library.json`, format 1): a group
    /// made by dropping a folder becomes that folder; the user's own groups stay groups;
    /// photos keep their ids.
    fn bring_in_library(&mut self, json: &str) -> Result<(), Box<dyn std::error::Error>> {
        #[derive(serde::Deserialize)]
        struct OldPhoto {
            id: u64,
            path: PathBuf,
            #[serde(default)]
            added: i64,
        }
        #[derive(serde::Deserialize)]
        struct OldGroup {
            name: String,
            photos: Vec<u64>,
            #[serde(default)]
            folder: Option<PathBuf>,
        }
        #[derive(serde::Deserialize)]
        struct OldLibrary {
            photos: Vec<OldPhoto>,
            groups: Vec<OldGroup>,
        }
        let old: OldLibrary = serde_json::from_str(json)?;
        // Each photo's root: the dropped folder whose group holds it, else its own folder.
        let mut roots: HashMap<u64, PathBuf> = HashMap::new();
        for g in &old.groups {
            if let Some(folder) = &g.folder {
                for p in &g.photos {
                    roots.entry(*p).or_insert_with(|| folder.clone());
                }
            }
        }
        let tx = self.db.transaction()?;
        let mut folders: HashMap<String, i64> = HashMap::new();
        for p in &old.photos {
            let root = roots.get(&p.id).cloned().unwrap_or_else(|| {
                p.path
                    .parent()
                    .map_or_else(|| p.path.clone(), Path::to_path_buf)
            });
            let key = path_key(&root);
            let folder = match folders.get(&key) {
                Some(id) => *id,
                None => {
                    let name = root
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| root.display().to_string());
                    tx.execute(
                        "INSERT INTO folders (path, key, name) VALUES (?1, ?2, ?3)",
                        params![root.to_string_lossy(), key, name],
                    )?;
                    let id = tx.last_insert_rowid();
                    folders.insert(key, id);
                    id
                }
            };
            let (size, taken) = crate::import::file_facts(&p.path);
            tx.execute(
                "INSERT OR IGNORE INTO photos (id, path, key, folder, added, batch, taken, size, edited)
                 VALUES (?1, ?2, ?3, ?4, ?5, 0, ?6, ?7, ?8)",
                params![
                    p.id as i64,
                    p.path.to_string_lossy(),
                    path_key(&p.path),
                    folder,
                    p.added,
                    taken,
                    size as i64,
                    crate::sidecar_path(&p.path).exists()
                ],
            )?;
        }
        for (i, g) in old.groups.iter().filter(|g| g.folder.is_none()).enumerate() {
            tx.execute(
                "INSERT INTO groups (name, position) VALUES (?1, ?2)",
                params![g.name, i as i64],
            )?;
            let id = tx.last_insert_rowid();
            for (j, p) in g.photos.iter().enumerate() {
                tx.execute(
                    "INSERT OR IGNORE INTO group_photos (grp, photo, position)
                     SELECT ?1, id, ?3 FROM photos WHERE id = ?2",
                    params![id, *p as i64, j as i64],
                )?;
            }
        }
        tx.commit()?;
        self.load()?;
        Ok(())
    }
}

/// Recognises a copy of a photo: its file name (any case), size and time taken.
#[derive(PartialEq, Eq, Hash)]
struct Known(String, u64, i64);

impl Known {
    fn of(path: &Path, size: u64, taken: i64) -> Self {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        Known(name, size, taken)
    }
}

fn sort(photos: &mut [&Photo], sort: Sort) {
    let name = |p: &Photo| p.file_name().to_lowercase();
    match sort {
        Sort::Date => {
            photos.sort_by(|a, b| a.taken.cmp(&b.taken).then_with(|| name(a).cmp(&name(b))))
        }
        Sort::Name => photos.sort_by_key(|p| name(p)),
        Sort::Rating => photos.sort_by(|a, b| {
            b.rating
                .cmp(&a.rating)
                .then(a.taken.cmp(&b.taken))
                .then_with(|| name(a).cmp(&name(b)))
        }),
    }
}

/// The path as the catalog compares it: any case on Windows.
pub(crate) fn path_key(path: &Path) -> String {
    let s = path.to_string_lossy();
    if cfg!(windows) {
        s.replace('/', "\\").to_lowercase()
    } else {
        s.into_owned()
    }
}

/// Whether `path` is `dir` or inside it.
fn is_within(path: &Path, dir: &Path) -> bool {
    let (p, d) = (path_key(path), path_key(dir));
    let sep = if cfg!(windows) { '\\' } else { '/' };
    p == d || p.starts_with(&format!("{}{sep}", d.trim_end_matches(sep)))
}

pub(crate) fn now() -> i64 {
    chrono::Utc::now().timestamp()
}

/// The start of today, local time, in Unix seconds.
fn today_start() -> i64 {
    use chrono::{Local, TimeZone};
    let today = Local::now().date_naive();
    today
        .and_hms_opt(0, 0, 0)
        .and_then(|t| Local.from_local_datetime(&t).earliest())
        .map_or_else(now, |t| t.timestamp())
}

fn this_year() -> i32 {
    use chrono::Datelike;
    chrono::Local::now().year()
}

/// The year of a wall-clock time (seconds since 1970, no time zone).
pub fn year_of(taken: i64) -> i32 {
    use chrono::Datelike;
    chrono::DateTime::from_timestamp(taken, 0).map_or(1970, |t| t.year())
}

/// The day of a wall-clock time (seconds since 1970, no time zone), e.g. "2026-03-14".
pub fn day_of(taken: i64) -> String {
    chrono::DateTime::from_timestamp(taken, 0)
        .map_or_else(String::new, |t| t.format("%Y-%m-%d").to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn days_read_off_the_wall_clock() {
        assert_eq!(day_of(T2026), "2026-03-14");
        assert_eq!(day_of(T2025), "2025-07-01");
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("graft-cat-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn touch(path: &Path) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, path.to_string_lossy().as_bytes()).unwrap();
    }

    /// 2026-03-14 10:00 and 2025-07-01 12:00, wall clock.
    const T2026: i64 = 1_773_482_400;
    const T2025: i64 = 1_751_371_200;

    fn found(root: &Path, name: &str, taken: i64) -> Found {
        let path = root.join(name);
        touch(&path);
        Found {
            size: std::fs::metadata(&path).unwrap().len(),
            path,
            root: root.to_path_buf(),
            taken,
            edited: false,
            raw: false,
        }
    }

    #[test]
    fn imports_into_folders_and_skips_what_it_has() {
        let dir = temp_dir("import");
        let trip = dir.join("Trip");
        let mut cat = Catalog::in_memory();
        let a = found(&trip, "a.jpg", T2026);
        let b = found(&trip, "sub/b.jpg", T2026);
        let first = cat.import(&[a.clone(), b.clone()], None, None);
        assert_eq!(first.photos.len(), 2);
        assert_eq!(first.skipped, 0);
        assert_eq!(cat.folders().len(), 1);
        assert_eq!(cat.folders()[0].name, "Trip");

        // The same files again, a copy of one elsewhere, and a new one.
        let copy = Found {
            path: dir.join("Copied").join("A.JPG"),
            root: dir.join("Copied"),
            ..a.clone()
        };
        let c = found(&trip, "c.jpg", T2025);
        let second = cat.import(&[a, b, copy, c], None, Some("Bright"));
        assert_eq!(second.skipped, 3);
        assert_eq!(second.photos.len(), 1);
        assert_eq!(cat.folders().len(), 1, "c is filed under Trip");
        assert_eq!(
            cat.photo(second.photos[0]).unwrap().preset.as_deref(),
            Some("Bright")
        );
        assert_eq!(cat.photos_in(Source::Folder(cat.folders()[0].id)).len(), 3);

        // A folder inside one it has goes into that one.
        let inner = found(&trip.join("sub"), "d.jpg", T2026);
        cat.import(&[inner], None, None);
        assert_eq!(cat.folders().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folders_go_under_the_year_most_photos_were_taken() {
        let dir = temp_dir("years");
        let mut cat = Catalog::in_memory();
        let old = dir.join("Old");
        let new = dir.join("New");
        let alpha = dir.join("Alpha");
        cat.import(
            &[
                found(&old, "1.jpg", T2025),
                found(&old, "2.jpg", T2025),
                found(&old, "3.jpg", T2026),
                found(&new, "4.jpg", T2026),
                found(&alpha, "5.jpg", T2026),
            ],
            None,
            None,
        );
        let years = cat.folders_by_year();
        let names = |ids: &[FolderId]| -> Vec<String> {
            ids.iter()
                .map(|f| cat.folder(*f).unwrap().name.clone())
                .collect()
        };
        assert_eq!(years.len(), 2);
        assert_eq!(years[0].0, 2026);
        assert_eq!(names(&years[0].1), ["Alpha", "New"]);
        assert_eq!(years[1].0, 2025);
        assert_eq!(names(&years[1].1), ["Old"]);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn groups_ratings_flags_filter_and_sort() {
        let dir = temp_dir("view");
        let mut cat = Catalog::in_memory();
        let f = dir.join("F");
        let ids = cat
            .import(
                &[
                    found(&f, "b.jpg", T2026),
                    found(&f, "a.jpg", T2026 + 60),
                    found(&f, "c.jpg", T2025),
                ],
                None,
                None,
            )
            .photos;
        let (b, a, c) = (ids[0], ids[1], ids[2]);
        let folder = Source::Folder(cat.folders()[0].id);

        let all = View::default();
        assert_eq!(cat.query(folder, &all), [c, b, a], "by date");
        let by_name = View {
            sort: Sort::Name,
            ..View::default()
        };
        assert_eq!(cat.query(folder, &by_name), [a, b, c]);

        cat.set_rating(&[a, c], 4);
        cat.set_rating(&[b], 2);
        cat.set_flag(&[b], Flag::Picked);
        cat.set_flag(&[c], Flag::Rejected);
        let rated = View {
            min_rating: 3,
            ..View::default()
        };
        assert_eq!(cat.query(folder, &rated), [c, a]);
        let by_rating = View {
            sort: Sort::Rating,
            ..View::default()
        };
        assert_eq!(cat.query(folder, &by_rating), [c, a, b]);
        let picked = View {
            picked: true,
            ..View::default()
        };
        assert_eq!(cat.query(folder, &picked), [b]);
        let search = View {
            search: " A.J ".into(),
            ..View::default()
        };
        assert_eq!(cat.query(folder, &search), [a]);
        assert!(cat.set_edited(a, true));
        assert!(!cat.set_edited(a, true), "no change");
        let edited = View {
            edited: true,
            ..View::default()
        };
        assert_eq!(cat.query(folder, &edited), [a]);

        let g = cat.create_group(cat.next_group_name());
        assert_eq!(cat.group(g).unwrap().name, "Group 1");
        assert_eq!(cat.add_to_group(&[a, b, a], g), 2);
        assert_eq!(cat.add_to_group(&[a], g), 0, "no duplicates");
        assert_eq!(
            cat.photos_in(Source::Group(g)),
            [a, b],
            "in the order added"
        );
        assert_eq!(cat.remove_from_group(&[a], g).len(), 1);
        assert!(cat.rename_group(g, "  Zine "));
        assert_eq!(cat.source_name(Source::Group(g)), "Zine");
        assert_eq!(cat.remove_photos(&[b]).len(), 1);
        assert!(cat.group(g).unwrap().photos.is_empty());
        assert_eq!(cat.photos().len(), 2);
        assert!(cat.delete_group(g));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn removed_photos_come_back_as_they_were() {
        let dir = temp_dir("restore");
        let file = dir.join("catalog.sqlite");
        let mut cat = Catalog::open(&file).unwrap();
        let f = dir.join("F");
        let ids = cat
            .import(
                &[
                    found(&f, "a.jpg", T2026),
                    found(&f, "b.jpg", T2026 + 1),
                    found(&f, "c.jpg", T2026 + 2),
                ],
                None,
                None,
            )
            .photos;
        let (a, b, c) = (ids[0], ids[1], ids[2]);
        cat.set_rating(&[b], 4);
        cat.set_flag(&[b], Flag::Picked);
        let g = cat.create_group("Zine");
        cat.add_to_group(&[a, b, c], g);

        // Out of a group, and back in its place.
        let out = cat.remove_from_group(&[b], g);
        assert_eq!(out.len(), 1);
        assert_eq!(cat.photos_in(Source::Group(g)), [a, c]);
        assert_eq!(cat.restore(&out), [b]);
        assert_eq!(cat.photos_in(Source::Group(g)), [a, b, c]);

        // Out of the catalog, and back as they were, in their places.
        let was = cat.photo(b).unwrap().clone();
        let out = cat.remove_photos(&[b, c]);
        assert_eq!(out.len(), 2);
        assert!(cat.photo(b).is_none());
        assert_eq!(cat.photos_in(Source::Group(g)), [a]);
        assert_eq!(cat.restore(&out), [b, c]);
        assert_eq!(cat.photo(b), Some(&was));
        assert_eq!(cat.photos_in(Source::Group(g)), [a, b, c]);
        // Saved: so after opening it again.
        drop(cat);
        let mut cat = Catalog::open(&file).unwrap();
        assert_eq!(cat.photo(b), Some(&was));
        assert_eq!(cat.photos_in(Source::Group(g)), [a, b, c]);

        // Its id given to a photo added since: back under a new one.
        let out = cat.remove_photos(&[c]);
        let d = cat.import(&[found(&f, "d.jpg", T2025)], None, None).photos[0];
        let back = cat.restore(&out);
        assert_eq!(back.len(), 1);
        assert_ne!(back[0], d);
        assert_eq!(cat.photo(back[0]).unwrap().file_name(), "c.jpg");
        assert_eq!(cat.photo(d).unwrap().file_name(), "d.jpg");
        assert_eq!(cat.photos_in(Source::Group(g)), [a, b, back[0]]);

        // Added again meanwhile: left as it is.
        let out = cat.remove_photos(&[a]);
        cat.import(&[found(&f, "a.jpg", T2026)], None, None);
        assert!(cat.restore(&out).is_empty());
        assert_eq!(cat.photos().len(), 4);
        drop(cat);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn recent_is_today_or_the_last_import() {
        let dir = temp_dir("recent");
        let mut cat = Catalog::in_memory();
        assert!(cat.recent().is_none());
        let first = cat
            .import(&[found(&dir, "1.jpg", T2026)], None, None)
            .photos;
        let second = cat
            .import(&[found(&dir, "2.jpg", T2026)], None, None)
            .photos;
        let (name, photos) = cat.recent().unwrap();
        assert_eq!(name, "Imported today");
        assert_eq!(photos, [first[0], second[0]]);
        // Long ago: the last import alone.
        cat.db.execute("UPDATE photos SET added = 0", []).unwrap();
        cat.load().unwrap();
        let (name, photos) = cat.recent().unwrap();
        assert_eq!(name, "Last import");
        assert_eq!(photos, second);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn saves_and_reopens() {
        let dir = temp_dir("reopen");
        let file = dir.join("catalog.sqlite");
        let photos = dir.join("Photos");
        let (id, g) = {
            let mut cat = Catalog::open(&file).unwrap();
            let id = cat
                .import(&[found(&photos, "p.jpg", T2026)], None, None)
                .photos[0];
            let g = cat.create_group("Keep");
            cat.add_to_group(&[id], g);
            cat.set_rating(&[id], 5);
            cat.set_flag(&[id], Flag::Rejected);
            cat.set_setting("sort", "name");
            (id, g)
        };
        let cat = Catalog::open(&file).unwrap();
        let p = cat.photo(id).unwrap();
        assert_eq!((p.rating, p.flag, p.taken), (5, Flag::Rejected, T2026));
        assert_eq!(cat.photos_in(Source::Group(g)), [id]);
        assert_eq!(cat.setting("sort"), Some("name"));
        assert_eq!(cat.folders().len(), 1);
        drop(cat);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn brings_in_the_old_library() {
        let dir = temp_dir("bring-in");
        let trip = dir.join("Trip");
        let (a, b, loose) = (
            trip.join("a.jpg"),
            trip.join("b.jpg"),
            dir.join("loose.jpg"),
        );
        for p in [&a, &b, &loose] {
            touch(p);
        }
        let json = serde_json::json!({
            "format": 1,
            "photos": [
                {"id": 1, "path": a, "added": 5},
                {"id": 2, "path": b, "added": 5},
                {"id": 3, "path": loose, "added": 6},
            ],
            "groups": [
                {"id": 4, "name": "Trip", "photos": [1, 2], "folder": trip},
                {"id": 5, "name": "Best", "photos": [3, 1]},
            ],
        });
        std::fs::write(dir.join("library.json"), json.to_string()).unwrap();
        let cat = Catalog::open_in(&dir).unwrap();
        assert_eq!(cat.photos().len(), 3);
        assert_eq!(cat.photo(PhotoId(3)).unwrap().path, loose, "ids kept");
        let mut names: Vec<&str> = cat.folders().iter().map(|f| f.name.as_str()).collect();
        names.sort();
        assert_eq!(names.len(), 2, "{names:?}");
        assert!(names.contains(&"Trip"));
        assert_eq!(cat.groups().len(), 1);
        assert_eq!(cat.groups()[0].name, "Best");
        assert_eq!(cat.groups()[0].photos, [PhotoId(3), PhotoId(1)]);
        assert!(dir.join("library.json").exists(), "left as it was");
        drop(cat);
        // Opened again: nothing brought in twice.
        let cat = Catalog::open_in(&dir).unwrap();
        assert_eq!(cat.photos().len(), 3);
        drop(cat);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
