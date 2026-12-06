//! The fade-shape menu of a region's fade area, opened with a right click
//! in the arrangement and on the Piano Roll's region strip (Swift
//! `RegionDrawing.fadeShapeMenu`, `E/RegionDrawing.swift:290-309`). Its
//! items are the model's ([`fade_menu_items`], from `shape_items`); a pick
//! acts on the region as the document holds it then.

use std::rc::Rc;

use gpui::{AnyElement, Context, Pixels, Point, WeakEntity};
use vizdaw_app::audio_editor::handles::RegionHandle;
use vizdaw_app::region_handles::{FadePick, fade_menu_items};
use vizdaw_ffi::edit::LaneRef;
use vizdaw_ffi::events::EventRow;

use crate::cascade_menu::{CascadeEntry, cascade};
use crate::registry::RegistryScope;
use crate::shell::DocumentWindow;

/// An open fade-shape menu: the region it was opened on, its items and
/// where the pointer was (window points).
pub(crate) struct FadeMenu {
    pub lane: LaneRef,
    pub event: u64,
    pub handle: RegionHandle,
    pub items: Vec<(String, bool, FadePick)>,
    pub at: Point<Pixels>,
}

impl FadeMenu {
    /// The menu of fade `h` of `row` on `lane`, opened at `at`.
    pub(crate) fn of(lane: LaneRef, row: &EventRow, h: RegionHandle, at: Point<Pixels>) -> Self {
        FadeMenu {
            lane,
            event: row.id,
            handle: h,
            items: fade_menu_items(row, h),
            at,
        }
    }
}

/// The menu as a cascade at its point. `close` drops it from its owner
/// (before a pick, and from the backdrop).
pub(crate) fn render(
    id: &'static str,
    menu: &FadeMenu,
    close: fn(&mut DocumentWindow),
    scope: &mut RegistryScope,
    cx: &mut Context<DocumentWindow>,
) -> Vec<AnyElement> {
    let view: WeakEntity<DocumentWindow> = cx.entity().downgrade();
    let (lane, event, handle) = (menu.lane, menu.event, menu.handle);
    let entries = menu
        .items
        .iter()
        .map(|(title, checked, pick)| {
            let (view, pick) = (view.clone(), *pick);
            CascadeEntry::Item {
                title: title.clone(),
                checked: *checked,
                enabled: true,
                icon: None,
                pick: Rc::new(move |_, cx| {
                    view.update(cx, |v, cx| {
                        close(v);
                        v.with_model(cx, |d| d.pick_fade(lane, event, handle, pick));
                        cx.notify();
                    })
                    .ok();
                }),
            }
        })
        .collect();
    let (opening, closing) = (view.clone(), view);
    cascade(
        id,
        entries,
        &[],
        Some(menu.at),
        Rc::new(move |_, _, cx| {
            opening.update(cx, |_, cx| cx.notify()).ok();
        }),
        Rc::new(move |_, cx| {
            closing
                .update(cx, |v, cx| {
                    close(v);
                    cx.notify();
                })
                .ok();
        }),
        scope,
    )
}
