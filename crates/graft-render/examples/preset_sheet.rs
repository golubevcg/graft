//! A contact sheet of the built-in presets: every preset on every photo given, for tuning
//! their values by eye.
//!
//! cargo run --release -p graft-render --example preset_sheet -- OUT_DIR [--size 480]
//!     [--only ID,ID] [--group natural,film] [LABEL=]FILE…
//!
//! Writes `PHOTO-original.png` and `PHOTO-ID.png` (each `size` pixels on its long side,
//! rendered at full quality) and `index.html`: one row per preset with the settings it
//! changes from each node's defaults, one column per photo, headed by its LABEL if it has
//! one (`night=DSC1234.NEF`).

use std::fmt::Write as _;
use std::path::PathBuf;

use graft_core::presets::{self, Preset, Start};
use graft_core::{Graph, NodeKind, Params, PhotoFacts, Value};
use graft_render::{Gpu, GpuOptions, Quality, Renderer, SourceImage};
use image::RgbaImage;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let out: PathBuf = args.next().ok_or("OUT_DIR")?.into();
    let mut size = 480.0f64;
    let mut only: Option<Vec<String>> = None;
    let mut groups: Option<Vec<String>> = None;
    let list = |v: Option<String>| -> Option<Vec<String>> {
        Some(v?.split(',').map(String::from).collect())
    };
    let mut files = Vec::new();
    while let Some(a) = args.next() {
        match a.as_str() {
            "--size" => size = args.next().ok_or("--size value")?.parse()?,
            "--only" => only = Some(list(args.next()).ok_or("--only ids")?),
            "--group" => groups = Some(list(args.next()).ok_or("--group ids")?),
            _ => files.push(match a.split_once('=') {
                Some((label, file)) => (Some(label.to_string()), PathBuf::from(file)),
                None => (None, PathBuf::from(a)),
            }),
        }
    }
    if files.is_empty() {
        return Err("usage: preset_sheet OUT_DIR [--size 480] [--only ID,ID] [LABEL=]FILE…".into());
    }
    std::fs::create_dir_all(&out)?;
    let chosen: Vec<&Preset> = presets::builtins()
        .iter()
        .filter(|p| only.as_ref().is_none_or(|o| o.contains(&p.id)))
        .filter(|p| groups.as_ref().is_none_or(|g| g.contains(&p.group)))
        .collect();

    let gpu = Gpu::new(&GpuOptions::default())?;
    let mut photos = Vec::new();
    for (label, file) in &files {
        let name = file.file_stem().unwrap().to_string_lossy().into_owned();
        let source = SourceImage::load(file)?;
        let raw = graft_render::is_raw(file);
        let start = raw.then_some(source.start.map_or(Start::Guess, Start::Measured));
        let full = (source.width, source.height);
        let facts = PhotoFacts {
            filename: name.clone(),
            date: graft_library::day_of(graft_library::import::file_facts(file).1),
            raw,
        };
        let mut r = Renderer::new(&gpu, &source, full);
        let mut save =
            |graph: &Graph, view, suffix: &str| -> Result<(), Box<dyn std::error::Error>> {
                let output = graph.output_size(view, full);
                let s = size / output.0.max(output.1) as f64;
                r.set_display_size(
                    (output.0 as f64 * s).round() as u32,
                    (output.1 as f64 * s).round() as u32,
                );
                r.render(graph, view, Quality::Full);
                let (w, h, px) = r.readback_display().ok_or("readback")?;
                RgbaImage::from_raw(w, h, px)
                    .ok_or("pixels")?
                    .save(out.join(format!("{name}-{suffix}.png")))?;
                Ok(())
            };
        let original = Graph::chain(&[(NodeKind::Exposure, Params::default())])?;
        save(&original, original.last(), "original")?;
        for preset in &chosen {
            let (graph, view) = preset.build(start, 1);
            save(&graph.for_photo(&facts), view, &preset.id)?;
        }
        println!("{name}: {}x{}", source.width, source.height);
        photos.push((label.clone(), name));
    }
    std::fs::write(out.join("index.html"), page(&chosen, &photos))?;
    println!("{}", out.join("index.html").display());
    Ok(())
}

/// Each node of the preset with the settings it changes from the node's defaults.
fn settings(preset: &Preset) -> Vec<String> {
    preset
        .graph
        .nodes()
        .iter()
        .map(|node| {
            let defaults = Params::defaults(node.kind);
            let changed: Vec<String> = node
                .params
                .iter()
                .filter(|(k, v)| defaults.get(k) != Some(*v))
                .map(|(k, v)| format!("{k} {}", value(v)))
                .collect();
            let off = if node.enabled { "" } else { " (off)" };
            match changed.is_empty() {
                true => format!("{}{off}", node.kind.spec().label),
                false => format!("{}{off}: {}", node.kind.spec().label, changed.join(", ")),
            }
        })
        .collect()
}

fn value(v: &Value) -> String {
    match v {
        Value::Bool(b) => b.to_string(),
        Value::Float(f) => format!("{}", (f * 1000.0).round() / 1000.0),
        Value::Choice(c) | Value::Text(c) => c.clone(),
        Value::Points(p) => format!("{} points", p.len()),
    }
}

/// `photos`: (label, file name without extension).
fn page(chosen: &[&Preset], photos: &[(Option<String>, String)]) -> String {
    let mut html = String::from(
        "<!DOCTYPE html><meta charset=utf-8><title>Graft presets</title><style>\
         body{background:#1D2021;color:#D5DADB;font:13px system-ui;margin:24px}\
         table{border-collapse:collapse}td,th{padding:6px;vertical-align:top}\
         th{font-weight:500;color:#B4BCBE;text-align:left}\
         td.n{width:220px}b{font-weight:600}small{color:#8A9496;display:block;margin-top:4px;\
         line-height:1.5}img{display:block;max-width:300px;max-height:300px}\
         tr+tr td{border-top:1px solid #2E3436}</style><table><tr><th></th>",
    );
    for (label, photo) in photos {
        match label {
            Some(label) => write!(html, "<th>{label}<small>{photo}</small></th>"),
            None => write!(html, "<th>{photo}</th>"),
        }
        .ok();
    }
    html.push_str("</tr><tr><td class=n><b>Original</b></td>");
    for (_, photo) in photos {
        let _ = write!(html, "<td><img src=\"{photo}-original.png\"></td>");
    }
    html.push_str("</tr>");
    for preset in chosen {
        let _ = write!(
            html,
            "<tr><td class=n><b>{}</b> · {}<small>{}</small></td>",
            preset.name,
            preset.group,
            settings(preset).join("<br>")
        );
        for (_, photo) in photos {
            let _ = write!(html, "<td><img src=\"{photo}-{}.png\"></td>", preset.id);
        }
        html.push_str("</tr>");
    }
    html.push_str("</table>\n");
    html
}
