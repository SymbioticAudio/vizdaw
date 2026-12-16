//! Fade and gain handles (plan 5b Ruling 7, `E/RegionEditing.swift:31-193`):
//! the full target of a drag on a region's fades, crossfade and gain.
//! Pure, and shared by the Audio Editor, the arrangement and the region
//! strip (plan 10f Ruling 8); `rects` and `hit` are the latter two's.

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

/// A shape menu item: its title, whether it is checked, and the edit it
/// sends (`None`: the same shape, which still lists and sends nothing).
pub type ShapeItem = (String, bool, Option<EditCommand>);

/// "Remove Crossfade" (`E/RegionDrawing.swift:304`).
pub const REMOVE_CROSSFADE: &str = "Remove Crossfade";

/// A corner handle's side (`E/RegionEditing.swift:33`).
pub const SIZE: f32 = 7.;
/// The gain band's height along the top edge (`E/RegionEditing.swift:35`).
pub const BAND: f32 = 4.;
/// What a press reaches beyond a handle's rect (`E/RegionEditing.swift:86`).
pub(crate) const SLACK: f32 = 2.;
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

/// The corner squares, `size` a side, along the top edge: centred on the
/// end of the fade in (or crossfade) and on the start of the fade out.
pub(super) fn corner_rects(r: &EventRow, rect: Rect, size: f32) -> [Rect; 2] {
    [fade_in_x(r, rect), fade_out_x(r, rect)].map(|cx| Rect {
        x: cx - size / 2.,
        y: rect.y,
        width: size,
        height: size,
    })
}

/// The handles of `r` in `rect`, in hit order: the crossfade or fade in,
/// the fade out, the gain band; none when it is narrower than
/// [`MIN_WIDTH`] or lower than [`SIZE`] (`E/RegionEditing.swift:74-81`).
pub fn rects(r: &EventRow, rect: Rect) -> Vec<(RegionHandle, Rect)> {
    if rect.width < MIN_WIDTH || rect.height < SIZE {
        return vec![];
    }
    let first = if r.crossfade {
        RegionHandle::Crossfade
    } else {
        RegionHandle::FadeIn
    };
    let [fade_in, fade_out] = corner_rects(r, rect, SIZE);
    vec![
        (first, fade_in),
        (RegionHandle::FadeOut, fade_out),
        (
            RegionHandle::Gain,
            Rect {
                height: BAND,
                ..rect
            },
        ),
    ]
}

/// What a press at `p` grabs: a corner first, then the gain band, each
/// with 2 points of slack (`E/RegionEditing.swift:85-88`).
pub fn hit(p: Point, r: &EventRow, rect: Rect) -> Option<RegionHandle> {
    rects(r, rect)
        .into_iter()
        .find(|(_, b)| b.outset(SLACK).contains(p))
        .map(|(h, _)| h)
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

/// A handle drag's full target, `dx`/`dy` points from the press (the gain
/// follows `dy`, a fade `dx`; `None`: no change;
/// `E/RegionEditing.swift:146-156`).
pub fn target(
    r: &EventRow,
    h: RegionHandle,
    rect: Rect,
    dx: f32,
    dy: f32,
    fine: bool,
) -> Option<EditCommand> {
    match h {
        RegionHandle::Gain => gain_command(r, dy, fine),
        RegionHandle::FadeIn | RegionHandle::FadeOut | RegionHandle::Crossfade => {
            fade_command(r, h, dx, rect)
        }
    }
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

/// The shape menu of fade `h` (`E/RegionDrawing.swift:290-309`): "‹Fade
/// In|Fade Out|Crossfade›: ‹shape›" for each shape, the current one
/// checked; a crossfade's adds "Remove Crossfade".
pub fn shape_items(r: &EventRow, h: RegionHandle) -> Vec<ShapeItem> {
    let current = if h == RegionHandle::FadeOut {
        r.fade_out.shape
    } else {
        r.fade_in.shape
    };
    let fade = handle_label(h);
    let mut items: Vec<ShapeItem> = FADE_SHAPES
        .iter()
        .map(|&(shape, title)| {
            (
                format!("{fade}: {title}"),
                shape == current,
                shape_command(r, h, shape),
            )
        })
        .collect();
    if h == RegionHandle::Crossfade {
        items.push((
            REMOVE_CROSSFADE.into(),
            false,
            Some(EditCommand::Audio {
                edit: AudioEdit::RemoveCrossfade { event: r.id },
            }),
        ));
    }
    items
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
