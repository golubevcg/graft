//! Headless GPU cost of the loupe, at a 4K screen's full-screen viewer (interface scale 1.5).
//!
//! cargo run --release -p graft-render --example loupe_bench -- [--iters 200] [--idle-ms 16]
//!
//! Cases (`--idle-ms` between updates, as the pointer moves at 60 Hz):
//! - move: the loupe moves, the photo is unchanged (everything cached);
//! - edit: a Grain drag step (proxy), loupe off and loupe on.
//!
//! Each reports the CPU time to encode and submit, and submit to GPU done.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use graft_core::{Graph, NodeId, NodeKind, Params, Value};
use graft_render::{
    Gpu, GpuOptions, Loupe, LoupeZoom, Quality, Renderer, SourceImage, ViewTransform,
    size_for_megapixels, wgpu,
};

const VIEWER: (u32, u32) = (3415, 2160);
const SCALE: f64 = 1.5;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut iters = 200usize;
    let mut idle_ms = 16u64;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--iters" => iters = value()?.parse()?,
            "--idle-ms" => idle_ms = value()?.parse()?,
            other => return Err(format!("unknown argument {other}").into()),
        }
    }
    let photo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../reference/photos/R0000462-stairwell.jpg");
    let gpu = Gpu::new(&GpuOptions::default())?;
    println!("GPU      {}", gpu.describe());
    let source = SourceImage::load(&photo)?;
    let working = size_for_megapixels(source.width, source.height, 24.0);
    let mut r = Renderer::new(&gpu, &source, working);
    r.set_display_size(VIEWER.0, VIEWER.1);
    let graph = Graph::chain(&[
        (NodeKind::Exposure, Params::default()),
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 15.0.into())]),
        ),
        (NodeKind::Grain, Params::with(&[("amount", 15.0.into())])),
        (NodeKind::Border, Params::default()),
    ])?;
    let view = graph.last();
    let output = graph.output_size(view, working);
    let margin = 16.0 * SCALE;
    let scale = ((VIEWER.0 as f64 - 2.0 * margin) / output.0 as f64)
        .min((VIEWER.1 as f64 - 2.0 * margin) / output.1 as f64);
    r.set_view_transform(Some(ViewTransform {
        origin: (
            -(VIEWER.0 as f64 / scale - output.0 as f64) / 2.0,
            -(VIEWER.1 as f64 / scale - output.1 as f64) / 2.0,
        ),
        scale: (scale, scale),
    }));
    println!(
        "photo    working {}x{}, viewer {}x{}, {iters} updates, {idle_ms} ms apart",
        working.0, working.1, VIEWER.0, VIEWER.1
    );
    let device = r.device().clone();
    let idle = Duration::from_millis(idle_ms);

    // Everything cached at full resolution, as after the photo has settled.
    r.render(&graph, view, Quality::Full);
    wait(&device);

    let mut i = 0usize;
    let path = |i: usize| {
        let t = i as f64 * 0.05;
        (
            VIEWER.0 as f64 * (0.5 + 0.25 * t.cos()),
            VIEWER.1 as f64 * (0.5 + 0.25 * (1.3 * t).sin()),
        )
    };

    loupe_on(&mut r, path(0));
    r.render(&graph, view, Quality::Full);
    wait(&device);
    report(
        "move",
        measure(iters, idle, &device, || {
            i += 1;
            move_loupe(&mut r, &graph, view, path(i));
        }),
    );

    let mut amount = 15.0;
    let grain_id = graph.chain_order()[2].id;
    let mut edit = |r: &mut Renderer| {
        amount = if amount >= 60.0 { 15.0 } else { amount + 0.5 };
        let edited = with_grain(&graph, grain_id, amount);
        r.render(&edited, view, Quality::Proxy);
    };
    loupe_off(&mut r);
    report(
        "edit, loupe off",
        measure(iters, idle, &device, || edit(&mut r)),
    );
    loupe_on(&mut r, path(0));
    report(
        "edit, loupe on",
        measure(iters, idle, &device, || edit(&mut r)),
    );
    Ok(())
}

// ── The loupe, through the renderer's API ───────────────────────────────────────────────────
//
// Before (the magnifying glass, measured on this machine): every move rendered again, with a
// window-sized overlay: move 1.08 / 2.53 ms total (median / p95); edit 4.74 / 9.71 ms with it
// off, 4.91 / 9.40 ms with it on.

fn loupe_on(r: &mut Renderer, at: (f64, f64)) {
    r.set_loupe(Some(loupe(at)));
}

fn loupe_off(r: &mut Renderer) {
    r.set_loupe(None);
}

/// A move draws the loupe again from the cached output; nothing else runs.
fn move_loupe(r: &mut Renderer, _graph: &Graph, _view: Option<NodeId>, at: (f64, f64)) {
    r.set_loupe(Some(loupe(at)));
    r.render_loupe();
}

fn loupe(at: (f64, f64)) -> Loupe {
    Loupe {
        focus: at,
        scale: SCALE,
        zoom: LoupeZoom::X2,
        size: Loupe::SIZE,
    }
}

/// `graph` with the Grain node's amount set.
fn with_grain(graph: &Graph, id: NodeId, amount: f64) -> Graph {
    let nodes = graph
        .nodes()
        .iter()
        .map(|n| {
            let mut n = n.clone();
            if n.id == id {
                n.params = Params::with(&[("amount", Value::Float(amount))]);
            }
            n
        })
        .collect();
    Graph::from_nodes(nodes).expect("valid graph")
}

// ── Timing ──────────────────────────────────────────────────────────────────────────────────

fn wait(device: &wgpu::Device) {
    let _ = device.poll(wgpu::PollType::wait_indefinitely());
}

/// (CPU encode + submit, submit to GPU done) per update, ms.
fn measure(
    iters: usize,
    idle: Duration,
    device: &wgpu::Device,
    mut update: impl FnMut(),
) -> Vec<(f64, f64)> {
    let mut out = Vec::with_capacity(iters);
    for _ in 0..iters {
        std::thread::sleep(idle);
        let t0 = Instant::now();
        update();
        let t1 = Instant::now();
        wait(device);
        let t2 = Instant::now();
        out.push((ms(t1 - t0), ms(t2 - t1)));
    }
    out
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn report(case: &str, samples: Vec<(f64, f64)>) {
    let stat = |mut v: Vec<f64>| {
        v.sort_by(f64::total_cmp);
        (v[v.len() / 2], v[(v.len() * 95 / 100).min(v.len() - 1)])
    };
    let (cpu_med, cpu_p95) = stat(samples.iter().map(|s| s.0).collect());
    let (gpu_med, gpu_p95) = stat(samples.iter().map(|s| s.1).collect());
    let (all_med, all_p95) = stat(samples.iter().map(|s| s.0 + s.1).collect());
    println!(
        "{case:<16} CPU {cpu_med:5.2} / {cpu_p95:5.2}   GPU {gpu_med:5.2} / {gpu_p95:5.2}   total {all_med:5.2} / {all_p95:5.2} ms (median / p95)"
    );
}
