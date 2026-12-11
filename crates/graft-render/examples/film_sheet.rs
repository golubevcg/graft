//! Renders photos through the Look node and through Film variants, for comparing by eye.
//!
//! cargo run --release -p graft-render --example film_sheet -- OUT_DIR [--size 900]
//!     [--crop X,Y] [--only A,B] FILES…
//!
//! Each file gets `NAME-look.png` (Lens, +0.7 EV, Look: the standard curve) and one
//! PNG per variant, the Look node replaced by Film (`NAME-VARIANT.png`). `--crop` renders a
//! `size` square at 100% instead, centred at (X, Y) (fractions of the photo); `--only` limits
//! the variants (and the Look) to those named.

use std::path::PathBuf;

use graft_core::{Graph, NodeKind, Params, Value};
use graft_render::{Gpu, GpuOptions, Quality, Renderer, SourceImage};
use image::RgbaImage;

/// (file suffix, Film settings).
fn variants() -> Vec<(&'static str, Vec<(&'static str, Value)>)> {
    vec![
        ("warm400", vec![]),
        ("neutral160", vec![("stock", "neutral-fine-160".into())]),
        ("cine500t", vec![("stock", "tungsten-cine-500".into())]),
        ("slide100", vec![("stock", "vivid-slide-100".into())]),
        (
            "mono400",
            vec![
                ("stock", "mono-400".into()),
                ("paper", "fibre-neutral".into()),
            ],
        ),
        ("warm400-under2", vec![("exposure", (-2.0).into())]),
        ("warm400-over2", vec![("exposure", 2.0.into())]),
        ("warm400-push2", vec![("push", 2.0.into())]),
        ("warm400-negative", vec![("print", false.into())]),
        (
            "warm400-clean",
            vec![("halation", false.into()), ("grain", false.into())],
        ),
        (
            "warm400-halation100",
            vec![
                ("halation_amount", 100.0.into()),
                ("halation_radius", 75.0.into()),
            ],
        ),
        ("warm400-bloom60", vec![("bloom", 60.0.into())]),
        ("warm400-grain100", vec![("grain_amount", 100.0.into())]),
        ("warm400-120", vec![("format", "120".into())]),
        (
            "cine500t-halation100",
            vec![
                ("stock", "tungsten-cine-500".into()),
                ("halation_amount", 100.0.into()),
            ],
        ),
    ]
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().ok_or("OUT_DIR")?.into();
    let mut size = 900.0f64;
    let mut crop: Option<(f64, f64)> = None;
    let mut only: Option<Vec<String>> = None;
    let mut files = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--size" => size = args.next().ok_or("--size value")?.parse()?,
            "--crop" => {
                let v = args.next().ok_or("--crop X,Y")?;
                let (x, y) = v.split_once(',').ok_or("--crop X,Y")?;
                crop = Some((x.parse()?, y.parse()?));
            }
            "--only" => {
                only = Some(
                    args.next()
                        .ok_or("--only names")?
                        .split(',')
                        .map(String::from)
                        .collect(),
                )
            }
            _ => files.push(PathBuf::from(a)),
        }
    }
    std::fs::create_dir_all(&out)?;
    let gpu = Gpu::new(&GpuOptions::default())?;
    let chain = |last: (NodeKind, Params)| {
        Graph::chain(&[
            (NodeKind::Lens, Params::default()),
            (NodeKind::Exposure, Params::with(&[("ev", 0.7.into())])),
            last,
        ])
    };
    for file in files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let source = SourceImage::load(&file)?;
        let mut r = Renderer::new(&gpu, &source, (source.width, source.height));
        match crop {
            Some((x, y)) => {
                let side = size as u32;
                r.set_display_size(side, side);
                r.set_view_transform(Some(graft_render::ViewTransform {
                    origin: (
                        (x * source.width as f64 - size / 2.0).round(),
                        (y * source.height as f64 - size / 2.0).round(),
                    ),
                    scale: (1.0, 1.0),
                }));
            }
            None => {
                let s = size / source.width.max(source.height) as f64;
                r.set_display_size(
                    (source.width as f64 * s).round() as u32,
                    (source.height as f64 * s).round() as u32,
                );
            }
        }
        let wanted = |name: &str| only.as_ref().is_none_or(|o| o.iter().any(|n| n == name));
        let mut save = |graph: &Graph, suffix: &str| -> Result<(), Box<dyn std::error::Error>> {
            r.render(graph, graph.last(), Quality::Full);
            let (w, h, px) = r.readback_display().ok_or("readback")?;
            RgbaImage::from_raw(w, h, px)
                .ok_or("pixels")?
                .save(out.join(format!("{name}-{suffix}.png")))?;
            Ok(())
        };
        if wanted("look") {
            save(&chain((NodeKind::Look, Params::default()))?, "look")?;
        }
        for (suffix, values) in variants() {
            if wanted(suffix) {
                save(&chain((NodeKind::Film, Params::with(&values)))?, suffix)?;
            }
        }
        println!("{name}: {}x{}", source.width, source.height);
    }
    Ok(())
}
