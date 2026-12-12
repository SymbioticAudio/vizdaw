//! The seam between a platform backend and the renderer: what a cycle needs
//! of it, so a backend is tested with a fake.

use crate::backend::{BlockTime, InputBlock};
use crate::render::{Faults, Renderer};

/// What a render cycle needs of the renderer: the seam each platform backend is tested through.
pub trait Render: Send {
    /// The rate it renders at. // RT
    fn sample_rate(&self) -> f64;
    /// The most frames it takes at once.
    fn max_frames(&self) -> u32;
    /// Sets fault bits. // RT
    fn raise(&self, f: Faults);
    /// Renders one block, as [`Renderer::process_input`]. // RT
    fn render(
        &mut self,
        out: &mut [&mut [f32]],
        frames: u32,
        time: BlockTime,
        input: InputBlock<'_>,
    );
}

impl Render for Renderer {
    fn sample_rate(&self) -> f64 {
        self.config().sample_rate
    }
    fn max_frames(&self) -> u32 {
        self.config().max_frames
    }
    fn raise(&self, f: Faults) {
        Renderer::raise(self, f);
    }
    fn render(
        &mut self,
        out: &mut [&mut [f32]],
        frames: u32,
        time: BlockTime,
        input: InputBlock<'_>,
    ) {
        self.process_input(out, frames, time, input);
    }
}
