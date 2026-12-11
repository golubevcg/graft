//! Develops RAW files and saves each next to the camera's embedded preview, for checking
//! colour, orientation and demosaicing by eye.
//!
//! cargo run --release -p graft-render --example raw_sheet -- OUT_DIR [--ev 0.7] [--develop] [--crop] FILES…
//!
//! `--develop` renders the photo as Graft opens it (the Develop preset, starting from the
//! exposure measured against the camera's JPEG, or from `--ev`) instead of Exposure alone.
//!
//! `--crop` also writes a 1:1 crop from the centre (demosaicing detail).

use std::path::PathBuf;
use std::time::Instant;

use graft_core::presets::{self, Start};
use graft_core::{Graph, NodeKind, Params};
use graft_render::{Gpu, GpuOptions, Quality, Renderer, SourceImage, ViewTransform};
use image::{GenericImageView, RgbaImage};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().ok_or("OUT_DIR")?.into();
    let mut ev = None;
    let mut crop = false;
    let mut develop = false;
    let mut files = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--ev" => ev = Some(args.next().ok_or("--ev value")?.parse::<f64>()?),
            "--crop" => crop = true,
            "--develop" => develop = true,
            _ => files.push(PathBuf::from(a)),
        }
    }
    std::fs::create_dir_all(&out)?;
    let gpu = Gpu::new(&GpuOptions::default())?;
    for file in files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let t = Instant::now();
        let source = SourceImage::load(&file)?;
        let decoded = t.elapsed();
        let start = source.start.map_or(Start::Guess, Start::Measured);
        let graph = match develop {
            true => {
                let start = ev.map_or(start, Start::Measured);
                presets::build(presets::DEFAULT, Some(start), 1)
                    .ok_or("no default preset")?
                    .0
            }
            false => {
                let ev = ev.unwrap_or(0.0);
                Graph::chain(&[(NodeKind::Exposure, Params::with(&[("ev", ev.into())]))])?
            }
        };
        let mut r = Renderer::new(&gpu, &source, (source.width, source.height));
        gpu.device
            .poll(graft_render::wgpu::PollType::wait_indefinitely())?;
        println!(
            "{name}: {} {}x{}, starts at {:+.2} EV, decode {:.0} ms, upload + develop {:.0} ms",
            source.description,
            source.width,
            source.height,
            start.ev(),
            decoded.as_secs_f64() * 1e3,
            (t.elapsed() - decoded).as_secs_f64() * 1e3
        );

        // Fit into 900 px.
        let s = 900.0 / source.width.max(source.height) as f64;
        let display = (
            (source.width as f64 * s).round() as u32,
            (source.height as f64 * s).round() as u32,
        );
        r.set_display_size(display.0, display.1);
        r.render(&graph, graph.last(), Quality::Full);
        let (w, h, px) = r.readback_display().unwrap();
        let ours = RgbaImage::from_raw(w, h, px).unwrap();

        // The camera's own JPEG, upright, at the same size.
        let mut sheet = RgbaImage::from_pixel(w * 2 + 10, h, image::Rgba([30, 31, 34, 255]));
        image::imageops::overlay(&mut sheet, &ours, 0, 0);
        if let Ok((preview, flip)) = graft_raw::preview(&std::fs::read(&file)?)
            && let graft_raw::Preview::Jpeg(bytes) = preview
            && let Ok(img) = image::load_from_memory(&bytes)
        {
            let img = match flip {
                3 => img.rotate180(),
                5 => img.rotate270(),
                6 => img.rotate90(),
                _ => img,
            };
            let img = img.resize(w, h, image::imageops::FilterType::Triangle);
            let (pw, ph) = img.dimensions();
            image::imageops::overlay(
                &mut sheet,
                &img.to_rgba8(),
                (w + 10) as i64,
                ((h - ph) / 2) as i64,
            );
            let _ = pw;
        }
        sheet.save(out.join(format!("{name}.png")))?;

        if crop {
            // 1:1 crop from the centre.
            let c = 400u32;
            r.set_display_size(c, c);
            r.set_view_transform(Some(ViewTransform {
                origin: (
                    (source.width - c) as f64 / 2.0,
                    (source.height - c) as f64 / 2.0,
                ),
                scale: (1.0, 1.0),
            }));
            r.render(&graph, graph.last(), Quality::Full);
            let (w, h, px) = r.readback_display().unwrap();
            RgbaImage::from_raw(w, h, px)
                .unwrap()
                .save(out.join(format!("{name}-crop.png")))?;
        }
    }
    Ok(())
}
