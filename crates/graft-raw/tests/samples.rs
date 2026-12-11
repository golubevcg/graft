//! Decodes every RAW sample in `reference/raw/` (fetch them with
//! `python tools/fetch-raw-samples.py`; missing ones are skipped).

use std::path::PathBuf;
use std::time::Instant;

use graft_raw::{Layout, Preview, RawImage, preview};

fn samples() -> Vec<PathBuf> {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../reference/raw");
    let manifest = std::fs::read_to_string(dir.join("samples.tsv")).expect("samples.tsv");
    let mut found = Vec::new();
    for line in manifest
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
    {
        let name = line.split('\t').next().unwrap();
        let path = dir.join(name);
        if path.exists() {
            found.push(path);
        } else {
            eprintln!("skipping missing sample {name} (run tools/fetch-raw-samples.py)");
        }
    }
    found
}

#[test]
fn decodes_every_sample() {
    for path in samples() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let t = Instant::now();
        let raw = RawImage::open(&path).unwrap_or_else(|e| panic!("{name}: {e}"));
        let ms = t.elapsed().as_secs_f64() * 1e3;
        eprintln!(
            "{name}: {ms:.0} ms {raw:?} cam_xyz {}",
            raw.cam_xyz.is_some()
        );
        assert!(raw.width > 1000 && raw.height > 1000, "{name}: size");
        let channels = match raw.layout {
            Layout::Mosaic { pattern, xtrans } => {
                // Every colour appears in the pattern.
                for c in 0..3 {
                    assert!(
                        pattern.iter().flatten().any(|v| *v == c),
                        "{name}: colour {c}"
                    );
                }
                assert_eq!(xtrans, name.contains("xtrans"), "{name}: X-Trans flag");
                1
            }
            Layout::Rgb => 3,
        };
        assert_eq!(raw.data.len(), (raw.width * raw.height) as usize * channels);
        let black = raw.black[0][0];
        assert!(
            raw.white > black && black >= 0.0,
            "{name}: levels {black}..{}",
            raw.white
        );
        // Not all black and not all clipped.
        let mean = raw.data.iter().map(|v| *v as f64).sum::<f64>() / raw.data.len() as f64;
        assert!(
            mean > black as f64 && mean < raw.white as f64,
            "{name}: mean {mean}"
        );
        assert!(
            raw.as_shot.iter().all(|m| *m > 0.1 && *m < 10.0),
            "{name}: WB {:?}",
            raw.as_shot
        );
        assert!(
            [0, 3, 5, 6].contains(&raw.flip),
            "{name}: flip {}",
            raw.flip
        );
        assert!(
            raw.baseline_exposure.abs() < 4.0,
            "{name}: baseline {}",
            raw.baseline_exposure
        );
    }
}

#[test]
fn extracts_previews() {
    for path in samples() {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let bytes = std::fs::read(&path).unwrap();
        let t = Instant::now();
        let (p, flip) = preview(&bytes).unwrap_or_else(|e| panic!("{name}: {e}"));
        let what = match &p {
            Preview::Jpeg(b) => format!("JPEG {} KB", b.len() / 1024),
            Preview::Rgb8 { width, height, .. } => format!("RGB {width}x{height}"),
        };
        eprintln!(
            "{name}: preview {what}, flip {flip}, {:.0} ms",
            t.elapsed().as_secs_f64() * 1e3
        );
        if let Preview::Jpeg(b) = &p {
            assert_eq!(&b[..2], &[0xff, 0xd8], "{name}: JPEG signature");
        }
    }
}
#[test]
fn decodes_in_parallel_like_sequentially() {
    // The app decodes thumbnails and the open photo on several threads at once.
    let files: Vec<PathBuf> = samples().into_iter().take(3).collect();
    let sequential: Vec<Vec<u16>> = files
        .iter()
        .map(|p| RawImage::open(p).unwrap().data)
        .collect();
    let parallel: Vec<Vec<u16>> = std::thread::scope(|scope| {
        let handles: Vec<_> = files
            .iter()
            .map(|p| scope.spawn(move || RawImage::open(p).unwrap().data))
            .collect();
        handles.into_iter().map(|h| h.join().unwrap()).collect()
    });
    for ((a, b), p) in sequential.iter().zip(&parallel).zip(&files) {
        assert!(
            a == b,
            "{}: decoded differently on parallel threads",
            p.display()
        );
    }
}

#[test]
fn reads_metadata_without_decoding() {
    for path in samples() {
        let bytes = std::fs::read(&path).unwrap();
        let meta = graft_raw::Metadata::read(&bytes).unwrap();
        let decoded = RawImage::decode(&bytes).unwrap().meta;
        assert_eq!(meta, decoded, "{}", path.display());
        assert!(!meta.make.is_empty(), "{}: no make", path.display());
        println!(
            "{}: {} {} | {} {} | {} | f {}mm ({}mm eq.) | gps {:?}",
            path.display(),
            meta.make,
            meta.model,
            meta.lens_make,
            meta.lens,
            meta.datetime,
            meta.focal_length,
            meta.focal_35mm,
            meta.gps
        );
    }
}
