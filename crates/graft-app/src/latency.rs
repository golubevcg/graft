//! Slider-to-pixels latency measurement.
//!
//! Each slider change is timestamped when the input happens. The render thread submits the
//! engine work for it; in `BeforeRendering` the UI thread claims the inputs whose work has been
//! submitted (see `render_thread`), and in `AfterRendering`, after Slint has submitted the
//! frame's own commands, it submits an empty marker. Queue order means the marker completes only
//! once the frame that shows the new value has finished on the GPU. A probe thread blocks on
//! that marker and stamps the time.
//!
//! What remains unmeasured is present -> scan-out (compositor + vsync), at most about one
//! refresh interval plus the swapchain queue.

use std::collections::BTreeMap;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use graft_render::wgpu;

/// One slider change waiting to be shown.
#[derive(Clone, Copy, Debug)]
pub struct Input {
    pub at: Instant,
    pub phase: &'static str,
}

/// The inputs a frame shows, and when the engine work for them was submitted.
pub struct FrameRecord {
    pub inputs: Vec<Input>,
    pub engine_submitted: Instant,
}

struct Job {
    records: Vec<FrameRecord>,
    frame_submitted: Instant,
    marker: wgpu::SubmissionIndex,
}

#[derive(Default)]
pub struct PhaseSamples {
    /// Every input -> GPU finished the first frame showing it (ms).
    pub input_to_gpu_done: Vec<f64>,
    /// Per frame: oldest input it shows -> GPU done (ms).
    pub frame_oldest_to_gpu_done: Vec<f64>,
    /// Every input -> engine work submitted (ms): event loop + waiting for the frame.
    pub input_to_engine_submit: Vec<f64>,
    /// Every input -> Slint finished submitting the frame (ms).
    pub input_to_frame_submit: Vec<f64>,
    /// Interval between consecutive updated frames (ms), only while updates are continuous.
    pub frame_interval: Vec<f64>,
    pub inputs_per_frame: Vec<usize>,
}

pub type Samples = Arc<Mutex<BTreeMap<&'static str, PhaseSamples>>>;

pub struct LatencyProbe {
    tx: Sender<Job>,
    samples: Samples,
    queue: wgpu::Queue,
    device: wgpu::Device,
    last_frame: Option<Instant>,
}

impl LatencyProbe {
    pub fn start(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        let (tx, rx) = channel::<Job>();
        let samples: Samples = Default::default();
        let thread_samples = samples.clone();
        let thread_device = device.clone();
        std::thread::Builder::new()
            .name("latency probe".into())
            .spawn(move || {
                for job in rx {
                    let waited = thread_device.poll(wgpu::PollType::Wait {
                        submission_index: Some(job.marker),
                        timeout: Some(Duration::from_secs(2)),
                    });
                    let done = Instant::now();
                    if let Err(e) = waited {
                        eprintln!("[latency] wait failed: {e}");
                        continue;
                    }
                    let ms = |from: Instant, to: Instant| (to - from).as_secs_f64() * 1e3;
                    let mut all = thread_samples.lock().unwrap();
                    let inputs = || job.records.iter().flat_map(|r| r.inputs.iter());
                    for record in &job.records {
                        for input in &record.inputs {
                            let s = all.entry(input.phase).or_default();
                            s.input_to_gpu_done.push(ms(input.at, done));
                            s.input_to_engine_submit
                                .push(ms(input.at, record.engine_submitted));
                            s.input_to_frame_submit
                                .push(ms(input.at, job.frame_submitted));
                        }
                    }
                    if let Some(oldest) = inputs().min_by_key(|i| i.at).copied() {
                        let s = all.entry(oldest.phase).or_default();
                        s.frame_oldest_to_gpu_done.push(ms(oldest.at, done));
                        s.inputs_per_frame.push(inputs().count());
                    }
                }
            })
            .expect("spawn latency probe");
        Self {
            tx,
            samples,
            queue,
            device,
            last_frame: None,
        }
    }

    pub fn samples(&self) -> Samples {
        self.samples.clone()
    }

    /// Call from `AfterRendering` with the updates this frame shows (possibly none).
    pub fn frame_rendered(&mut self, records: Vec<FrameRecord>) {
        let now = Instant::now();
        let Some(first) = records
            .iter()
            .flat_map(|r| r.inputs.first())
            .next()
            .copied()
        else {
            self.last_frame = None;
            return;
        };
        if let Some(last) = self.last_frame {
            let mut all = self.samples.lock().unwrap();
            all.entry(first.phase)
                .or_default()
                .frame_interval
                .push((now - last).as_secs_f64() * 1e3);
        }
        self.last_frame = Some(now);
        // Slint has already submitted this frame, so the marker completes after it.
        let marker = self.queue.submit([self
            .device
            .create_command_encoder(&Default::default())
            .finish()]);
        let _ = self.tx.send(Job {
            records,
            frame_submitted: now,
            marker,
        });
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Summary {
    pub n: usize,
    pub median: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
    pub mean: f64,
}

pub fn summarize(samples: &[f64]) -> Option<Summary> {
    if samples.is_empty() {
        return None;
    }
    let mut s = samples.to_vec();
    s.sort_by(f64::total_cmp);
    let q = |p: f64| s[((s.len() - 1) as f64 * p).round() as usize];
    Some(Summary {
        n: s.len(),
        median: q(0.5),
        p95: q(0.95),
        p99: q(0.99),
        max: q(1.0),
        mean: s.iter().sum::<f64>() / s.len() as f64,
    })
}

pub fn format_summary(label: &str, samples: &[f64]) -> String {
    match summarize(samples) {
        Some(s) => format!(
            "{label:<34} median {:6.2}  p95 {:6.2}  p99 {:6.2}  max {:6.2}  mean {:6.2} ms  (n={})",
            s.median, s.p95, s.p99, s.max, s.mean, s.n
        ),
        None => format!("{label:<34} (no samples)"),
    }
}

pub fn report(s: &PhaseSamples) -> String {
    let mut out = String::new();
    out.push_str(&format_summary(
        "  input -> GPU done (per input)",
        &s.input_to_gpu_done,
    ));
    out.push('\n');
    out.push_str(&format_summary(
        "  oldest input -> GPU done (frame)",
        &s.frame_oldest_to_gpu_done,
    ));
    out.push('\n');
    out.push_str(&format_summary(
        "  input -> engine submitted",
        &s.input_to_engine_submit,
    ));
    out.push('\n');
    out.push_str(&format_summary(
        "  input -> frame submitted",
        &s.input_to_frame_submit,
    ));
    out.push('\n');
    if let Some(f) = summarize(&s.frame_interval) {
        out.push_str(&format!(
            "  frame interval median {:.2} ms (~{:.0} Hz), inputs per frame mean {:.2}\n",
            f.median,
            1000.0 / f.median,
            s.inputs_per_frame.iter().sum::<usize>() as f64
                / s.inputs_per_frame.len().max(1) as f64
        ));
    }
    out
}
