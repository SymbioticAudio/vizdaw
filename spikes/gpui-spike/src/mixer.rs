//! 64 meter strips and a moving playhead, redrawn every frame (spec §7
//! check 4). Meter reads are atomics into a fixed array: no locks, no heap
//! allocation per frame.
use std::time::{Duration, Instant};

use gpui::{
    Bounds, Context, Hsla, IntoElement, Render, Window, canvas, div, fill, point, prelude::*, px,
    rgb, size,
};

use crate::frame_stats::FrameStats;
use crate::meters::MeterFeed;

pub const STRIPS: usize = 64;
fn report_every() -> Duration {
    let secs = std::env::var("SPIKE_REPORT_SECS")
        .ok()
        .and_then(|v| v.parse().ok())
        .unwrap_or(10);
    Duration::from_secs(secs)
}
/// Peak-hold fall per frame at 60 fps (about 20 dB/s on a linear bar).
const DECAY: f32 = 0.985;

pub struct Mixer {
    feed: MeterFeed,
    levels: [(f32, f32); STRIPS],
    peaks: [f32; STRIPS],
    playhead: f32,
    last_frame: Option<Instant>,
    last_report: Instant,
    pub stats: FrameStats,
    frames: u64,
}

impl Mixer {
    pub fn new(feed: MeterFeed) -> Mixer {
        Mixer {
            feed,
            levels: [(0.0, 0.0); STRIPS],
            peaks: [0.0; STRIPS],
            playhead: 0.0,
            last_frame: None,
            last_report: Instant::now(),
            stats: FrameStats::default(),
            frames: 0,
        }
    }

    /// The level shown for strip `i` this frame.
    pub fn level(&self, i: usize) -> (f32, f32) {
        self.levels[i]
    }

    fn tick(&mut self) {
        let now = Instant::now();
        self.frames += 1;
        if std::env::var_os("SPIKE_DEBUG_FRAMES").is_some() && self.frames.is_power_of_two() {
            eprintln!("frame {}", self.frames);
        }
        if let Some(last) = self.last_frame {
            self.stats.record(now - last);
        }
        self.last_frame = Some(now);
        for i in 0..STRIPS.min(self.feed.len()) {
            let (l, r) = self.feed.read(i);
            let (pl, pr) = self.levels[i];
            self.levels[i] = (l.max(pl * DECAY), r.max(pr * DECAY));
            self.peaks[i] = self.peaks[i].max(l.max(r)) * 0.999;
        }
        self.playhead = (self.playhead + 0.0025) % 1.0;
        if now - self.last_report >= report_every() && self.stats.count() > 0 {
            eprintln!(
                "frames={} p50={:?} p99={:?} over_budget={:.3}% dropped={:.3}%",
                self.stats.count(),
                self.stats.p50(),
                self.stats.p99(),
                self.stats.over_budget() * 100.0,
                self.stats.dropped() * 100.0
            );
            self.stats.reset();
            self.last_report = now;
        }
    }
}

fn meter_color(v: f32) -> Hsla {
    if v > 0.9 {
        rgb(0xe0453a).into()
    } else if v > 0.7 {
        rgb(0xe0c03a).into()
    } else {
        rgb(0x3ac06a).into()
    }
}

impl Render for Mixer {
    fn render(&mut self, window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.tick();
        window.request_animation_frame();
        let levels = self.levels;
        let peaks = self.peaks;
        let playhead = self.playhead;
        div().size_full().child(
            canvas(
                |_, _, _| (),
                move |bounds: Bounds<gpui::Pixels>, _, window, _| {
                    let w = bounds.size.width / STRIPS as f32;
                    let lanes_h = px(120.);
                    let meter_top = bounds.origin.y + lanes_h + px(8.);
                    let meter_h = bounds.size.height - lanes_h - px(16.);
                    // Arrangement strip with a playhead.
                    window.paint_quad(fill(
                        Bounds::new(bounds.origin, size(bounds.size.width, lanes_h)),
                        rgb(0x2a2a33),
                    ));
                    for lane in 0..STRIPS {
                        let y = bounds.origin.y + lanes_h * (lane as f32 / STRIPS as f32);
                        if lane % 2 == 0 {
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(bounds.origin.x, y),
                                    size(bounds.size.width, lanes_h / STRIPS as f32),
                                ),
                                rgb(0x30303a),
                            ));
                        }
                    }
                    let x = bounds.origin.x + bounds.size.width * playhead;
                    window.paint_quad(fill(
                        Bounds::new(point(x, bounds.origin.y), size(px(2.), lanes_h)),
                        rgb(0xffffff),
                    ));
                    // Strips: fader track, two meter bars, peak line.
                    for (i, (l, r)) in levels.iter().enumerate() {
                        let x0 = bounds.origin.x + w * i as f32;
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + px(1.), meter_top), size(w - px(2.), meter_h)),
                            rgb(0x24242b),
                        ));
                        let bar_w = (w - px(6.)) / 2.;
                        for (k, v) in [(0usize, *l), (1, *r)] {
                            let v = v.clamp(0.0, 1.0);
                            let h = meter_h * v;
                            window.paint_quad(fill(
                                Bounds::new(
                                    point(
                                        x0 + px(2.) + (bar_w + px(2.)) * k as f32,
                                        meter_top + meter_h - h,
                                    ),
                                    size(bar_w, h),
                                ),
                                meter_color(v),
                            ));
                        }
                        let py = meter_top + meter_h * (1.0 - peaks[i].clamp(0.0, 1.0));
                        window.paint_quad(fill(
                            Bounds::new(point(x0 + px(2.), py), size(w - px(4.), px(1.))),
                            rgb(0xffffff),
                        ));
                    }
                },
            )
            .size_full(),
        )
    }
}
