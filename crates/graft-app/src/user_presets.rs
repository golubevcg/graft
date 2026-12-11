//! The presets library (docs/PRODUCT.md, "Presets"): the built-in presets (read-only, shipped
//! inside the app) and the user's own, one file each in the app's `presets` folder (the
//! format of `graft_core::presets::Preset`), plus `state.json` there: the groups (their names
//! and order), which ones are folded, the built-ins the user starred, and the preset new photos
//! start from.

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use graft_core::presets::{self, MINE, Preset, Saved};
use serde_json::json;

/// A group of presets, as listed.
#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub id: String,
    pub name: String,
}

/// Every preset there is, and how they are grouped.
pub struct Library {
    /// `None`: nothing is written (`--ephemeral`).
    dir: Option<PathBuf>,
    /// The user's presets and their files.
    mine: Vec<(Preset, PathBuf)>,
    groups: Vec<Group>,
    collapsed: HashSet<String>,
    /// The built-ins the user starred (a user preset keeps its star in its file).
    favourites: HashSet<String>,
    /// What new photos start from, if not Develop.
    new_photos: Option<String>,
}

const STATE: &str = "state.json";

impl Library {
    /// The built-ins and the user's presets in `dir` (files that don't read are skipped).
    pub fn load(dir: Option<&Path>) -> Library {
        let mut lib = Library {
            dir: dir.map(Path::to_path_buf),
            mine: Vec::new(),
            groups: presets::GROUPS
                .iter()
                .map(|(id, name)| Group {
                    id: (*id).into(),
                    name: (*name).into(),
                })
                .collect(),
            collapsed: HashSet::new(),
            favourites: HashSet::new(),
            new_photos: None,
        };
        let Some(dir) = dir else { return lib };
        if let Some(state) = std::fs::read_to_string(dir.join(STATE))
            .ok()
            .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        {
            let strings = |key: &str| -> Vec<String> {
                state
                    .get(key)
                    .and_then(|v| v.as_array())
                    .map(|a| {
                        a.iter()
                            .filter_map(|s| s.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default()
            };
            if let Some(groups) = state.get("groups").and_then(|g| g.as_array()) {
                let saved: Vec<Group> = groups
                    .iter()
                    .filter_map(|g| {
                        Some(Group {
                            id: g.get("id")?.as_str()?.into(),
                            name: g.get("name")?.as_str()?.into(),
                        })
                    })
                    .collect();
                // The starting groups stay, in case the file lost one.
                let missing: Vec<Group> = lib
                    .groups
                    .iter()
                    .filter(|g| !saved.iter().any(|s| s.id == g.id))
                    .cloned()
                    .collect();
                lib.groups = saved;
                lib.groups.extend(missing);
            }
            lib.collapsed = strings("collapsed").into_iter().collect();
            lib.favourites = strings("favourites").into_iter().collect();
            lib.new_photos = state
                .get("new_photos")
                .and_then(|id| id.as_str())
                .map(str::to_string);
        }
        if let Ok(entries) = std::fs::read_dir(dir) {
            let mut files: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.extension().is_some_and(|x| x == "json"))
                .filter(|p| p.file_name().is_some_and(|n| n != STATE))
                .collect();
            files.sort();
            for path in files {
                let Some(mut preset) = std::fs::read_to_string(&path)
                    .ok()
                    .and_then(|t| Preset::from_json(&t, false).ok())
                else {
                    continue;
                };
                if preset.id.is_empty() {
                    let stem = path.file_stem().map(|s| s.to_string_lossy().to_string());
                    preset.id = format!("mine:{}", stem.unwrap_or_default());
                }
                if lib.preset(&preset.id).is_some() {
                    continue; // The same id twice: the first one wins.
                }
                lib.mine.push((preset, path));
            }
        }
        // A group a preset is in but the list lost: listed again (under its id).
        for (p, _) in &lib.mine {
            if !lib.groups.iter().any(|g| g.id == p.group) {
                lib.groups.push(Group {
                    id: p.group.clone(),
                    name: p.group.clone(),
                });
            }
        }
        lib.mine.sort_by_key(|(p, _)| p.name.to_lowercase());
        lib
    }

    /// Every preset: the built-ins, then the user's (by name).
    pub fn all(&self) -> impl Iterator<Item = &Preset> {
        presets::builtins()
            .iter()
            .chain(self.mine.iter().map(|(p, _)| p))
    }

    /// A preset by id, or by name (edits saved before ids name their preset).
    pub fn preset(&self, key: &str) -> Option<&Preset> {
        self.all()
            .find(|p| p.id == key)
            .or_else(|| self.all().find(|p| p.name == key))
    }

    /// The preset new photos start from: the user's choice (Develop if there is none, or it
    /// isn't there any more).
    pub fn for_new_photos(&self) -> &Preset {
        let chosen = self.new_photos.as_deref().and_then(|id| self.preset(id));
        chosen
            .or_else(|| self.preset(presets::DEFAULT))
            .expect("the default preset is built in")
    }

    /// New photos start from preset `id` from now on.
    pub fn use_for_new_photos(&mut self, id: &str) -> std::io::Result<()> {
        self.new_photos = (id != presets::DEFAULT).then(|| id.to_string());
        self.write_state()
    }

    pub fn groups(&self) -> &[Group] {
        &self.groups
    }

    pub fn group_name(&self, id: &str) -> String {
        self.groups
            .iter()
            .find(|g| g.id == id)
            .map_or_else(|| id.to_string(), |g| g.name.clone())
    }

    pub fn is_collapsed(&self, group: &str) -> bool {
        self.collapsed.contains(group)
    }

    pub fn is_favourite(&self, p: &Preset) -> bool {
        if p.builtin {
            self.favourites.contains(&p.id)
        } else {
            p.favourite
        }
    }

    /// The file of user preset `id`.
    pub fn file(&self, id: &str) -> Option<&Path> {
        self.mine
            .iter()
            .find(|(p, _)| p.id == id)
            .map(|(_, f)| f.as_path())
    }

    fn mine_mut(&mut self, id: &str) -> Option<&mut (Preset, PathBuf)> {
        self.mine.iter_mut().find(|(p, _)| p.id == id)
    }

    /// Writes user preset `id`'s file.
    fn write(&self, id: &str) -> std::io::Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        let Some((p, path)) = self.mine.iter().find(|(p, _)| p.id == id) else {
            return Ok(());
        };
        std::fs::create_dir_all(dir)?;
        std::fs::write(path, p.to_json())
    }

    /// Writes the groups, folds, starred built-ins and what new photos start from.
    fn write_state(&self) -> std::io::Result<()> {
        let Some(dir) = &self.dir else { return Ok(()) };
        std::fs::create_dir_all(dir)?;
        let mut collapsed: Vec<&String> = self.collapsed.iter().collect();
        collapsed.sort();
        let mut favourites: Vec<&String> = self.favourites.iter().collect();
        favourites.sort();
        let mut state = json!({
            "groups": self.groups.iter().map(|g| json!({"id": g.id, "name": g.name})).collect::<Vec<_>>(),
            "collapsed": collapsed,
            "favourites": favourites,
        });
        if let Some(id) = &self.new_photos {
            state["new_photos"] = id.as_str().into();
        }
        std::fs::write(dir.join(STATE), format!("{state:#}\n"))
    }

    /// A file stem for a new preset called `name`, not taken.
    fn fresh_stem(&self, name: &str) -> String {
        let base: String = name
            .chars()
            .map(|c| {
                if c.is_alphanumeric() {
                    c.to_ascii_lowercase()
                } else {
                    '-'
                }
            })
            .collect::<String>()
            .split('-')
            .filter(|s| !s.is_empty())
            .collect::<Vec<_>>()
            .join("-");
        let base = if base.is_empty() {
            "preset".into()
        } else {
            base
        };
        let taken = |stem: &str| {
            self.preset(&format!("mine:{stem}")).is_some()
                || self
                    .dir
                    .as_ref()
                    .is_some_and(|d| d.join(format!("{stem}.json")).exists())
        };
        let mut stem = base.clone();
        let mut n = 2;
        while taken(&stem) {
            stem = format!("{base}-{n}");
            n += 1;
        }
        stem
    }

    /// Saves an edit (`presets::from_edit`) as a new preset of the user's in `group`: its id.
    pub fn save_new(&mut self, name: &str, group: &str, edit: Saved) -> std::io::Result<String> {
        let stem = self.fresh_stem(name);
        let id = format!("mine:{stem}");
        let path = self.dir.as_ref().map_or_else(
            || PathBuf::from(format!("{stem}.json")),
            |d| d.join(format!("{stem}.json")),
        );
        let preset = Preset {
            id: id.clone(),
            name: name.to_string(),
            group: if self.groups.iter().any(|g| g.id == group) {
                group.to_string()
            } else {
                MINE.to_string()
            },
            version: 1,
            favourite: false,
            graph: edit.graph,
            view: edit.view,
            raw_only: edit.raw_only,
            camera: edit.camera,
            builtin: false,
        };
        self.mine.push((preset, path));
        self.mine.sort_by_key(|(p, _)| p.name.to_lowercase());
        self.write(&id)?;
        Ok(id)
    }

    /// Updates user preset `id` to an edit (`presets::from_edit`): its next version. Returns it.
    pub fn update(&mut self, id: &str, edit: Saved) -> std::io::Result<u32> {
        let Some((p, _)) = self.mine_mut(id) else {
            return Err(std::io::Error::other("a built-in preset can't change"));
        };
        p.graph = edit.graph;
        p.view = edit.view;
        p.camera = edit.camera;
        p.raw_only = edit.raw_only;
        p.version += 1;
        let version = p.version;
        self.write(id)?;
        Ok(version)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> std::io::Result<()> {
        let name = name.trim();
        let Some((p, _)) = self.mine_mut(id).filter(|_| !name.is_empty()) else {
            return Ok(());
        };
        p.name = name.to_string();
        self.mine.sort_by_key(|(p, _)| p.name.to_lowercase());
        self.write(id)
    }

    /// A copy of preset `id` (a built-in, or one of the user's) as a new one of the user's,
    /// "… copy", in the same group: its id.
    pub fn duplicate(&mut self, id: &str) -> std::io::Result<Option<String>> {
        let Some(p) = self.preset(id).cloned() else {
            return Ok(None);
        };
        let name = format!("{} copy", p.name);
        let copy = Saved {
            graph: p.graph,
            view: p.view,
            camera: p.camera,
            raw_only: p.raw_only,
        };
        self.save_new(&name, &p.group, copy).map(Some)
    }

    /// Deletes user preset `id` (its file too).
    pub fn delete(&mut self, id: &str) -> std::io::Result<()> {
        let Some(i) = self.mine.iter().position(|(p, _)| p.id == id) else {
            return Ok(());
        };
        let (_, path) = self.mine.remove(i);
        if self.dir.is_some() {
            std::fs::remove_file(path)?;
        }
        if self.new_photos.as_deref() == Some(id) {
            self.new_photos = None;
            return self.write_state();
        }
        Ok(())
    }

    pub fn set_favourite(&mut self, id: &str, on: bool) -> std::io::Result<()> {
        if let Some((p, _)) = self.mine_mut(id) {
            p.favourite = on;
            return self.write(id);
        }
        if on {
            self.favourites.insert(id.to_string());
        } else {
            self.favourites.remove(id);
        }
        self.write_state()
    }

    /// Moves user preset `id` to `group`.
    pub fn move_to_group(&mut self, id: &str, group: &str) -> std::io::Result<()> {
        if !self.groups.iter().any(|g| g.id == group) {
            return Ok(());
        }
        let Some((p, _)) = self.mine_mut(id) else {
            return Ok(());
        };
        p.group = group.to_string();
        self.write(id)
    }

    /// A new group called `name`, last but for Mine: its id.
    pub fn new_group(&mut self, name: &str) -> std::io::Result<String> {
        let name = name.trim();
        let name = if name.is_empty() { "New group" } else { name };
        let mut n = self.groups.len() + 1;
        let mut id = format!("group-{n}");
        while self.groups.iter().any(|g| g.id == id) {
            n += 1;
            id = format!("group-{n}");
        }
        let at = self
            .groups
            .iter()
            .position(|g| g.id == MINE)
            .unwrap_or(self.groups.len());
        self.groups.insert(
            at,
            Group {
                id: id.clone(),
                name: name.to_string(),
            },
        );
        self.write_state()?;
        Ok(id)
    }

    pub fn rename_group(&mut self, id: &str, name: &str) -> std::io::Result<()> {
        let name = name.trim();
        match self.groups.iter_mut().find(|g| g.id == id) {
            Some(g) if !name.is_empty() => g.name = name.to_string(),
            _ => return Ok(()),
        }
        self.write_state()
    }

    /// Moves group `id` one place up (`step` −1) or down (+1).
    pub fn move_group(&mut self, id: &str, step: i32) -> std::io::Result<()> {
        let Some(i) = self.groups.iter().position(|g| g.id == id) else {
            return Ok(());
        };
        let j = i as i64 + step as i64;
        if j < 0 || j >= self.groups.len() as i64 {
            return Ok(());
        }
        self.groups.swap(i, j as usize);
        self.write_state()
    }

    pub fn set_collapsed(&mut self, group: &str, collapsed: bool) -> std::io::Result<()> {
        if collapsed {
            self.collapsed.insert(group.to_string());
        } else {
            self.collapsed.remove(group);
        }
        self.write_state()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use graft_core::{Graph, NodeKind, Params};

    fn scratch(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("graft-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn edit() -> Saved {
        let graph = Graph::chain(&[
            (NodeKind::Exposure, Params::with(&[("ev", 0.4.into())])),
            (NodeKind::Grain, Params::with(&[("amount", 30.0.into())])),
        ])
        .unwrap();
        Saved {
            graph,
            view: None,
            camera: false,
            raw_only: Vec::new(),
        }
    }

    #[test]
    fn new_photos_start_from_the_chosen_preset() {
        let dir = scratch("new-photos");
        let mut lib = Library::load(Some(&dir));
        assert_eq!(lib.for_new_photos().id, "develop");
        let mine = lib.save_new("Mine", MINE, edit()).unwrap();
        for id in ["moody", &mine] {
            lib.use_for_new_photos(id).unwrap();
            assert_eq!(lib.for_new_photos().id, id);
            assert_eq!(Library::load(Some(&dir)).for_new_photos().id, id);
        }
        // Deleted: Develop again.
        lib.delete(&mine).unwrap();
        assert_eq!(lib.for_new_photos().id, "develop");
        assert_eq!(Library::load(Some(&dir)).new_photos, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_save_update_and_come_back() {
        let dir = scratch("presets");
        let mut lib = Library::load(Some(&dir));
        assert!(lib.preset("develop").is_some_and(|p| p.builtin));
        let id = lib.save_new("Night / street", "cinematic", edit()).unwrap();
        assert_eq!(id, "mine:night-street");
        assert!(dir.join("night-street.json").exists());
        // The same name again: another file.
        let again = lib.save_new("Night / street", "nope", edit()).unwrap();
        assert_eq!(again, "mine:night-street-2");
        assert_eq!(lib.preset(&again).unwrap().group, MINE);
        assert_eq!(lib.update(&id, edit()).unwrap(), 2);
        assert!(lib.update("develop", edit()).is_err());
        lib.set_favourite(&id, true).unwrap();
        lib.set_favourite("warm", true).unwrap();
        lib.set_collapsed("film", true).unwrap();
        let g = lib.new_group("Trips").unwrap();
        lib.move_to_group(&again, &g).unwrap();
        lib.move_group(&g, -1).unwrap();
        lib.rename_group("bw", "Mono").unwrap();
        let copy = lib.duplicate("bright-and-airy").unwrap().unwrap();
        lib.rename(&copy, "Airy").unwrap();
        std::fs::write(dir.join("broken.json"), "{ not json").unwrap();

        let back = Library::load(Some(&dir));
        let p = back.preset(&id).unwrap();
        assert_eq!((p.version, p.group.as_str()), (2, "cinematic"));
        assert!(back.is_favourite(p));
        assert!(back.is_favourite(back.preset("warm").unwrap()));
        assert!(!back.is_favourite(back.preset("cool").unwrap()));
        assert!(back.is_collapsed("film") && !back.is_collapsed("bw"));
        assert_eq!(back.preset(&again).unwrap().group, g);
        let names: Vec<&str> = back.groups().iter().map(|g| g.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Natural",
                "Cinematic",
                "Film",
                "Mono",
                "Trips",
                "Frames",
                "Mine"
            ]
        );
        // The copy of a built-in still gets the camera's part on a RAW.
        let airy = back.preset(&copy).unwrap();
        assert_eq!(airy.name, "Airy");
        assert!(airy.camera && !airy.builtin);
        assert!(back.mine.len() == 3, "the broken file is skipped");
        let mut back = back;
        back.delete(&again).unwrap();
        assert!(!dir.join("night-street-2.json").exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn first_format_presets_read_with_their_file_name_as_id() {
        let dir = scratch("old-presets");
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(
            dir.join("My look.json"),
            r#"{"format": 1, "name": "My look", "kind": "graph",
                "nodes": [{"id": 1, "type": "exposure", "version": 1, "enabled": true,
                           "input": null, "params": {"ev": 0.4}}]}"#,
        )
        .unwrap();
        let lib = Library::load(Some(&dir));
        let p = lib.preset("My look").unwrap();
        assert_eq!((p.id.as_str(), p.group.as_str()), ("mine:My look", MINE));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
