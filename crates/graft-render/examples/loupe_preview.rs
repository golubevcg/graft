//! Renders a photo fitted into a viewer with the loupe over it, composited the way the app
//! shows it (viewer background, photo, loupe), to look at the loupe.
//!
//! cargo run -p graft-render --example loupe_preview -- OUT.png PHOTO [X Y [ZOOM [SCALE]]]
//!
//! ZOOM is 1.5, 2, 4 or 1:1; SCALE the interface scale (1.5 on a 4K screen).

use graft_core::{Graph, NodeKind, Params};
use graft_render::{
    Gpu, GpuOptions, Loupe, LoupeZoom, Quality, Renderer, SourceImage, ViewTransform,
};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [out, photo, rest @ ..] = args.as_slice() else {
        return Err("usage: loupe_preview OUT.png PHOTO [X Y [ZOOM [SCALE]]]".into());
    };
    let num = |i: usize, default: f64| rest.get(i).and_then(|v| v.parse().ok()).unwrap_or(default);
    let zoom = match rest.get(2).map(String::as_str) {
        None | Some("2") => LoupeZoom::X2,
        Some("1.5") => LoupeZoom::X1_5,
        Some("4") => LoupeZoom::X4,
        Some("1:1") => LoupeZoom::Actual,
        Some(other) => return Err(format!("zoom {other}: 1.5, 2, 4 or 1:1").into()),
    };
    let scale = num(3, 1.0);
    let viewer = ((1100.0 * scale) as u32, (760.0 * scale) as u32);
    let loupe = Loupe {
        focus: (num(0, 520.0) * scale, num(1, 330.0) * scale),
        scale,
        zoom,
        size: Loupe::SIZE,
    };

    let gpu = Gpu::new(&GpuOptions::default())?;
    let source = SourceImage::load(photo.as_ref())?;
    let raw = graft_render::is_raw(photo.as_ref());
    let mut nodes = vec![
        (
            NodeKind::Exposure,
            Params::with(&[("ev", if raw { 0.7 } else { 0.0 }.into())]),
        ),
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 15.0.into())]),
        ),
    ];
    if raw {
        nodes.push((NodeKind::Look, Params::default()));
    }
    let graph = Graph::chain(&nodes)?;
    let mut r = Renderer::new(&gpu, &source, (source.width, source.height));
    r.set_display_size(viewer.0, viewer.1);
    let output = graph.output_size(graph.last(), (source.width, source.height));
    let margin = 16.0 * scale;
    let fit = ((viewer.0 as f64 - 2.0 * margin) / output.0 as f64)
        .min((viewer.1 as f64 - 2.0 * margin) / output.1 as f64);
    r.set_view_transform(Some(ViewTransform {
        origin: (
            -(viewer.0 as f64 / fit - output.0 as f64) / 2.0,
            -(viewer.1 as f64 / fit - output.1 as f64) / 2.0,
        ),
        scale: (fit, fit),
    }));
    r.set_loupe(Some(loupe));
    let placement = r
        .render(&graph, graph.last(), Quality::Full)
        .loupe
        .ok_or("no loupe")?;
    let (w, h, display) = r.readback_display().ok_or("no display")?;
    let (lw, lh, overlay) = r.readback_loupe().ok_or("no loupe texture")?;

    // Layers with straight alpha over the viewer background; the loupe at its placement.
    let bg = [30.0, 31.0, 34.0];
    let (ox, oy) = (placement.texture.0 as i64, placement.texture.1 as i64);
    let mut composite = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h as i64 {
        for x in 0..w as i64 {
            let i = ((y * w as i64 + x) * 4) as usize;
            let d = &display[i..i + 4];
            let (lx, ly) = (x - ox, y - oy);
            let o = if (0..lw as i64).contains(&lx) && (0..lh as i64).contains(&ly) {
                let j = ((ly * lw as i64 + lx) * 4) as usize;
                [overlay[j], overlay[j + 1], overlay[j + 2], overlay[j + 3]]
            } else {
                [0; 4]
            };
            for c in 0..3 {
                let (da, oa) = (d[3] as f32 / 255.0, o[3] as f32 / 255.0);
                let under = d[c] as f32 * da + bg[c] * (1.0 - da);
                let v = o[c] as f32 * oa + under * (1.0 - oa);
                composite.push(v.round().clamp(0.0, 255.0) as u8);
            }
            composite.push(255);
        }
    }
    image::RgbaImage::from_raw(w, h, composite)
        .ok_or("size")?
        .save(out)?;
    println!(
        "wrote {out}: loupe {} at {:?}",
        placement.zoom.label(),
        placement.frame
    );
    Ok(())
}
