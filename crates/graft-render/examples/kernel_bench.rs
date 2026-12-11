//! Headless GPU cost of one slider update, for a few typical cases.
//!
//! cargo run --release -p graft-render --example kernel_bench -- [--mp 24] [--display 645x820]
//!                                                               [--iters 300] [--photo path]
//!                                                               [--idle-ms 0]
//!
//! Cases (each iteration changes one setting, so that node and everything below it re-run):
//! - Exposure alone (the M0 spike's path),
//! - the Standard chain (Exposure → Contrast → Grain → Border), dragging Exposure, at full
//!   resolution and as a proxy,
//! - the Standard chain dragging Grain (Exposure and Contrast come from the cache).
//!
//! `--idle-ms` sleeps between updates, as when a user makes single slider steps; it shows
//! the cost of the GPU leaving its idle clocks.

use std::path::PathBuf;
use std::time::Instant;

use graft_core::{Graph, NodeId, NodeKind, Params, Value};
use graft_render::{Gpu, GpuOptions, Quality, Renderer, SourceImage, size_for_megapixels};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut mp = 24.0f64;
    let mut display = (645u32, 820u32);
    let mut iters = 300usize;
    let mut idle_ms = 0u64;
    let mut photo = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../reference/photos/R0000462-stairwell.jpg");
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or_else(|| format!("{arg} needs a value"));
        match arg.as_str() {
            "--mp" => mp = value()?.parse()?,
            "--iters" => iters = value()?.parse()?,
            "--idle-ms" => idle_ms = value()?.parse()?,
            "--photo" => photo = value()?.into(),
            "--display" => {
                let v = value()?;
                let (w, h) = v.split_once('x').ok_or("--display WxH")?;
                display = (w.parse()?, h.parse()?);
            }
            other => return Err(format!("unknown argument {other}").into()),
        }
    }

    let gpu = Gpu::new(&GpuOptions::default())?;
    println!("GPU      {}", gpu.describe());
    let source = SourceImage::load(&photo)?;
    let working = size_for_megapixels(source.width, source.height, mp);
    let mut r = Renderer::new(&gpu, &source, working);
    r.set_display_size(display.0, display.1);
    let profiled = r.set_profiling(true);
    println!(
        "image    {} {}x{} -> working {}x{} ({:.1} MP, Rgba16Float), display {}x{}, proxy level {}",
        source.name,
        source.width,
        source.height,
        working.0,
        working.1,
        working.0 as f64 * working.1 as f64 / 1e6,
        display.0,
        display.1,
        r.proxy_level()
    );
    if !profiled {
        println!("(no TIMESTAMP_QUERY on this device: wall time only)");
    }

    let exposure_only = Graph::chain(&[(NodeKind::Exposure, Params::default())])?;
    let standard = Graph::chain(&[
        (NodeKind::Exposure, Params::default()),
        (
            NodeKind::Contrast,
            Params::with(&[("contrast", 15.0.into())]),
        ),
        (NodeKind::Grain, Params::with(&[("amount", 15.0.into())])),
        (NodeKind::Border, Params::default()),
    ])?;
    let cases: [(&str, &Graph, NodeId, &str, Quality); 4] = [
        (
            "Exposure alone, full",
            &exposure_only,
            NodeId(1),
            "ev",
            Quality::Full,
        ),
        (
            "Standard, drag Exposure, full",
            &standard,
            NodeId(1),
            "ev",
            Quality::Full,
        ),
        (
            "Standard, drag Exposure, proxy",
            &standard,
            NodeId(1),
            "ev",
            Quality::Proxy,
        ),
        (
            "Standard, drag Grain, full",
            &standard,
            NodeId(3),
            "amount",
            Quality::Full,
        ),
    ];

    for (label, graph, node, key, quality) in cases {
        let (mut nodes, mut pyramid, mut display_t, mut wall) =
            (Vec::new(), Vec::new(), Vec::new(), Vec::new());
        let mut info = None;
        for i in 0..(iters + 20) {
            let t = ((i as f64) * 0.37).sin();
            let value = if key == "ev" {
                t * 1.5
            } else {
                50.0 + 40.0 * t
            };
            let g = set(graph, node, key, value.into());
            if idle_ms > 0 {
                std::thread::sleep(std::time::Duration::from_millis(idle_ms));
            }
            let t0 = Instant::now();
            info = Some(r.render(&g, g.last(), quality));
            let timings = r.read_timings_blocking();
            if !profiled {
                gpu.device
                    .poll(graft_render::wgpu::PollType::wait_indefinitely())?;
            }
            let elapsed = t0.elapsed().as_secs_f64() * 1e3;
            if i < 20 {
                continue; // warm-up
            }
            wall.push(elapsed);
            if let Some(t) = timings {
                nodes.push(t.nodes_ms);
                pyramid.push(t.pyramid_ms);
                display_t.push(t.display_ms);
            }
        }
        let info = info.expect("ran");
        println!(
            "\n── {label}: {} nodes run, {} cached, nodes at {}x{} ──",
            info.nodes_run, info.cache_hits, info.rendered_size.0, info.rendered_size.1
        );
        if profiled {
            report("GPU nodes pass    ", &mut nodes);
            report("GPU pyramid pass  ", &mut pyramid);
            report("GPU display pass  ", &mut display_t);
        }
        report("submit -> GPU done", &mut wall);
    }
    Ok(())
}

fn set(graph: &Graph, id: NodeId, key: &str, value: Value) -> Graph {
    let nodes = graph
        .nodes()
        .iter()
        .map(|n| {
            let mut n = n.clone();
            if n.id == id {
                let mut values: Vec<(&str, Value)> = n
                    .params
                    .iter()
                    .filter(|(k, _)| *k != key)
                    .map(|(k, v)| (k, v.clone()))
                    .collect();
                values.push((key, value.clone()));
                n.params = Params::with(&values);
            }
            n
        })
        .collect();
    Graph::from_nodes(nodes).expect("valid graph")
}

fn report(label: &str, samples: &mut [f64]) {
    samples.sort_by(f64::total_cmp);
    let q = |p: f64| samples[((samples.len() - 1) as f64 * p).round() as usize];
    println!(
        "{label}  median {:6.3} ms   p95 {:6.3} ms   max {:6.3} ms   (n={})",
        q(0.5),
        q(0.95),
        q(1.0),
        samples.len()
    );
}
