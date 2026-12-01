//! Fade and gain handles (plan 5b Ruling 7, `E/RegionEditing.swift:31-193`):
//! the full target of a drag on a region's fades, crossfade and gain.
//! Pure, and shared with a later arrangement slice (plan 10f Ruling 8).

use vizdaw_ffi::edit::{AudioEdit, CrossfadeLengthRow, EditCommand};
use vizdaw_ffi::events::{EventRow, FadeRow, FadeShapeRow};

use super::AudioEditorEntry;
use crate::arrangement::{Point, Rect};

/// The parts of an audio region a press can grab (spec §10.2).
/// `Crossfade` is the X a crossfaded region shows in place of its fade-in
/// corner (plan 6c): it sets the crossfade's length.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RegionHandle {
    FadeIn,
    FadeOut,
    Gain,
    Crossfade,
}

/// Narrower regions show no handles (`E/RegionEditing.swift:38`).
pub const MIN_WIDTH: f32 = 24.;
/// `E/RegionEditing.swift:39`.
pub const DB_PER_POINT: f32 = 0.25;
/// With ⇧ (`E/RegionEditing.swift:41`).
pub const FINE_DB_PER_POINT: f32 = 0.05;

/// The fade shapes, as menus, pickers and the inspector name them
/// (`M/RegionCommands.swift:35-37`).
pub const FADE_SHAPES: [(FadeShapeRow, &str); 4] = [
    (FadeShapeRow::Linear, "Linear"),
    (FadeShapeRow::EqualPower, "Equal Power"),
    (FadeShapeRow::Exponential, "Exponential"),
    (FadeShapeRow::SCurve, "S-Curve"),
];

/// The gesture's (and undo step's) name (`E/RegionEditing.swift:46-53`).
pub fn handle_label(h: RegionHandle) -> &'static str {
    match h {
        RegionHandle::FadeIn => "Fade In",
        RegionHandle::FadeOut => "Fade Out",
        RegionHandle::Gain => "Region Gain",
        RegionHandle::Crossfade => "Crossfade",
    }
}

/// `Int64(clamping:)`.
fn clamped(v: u64) -> i64 {
    i64::try_from(v).unwrap_or(i64::MAX)
}

fn frames_per_point(r: &EventRow, rect: Rect) -> f64 {
    r.frames as f64 / f64::from(rect.width.max(1.))
}

fn share(frames: i64, r: &EventRow) -> f32 {
    (frames.max(0) as f64 / r.frames.max(1) as f64) as f32
}

/// Where the fade in ends.
pub fn fade_in_x(r: &EventRow, rect: Rect) -> f32 {
    rect.x + share(r.fade_in.length, r).min(1.) * rect.width
}

/// Where the fade out starts.
pub fn fade_out_x(r: &EventRow, rect: Rect) -> f32 {
    rect.max_x() - share(r.fade_out.length, r).min(1.) * rect.width
}

/// How long the crossfade on `r` can be (pre-flight F17,
/// `M/RegionCommands.swift:41-45`): the overlap, within what the fade out
/// leaves of the region; never below 0.
pub fn crossfade_room(r: &EventRow) -> i64 {
    // Both sides are 0 or more, so the difference cannot overflow.
    let left = clamped(r.frames) - r.fade_out.length.max(0);
    clamped(r.overlap_frames).min(left).max(0)
}

/// The fades `(fade_in, fade_out)` after dragging `handle` by `dx` points,
/// clamped so both fit the region; a crossfade's fade in stays within 1
/// frame and its room. A NaN `dx` is no move; the product is held within
/// ±1e15 before the cast.
pub fn fades(r: &EventRow, handle: RegionHandle, dx: f32, rect: Rect) -> (i64, i64) {
    let len = clamped(r.frames);
    let product = f64::from(dx) * frames_per_point(r, rect);
    let delta = if product.is_nan() {
        0
    } else {
        product.round().clamp(-1e15, 1e15) as i64
    };
    let fi = r.fade_in.length.max(0);
    let fo = r.fade_out.length.max(0);
    match handle {
        RegionHandle::FadeIn => (fi.saturating_add(delta).max(0).min((len - fo).max(0)), fo),
        RegionHandle::FadeOut => (fi, fo.saturating_sub(delta).max(0).min((len - fi).max(0))),
        RegionHandle::Gain => (fi, fo),
        RegionHandle::Crossfade => (
            fi.saturating_add(delta)
                .max(1)
                .min(crossfade_room(r).max(1)),
            fo,
        ),
    }
}

/// A fade drag's full target (`None`: no change). The X's is the
/// crossfade at its new length, in its shape.
pub fn fade_command(
    r: &EventRow,
    handle: RegionHandle,
    dx: f32,
    rect: Rect,
) -> Option<EditCommand> {
    let (fi, fo) = fades(r, handle, dx, rect);
    if fi == r.fade_in.length && fo == r.fade_out.length {
        return None;
    }
    let edit = if handle == RegionHandle::Crossfade {
        AudioEdit::Crossfade {
            event: r.id,
            length: CrossfadeLengthRow::Frames {
                frames: fi.max(0) as u64,
            },
            shape: r.fade_in.shape,
        }
    } else {
        AudioEdit::SetFades {
            event: r.id,
            fade_in: FadeRow {
                length: fi,
                shape: r.fade_in.shape,
            },
            fade_out: FadeRow {
                length: fo,
                shape: r.fade_out.shape,
            },
        }
    };
    Some(EditCommand::Audio { edit })
}

/// The X drag's readout: the crossfade's length after dragging `dx`
/// points, in whole ms at `rate` ("625 ms").
pub fn crossfade_readout(r: &EventRow, dx: f32, rect: Rect, rate: u32) -> String {
    AudioEditorEntry::fade_text(fades(r, RegionHandle::Crossfade, dx, rect).0, rate)
}

/// The gain after dragging the band `dy` points (up is louder), in tenths
/// of a dB within −144…+24. A NaN `dy` is no move.
pub fn gain(r: &EventRow, dy: f32, fine: bool) -> f32 {
    if dy.is_nan() {
        return r.gain_db;
    }
    let rate = if fine {
        FINE_DB_PER_POINT
    } else {
        DB_PER_POINT
    };
    let g = r.gain_db - dy * rate;
    let g = ((g * 10.).round() / 10.).clamp(-144., 24.);
    // A NaN stored gain counts as the floor, never as a NaN edit.
    if g.is_nan() { -144. } else { g }
}

/// A gain drag's full target (`None`: no change).
pub fn gain_command(r: &EventRow, dy: f32, fine: bool) -> Option<EditCommand> {
    let g = gain(r, dy, fine);
    (g != r.gain_db).then_some(EditCommand::Audio {
        edit: AudioEdit::SetGain {
            event: r.id,
            gain_db: g,
        },
    })
}

/// ⌥-click on the band: 0 dB (`None` when it is already).
pub fn reset_gain(r: &EventRow) -> Option<EditCommand> {
    (r.gain_db != 0.).then_some(EditCommand::Audio {
        edit: AudioEdit::SetGain {
            event: r.id,
            gain_db: 0.,
        },
    })
}

/// A fade's new shape (`None`: the same shape, or not a fade;
/// `E/RegionEditing.swift:164-177`). A crossfade keeps its length, at
/// least 1 frame.
pub fn shape_command(
    r: &EventRow,
    handle: RegionHandle,
    shape: FadeShapeRow,
) -> Option<EditCommand> {
    let edit = match handle {
        RegionHandle::FadeIn if r.fade_in.shape != shape => AudioEdit::SetFades {
            event: r.id,
            fade_in: FadeRow {
                length: r.fade_in.length,
                shape,
            },
            fade_out: r.fade_out,
        },
        RegionHandle::Crossfade if r.fade_in.shape != shape => AudioEdit::Crossfade {
            event: r.id,
            length: CrossfadeLengthRow::Frames {
                frames: r.fade_in.length.max(1) as u64,
            },
            shape,
        },
        RegionHandle::FadeOut if r.fade_out.shape != shape => AudioEdit::SetFades {
            event: r.id,
            fade_in: r.fade_in,
            fade_out: FadeRow {
                length: r.fade_out.length,
                shape,
            },
        },
        _ => return None,
    };
    Some(EditCommand::Audio { edit })
}

/// Which fade's area `p` is in (between the region's edge and the fade's
/// handle, for a fade with a length): the shape menu's target. A
/// crossfade's fade in is `Crossfade` (`E/RegionEditing.swift:182-187`).
pub fn fade_area(p: Point, r: &EventRow, rect: Rect) -> Option<RegionHandle> {
    if !rect.contains(p) {
        return None;
    }
    if r.fade_in.length > 0 && p.x <= fade_in_x(r, rect) {
        return Some(if r.crossfade {
            RegionHandle::Crossfade
        } else {
            RegionHandle::FadeIn
        });
    }
    if r.fade_out.length > 0 && p.x >= fade_out_x(r, rect) {
        return Some(RegionHandle::FadeOut);
    }
    None
}
