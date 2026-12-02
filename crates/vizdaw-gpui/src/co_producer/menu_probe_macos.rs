//! The time probe's main-menu observers (Swift `S/MetricsProbe.swift:64-102`):
//! the main menu's tracking sessions through `NSNotificationCenter`. The
//! blocks only stamp the time and queue what happened; the app takes the
//! queue on its own turn, so nothing here touches GPUI while AppKit
//! tracks. Only a menu item's title is kept.

use std::ptr::NonNull;
use std::time::{SystemTime, UNIX_EPOCH};

use block2::RcBlock;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, Task};
use objc2::MainThreadMarker;
use objc2::rc::Retained;
use objc2::runtime::{AnyObject, ProtocolObject};
use objc2_app_kit::{
    NSApplication, NSMenuDidBeginTrackingNotification, NSMenuDidEndTrackingNotification,
    NSMenuItem, NSMenuWillSendActionNotification,
};
use objc2_foundation::{NSNotification, NSNotificationCenter, NSObjectProtocol, NSString};
use vizdaw_app::co_producer::CoProducerMetrics;

use super::probe;

/// What AppKit told, with the wall-clock time it was told.
enum Told {
    Began(u64),
    Chose(String),
    Ended(u64),
}

/// The notification observers and the task that takes their queue; both go
/// when this is dropped.
pub struct Observers {
    observers: Vec<Retained<ProtocolObject<dyn NSObjectProtocol>>>,
    _task: Task<()>,
}

impl Drop for Observers {
    fn drop(&mut self) {
        let center = NSNotificationCenter::defaultCenter();
        for o in &self.observers {
            let object: &AnyObject = o.as_ref();
            // SAFETY: each is an observer this center handed out.
            unsafe { center.removeObserver(object) };
        }
    }
}

fn wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

/// Whether the notification is the main menu's.
fn is_main_menu(note: &NSNotification) -> bool {
    let Some(mtm) = MainThreadMarker::new() else {
        return false;
    };
    let Some(object) = note.object() else {
        return false;
    };
    let Some(main) = NSApplication::sharedApplication(mtm).mainMenu() else {
        return false;
    };
    let main: &AnyObject = main.as_ref();
    std::ptr::eq(&*object as *const AnyObject, main as *const AnyObject)
}

/// The menu item a will-send-action notification names.
fn chosen_title(note: &NSNotification) -> Option<String> {
    let info = note.userInfo()?;
    let key = NSString::from_str("MenuItem");
    let item = info.objectForKey(&key)?;
    let item: &NSMenuItem = item.downcast_ref()?;
    Some(item.title().to_string())
}

/// Starts observing the main menu; None where there is no application
/// (not the main thread, as under test).
pub fn observe(cx: &mut App) -> Option<Observers> {
    MainThreadMarker::new()?;
    let (tx, mut rx) = unbounded::<Told>();
    let center = NSNotificationCenter::defaultCenter();
    let mut observers = Vec::new();
    let mut add = |name: &'static objc2_foundation::NSNotificationName,
                   tx: UnboundedSender<Told>,
                   make: fn(&NSNotification) -> Option<Told>| {
        let block = RcBlock::new(move |note: NonNull<NSNotification>| {
            // SAFETY: AppKit passes a live notification for the call.
            let note = unsafe { note.as_ref() };
            if let Some(told) = make(note) {
                let _ = tx.unbounded_send(told);
            }
        });
        // SAFETY: the block is sendable (it holds only a channel sender)
        // and runs on the posting thread, the main one.
        let token = unsafe {
            center.addObserverForName_object_queue_usingBlock(Some(name), None, None, &block)
        };
        observers.push(token);
    };
    add(
        unsafe { NSMenuDidBeginTrackingNotification },
        tx.clone(),
        |n| is_main_menu(n).then(|| Told::Began(wall_ms())),
    );
    add(
        unsafe { NSMenuWillSendActionNotification },
        tx.clone(),
        |n| chosen_title(n).map(Told::Chose),
    );
    add(unsafe { NSMenuDidEndTrackingNotification }, tx, |n| {
        is_main_menu(n).then(|| Told::Ended(wall_ms()))
    });
    let task = cx.spawn(async move |cx| {
        while let Some(first) = rx.next().await {
            // Whatever AppKit told in one pass is taken together: a chosen
            // item's action is sent after tracking ends, so its title is
            // kept before the session closes.
            let mut batch = vec![first];
            while let Ok(more) = rx.try_recv() {
                batch.push(more);
            }
            cx.update(|cx| {
                let mut ended = Vec::new();
                for told in batch {
                    match told {
                        Told::Began(ms) => probe::menu_began_at(ms, cx),
                        Told::Chose(title) => probe::menu_chose(&title, cx),
                        Told::Ended(ms) => ended.push(ms),
                    }
                }
                for ms in ended {
                    cx.defer(move |cx| probe::menu_ended_at(CoProducerMetrics::clock(ms), cx));
                }
            });
        }
    });
    Some(Observers {
        observers,
        _task: task,
    })
}
