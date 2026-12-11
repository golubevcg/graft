//! Export end to end: render on the GPU, encode, write each format, read it back.
//! Skipped without a GPU (unless `GRAFT_REQUIRE_GPU=1`).

use std::path::{Path, PathBuf};

use exif::{In, Tag};
use graft_core::{Graph, NodeKind, Params};
use graft_export::{Format, Linear, Metadata, Settings, Space, encode8};
use graft_render::{Gpu, GpuOptions, Quality, Renderer, SourceImage, maths};

fn gpu() -> Option<Gpu> {
    let required = std::env::var_os("GRAFT_REQUIRE_GPU").is_some();
    match Gpu::new(&GpuOptions::default()) {
        // A software renderer (GitHub's machines have no graphics card): slow, and a little off.
        Ok(gpu) if !required && gpu.is_software() => {
            eprintln!("skipping GPU test: only {}", gpu.describe());
            None
        }
        Ok(gpu) => Some(gpu),
        Err(e) if !required => {
            eprintln!("skipping GPU test: {e}");
            None
        }
        Err(e) => panic!("GPU required but unavailable: {e}"),
    }
}

fn reference(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../reference/photos")
        .join(name)
}

fn standard() -> Graph {
    Graph::chain(&[
        (NodeKind::Exposure, Params::default()),
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 15.0.into())]),
        ),
        (NodeKind::Grain, Params::with(&[("amount", 15.0.into())])),
        (NodeKind::Border, Params::default()),
    ])
    .unwrap()
}

fn render(gpu: &Gpu, source: &SourceImage, graph: &Graph) -> Linear {
    let mut r = Renderer::new(gpu, source, (source.width, source.height));
    let (width, height, rgba) = r.render_linear(graph, graph.last());
    Linear {
        width,
        height,
        rgba,
    }
}

#[test]
fn srgb_export_matches_cpu_reference() {
    let Some(gpu) = gpu() else { return };
    let source = SourceImage::load(&reference("R0000380-southbank.jpg"))
        .unwrap()
        .crop(300, 400, 240, 180);
    let g = standard();
    let mut r = Renderer::new(&gpu, &source, (source.width, source.height));
    let linear = r.readback_output(&Graph::default(), None, Quality::Full);
    let image = render(&gpu, &source, &g);
    assert_eq!(
        (image.width, image.height),
        g.output_size(g.last(), (240, 180))
    );
    let pixels = encode8(&image, Space::Srgb);
    let expected = maths::render_cpu(&g, g.last(), &linear).to_srgb8();
    let expected: Vec<u8> = expected
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|p| [p[0], p[1], p[2]])
        .collect();
    let diffs: Vec<u8> = pixels
        .iter()
        .zip(&expected)
        .map(|(a, b)| a.abs_diff(*b))
        .collect();
    let over = diffs.iter().filter(|&&d| d > 2).count();
    assert!(
        over as f64 / diffs.len() as f64 <= 1e-3,
        "{over} channels differ by more than 2 (worst {})",
        diffs.iter().max().unwrap()
    );
}

#[test]
fn writes_every_format_with_profile_and_metadata() {
    let Some(gpu) = gpu() else { return };
    let path = reference("R0000462-stairwell.jpg");
    let source = SourceImage::load(&path).unwrap().crop(200, 300, 320, 240);
    let image = render(&gpu, &source, &standard());
    let metadata = Metadata::read(&path);
    assert!(
        metadata.get(Tag::Make).is_some(),
        "the reference photos carry EXIF"
    );
    let dir = std::env::temp_dir().join(format!("graft-export-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();

    for (format, space) in [
        (Format::Jpeg, Space::Srgb),
        (Format::Png, Space::DisplayP3),
        (Format::Tiff, Space::AdobeRgb),
    ] {
        let out = dir.join(format!("out.{}", format.extensions()[0]));
        let settings = Settings {
            format,
            quality: 90,
            space,
        };
        graft_export::write(&out, &image, &settings, &metadata).unwrap();
        assert!(
            !dir.join(format!("out.{}.part", format.extensions()[0]))
                .exists()
        );

        // Pixels: right size and depth.
        let decoded = image::open(&out).unwrap();
        assert_eq!(
            (decoded.width(), decoded.height()),
            (image.width, image.height)
        );
        let sixteen = matches!(decoded.color(), image::ColorType::Rgb16);
        assert_eq!(
            sixteen,
            format == Format::Tiff,
            "{format:?}: {:?}",
            decoded.color()
        );

        // Profile: the chosen space's.
        let mut decoder = image::ImageReader::open(&out)
            .unwrap()
            .with_guessed_format()
            .unwrap()
            .into_decoder()
            .unwrap();
        let icc = image::ImageDecoder::icc_profile(&mut decoder)
            .unwrap()
            .unwrap_or_else(|| panic!("{format:?} has no ICC profile"));
        assert_eq!(icc, space.icc(), "{format:?}");

        // Metadata: the camera survives, orientation is reset, the software is Graft.
        let exif = exif::Reader::new()
            .read_from_container(&mut std::io::BufReader::new(
                std::fs::File::open(&out).unwrap(),
            ))
            .unwrap_or_else(|e| panic!("{format:?}: no EXIF: {e}"));
        let get = |tag| exif.get_field(tag, In::PRIMARY).map(|f| f.value.clone());
        assert_eq!(
            format!("{:?}", get(Tag::Make)),
            format!("{:?}", metadata.get(Tag::Make).cloned()),
            "{format:?}"
        );
        assert_eq!(
            get(Tag::Orientation).and_then(|v| v.get_uint(0)),
            Some(1),
            "{format:?}"
        );
        assert!(get(Tag::Software).is_some(), "{format:?}");
    }
    std::fs::remove_dir_all(&dir).ok();
}

#[test]
fn raw_metadata_comes_from_libraw_when_exif_cannot_read_it() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../reference/raw");
    for name in [
        "canon-eos-r6.cr3",
        "fujifilm-xt3-xtrans.raf",
        "nikon-z6.nef",
    ] {
        let path = dir.join(name);
        if !path.exists() {
            eprintln!("skipping {name}: run tools/fetch-raw-samples.py");
            continue;
        }
        let metadata = Metadata::read(&path);
        assert!(metadata.get(Tag::Make).is_some(), "{name}: no make");
        assert!(
            metadata.get(Tag::ExposureTime).is_some(),
            "{name}: no exposure"
        );
        assert!(
            metadata.get(Tag::Orientation).is_none(),
            "{name}: orientation kept"
        );
    }
}
