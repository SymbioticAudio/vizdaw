//! The control channel inside the spike (spec §7 check 3): the existing
//! `core_control::Server`, polled every 50 ms on the main thread without
//! blocking; `ui.tree`, `ui.click {element}` and `state.get` are answered
//! from the window's registry.
use std::path::Path;
use std::time::Duration;

use core_control::request::{Command, Pointer};
use core_control::{Config, ControlError, ErrorCode, Server};
use gpui::{App, Context, Window, WindowHandle};
use serde_json::{Value, json};

use crate::shell::SpikeWindow;

const POLL: Duration = Duration::from_millis(50);

/// Answers one call against the spike window.
pub fn handle(
    command: &Command,
    view: &mut SpikeWindow,
    window: &mut Window,
    cx: &mut Context<SpikeWindow>,
) -> Result<Value, ControlError> {
    match command {
        Command::UiTree { .. } => {
            let mut t = view.registry.borrow().tree();
            t["window"] = json!(1);
            Ok(t)
        }
        Command::UiClick {
            at: Pointer::Element(r),
            ..
        } => {
            let mut v = view.press(&r.id, window, cx)?;
            v["window"] = json!(1);
            Ok(v)
        }
        Command::StateGet { .. } => Ok(json!({ "spike": { "counter": view.counter.0 } })),
        _ => Err(ControlError::new(
            ErrorCode::Unavailable,
            "the GPUI spike answers ui.tree, ui.click {element} and state.get only",
        )),
    }
}

/// Starts the server at `path` and pumps it into `window` until it closes.
pub fn start(path: &Path, window: WindowHandle<SpikeWindow>, cx: &mut App) -> Result<(), String> {
    let server = Server::start(path, Config::default()).map_err(|e| e.to_string())?;
    eprintln!("control channel on {}", path.display());
    cx.spawn(async move |cx| {
        let server = server;
        loop {
            cx.background_executor().timer(POLL).await;
            let alive = window.update(cx, |view, window, cx| {
                while let Some(call) = server.next_call() {
                    let r = handle(&call.command, view, window, cx);
                    server.reply(call.token, r);
                }
            });
            if alive.is_err() {
                break;
            }
        }
    })
    .detach();
    Ok(())
}
