//! Builds a demo catalog for screenshots: folders of copies of the reference photos (named
//! like a camera's), some years apart, with stars, flags, edits and groups.
//!
//! `cargo run -p graft-library --example demo_catalog -- <GRAFT_HOME> <reference/photos>`
//! then run Graft with `GRAFT_HOME` set to the same folder.

use std::path::PathBuf;

use graft_library::{Catalog, Flag, PhotoId, Source, import};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (Some(home), Some(refs)) = (args.get(1), args.get(2)) else {
        eprintln!("usage: demo_catalog <GRAFT_HOME> <reference/photos>");
        std::process::exit(2);
    };
    let home = PathBuf::from(home);
    let mut originals: Vec<PathBuf> = std::fs::read_dir(refs)
        .expect("reference photos")
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("jpg")))
        .collect();
    originals.sort();
    // Southbank's order as in the mockup: 380, 462, 364, 451.
    let order = [1usize, 3, 0, 2];
    let _ = std::fs::remove_dir_all(&home);
    std::fs::create_dir_all(&home).unwrap();
    let mut catalog = Catalog::open_in(&home).unwrap();

    // (folder, photos, year, first number)
    let folders = [
        ("Southbank", 24, 2026, 0),
        ("Night walks", 12, 2026, 1000),
        ("Japan", 30, 2025, 2000),
    ];
    let mut all: Vec<Vec<PhotoId>> = Vec::new();
    for (name, count, year, offset) in folders {
        let dir = home.join("Photos").join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let mut made = Vec::new();
        for i in 0..count {
            let original = &originals[order[i % 4] % originals.len()];
            let base: u32 = original
                .file_name()
                .unwrap()
                .to_string_lossy()
                .get(1..8)
                .and_then(|n| n.parse().ok())
                .unwrap_or(100);
            let number = base + (i / 4) as u32 + offset;
            let to = dir.join(format!("R{number:07}.jpg"));
            if std::fs::hard_link(original, &to).is_err() {
                std::fs::copy(original, &to).unwrap();
            }
            made.push(to);
        }
        let mut found = import::examine(&import::list(std::slice::from_ref(&dir)));
        // Taken a minute apart, in that year.
        let start = chrono::NaiveDate::from_ymd_opt(year, 5, 14)
            .unwrap()
            .and_hms_opt(10, 0, 0)
            .unwrap()
            .and_utc()
            .timestamp();
        // In the order they were made (the four views taken in turn).
        for f in found.iter_mut() {
            let i = made.iter().position(|m| *m == f.path).unwrap_or(0);
            f.taken = start + i as i64 * 60;
        }
        all.push(catalog.import(&found, None, None).photos);
    }

    // Southbank, as in the mockup: in taken order.
    let southbank = catalog.query(
        Source::Folder(catalog.folders()[0].id),
        &graft_library::View::default(),
    );
    let stars = [
        3, 0, 4, 2, 0, 1, 5, 0, 3, 0, 2, 4, 0, 3, 3, 5, 4, 2, 0, 3, 4, 0, 1, 3,
    ];
    for (p, s) in southbank.iter().zip(stars) {
        catalog.set_rating(&[*p], s);
    }
    catalog.set_flag(&[southbank[9]], Flag::Rejected);
    catalog.set_flag(&[southbank[20]], Flag::Rejected);
    catalog.set_flag(&[southbank[6], southbank[15]], Flag::Picked);
    for i in [0, 2, 6, 11] {
        catalog.set_edited(southbank[i], true);
    }
    for (i, p) in all[1].iter().enumerate() {
        catalog.set_rating(&[*p], [2, 3, 0, 4][i % 4]);
    }
    for (i, p) in all[2].iter().enumerate() {
        catalog.set_rating(&[*p], [0, 3, 1, 4, 5][i % 5]);
    }

    let portfolio = catalog.create_group("Portfolio");
    let zine = catalog.create_group("Zine");
    let picks = catalog.create_group("Picks");
    catalog.add_to_group(&southbank[..10], portfolio);
    catalog.add_to_group(&all[2][..8], portfolio);
    catalog.add_to_group(&all[1], zine);
    catalog.add_to_group(&all[2][10..24], zine);
    catalog.add_to_group(&[southbank[6], southbank[15], all[2][4]], picks);
    catalog.set_setting("source", &format!("folder:{}", catalog.folders()[0].id.0));
    catalog.set_setting("photo", &southbank[0].0.to_string());
    println!(
        "{} photos in {} folders, {} groups: {}",
        catalog.photos().len(),
        catalog.folders().len(),
        catalog.groups().len(),
        home.display()
    );
}
