//! Opening what the file manager and the Dock ask for (Swift
//! `application(_:open:)`, `S/VizDAWApp.swift:343-347`). On macOS the
//! requests are URLs, and GPUI's callback for them has no `App`, so they
//! wait in a channel: a launch's own files arrive before the launch
//! handler runs ([`OpenRequests::waiting`]), later ones as they come
//! ([`OpenRequests::follow`]). On Linux no such call comes; the desktop
//! entry passes the files as arguments ([`crate::control::LaunchOptions`]).
//!
//! A URL is untrusted: it only names a path, and every path goes through
//! [`crate::open_path`], as File › Open's does.

use std::path::{Path, PathBuf};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use futures::{FutureExt, StreamExt};
use gpui::{App, WindowHandle};
use vizdaw_app::open_files::file_url_path;

use crate::shell::DocumentWindow;

/// The URLs the platform asked to open, in order, not yet opened.
pub struct OpenRequests(UnboundedReceiver<Vec<String>>);

/// Registers for the platform's open requests; call before
/// `Application::run`.
pub fn listen(app: &gpui::Application) -> OpenRequests {
    let (urls, requests) = OpenRequests::channel();
    app.on_open_urls(move |u| {
        // Fails only once the app is going.
        urls.unbounded_send(u).ok();
    });
    requests
}

impl OpenRequests {
    /// The requests, and where the platform's URLs go.
    pub fn channel() -> (UnboundedSender<Vec<String>>, OpenRequests) {
        let (tx, rx) = unbounded();
        (tx, OpenRequests(rx))
    }

    /// The files asked for so far.
    pub fn waiting(&mut self) -> Vec<PathBuf> {
        let mut files = vec![];
        while let Some(Some(urls)) = self.0.next().now_or_never() {
            files.extend(paths(&urls));
        }
        files
    }

    /// Opens what arrives from now on, the app brought to the front.
    pub fn follow(mut self, cx: &mut App) {
        cx.spawn(async move |cx| {
            while let Some(urls) = self.0.next().await {
                cx.update(|cx| {
                    cx.activate(true);
                    open_files(&paths(&urls), cx);
                });
            }
        })
        .detach();
    }
}

/// The paths `urls` name; one that names none is only logged.
fn paths(urls: &[String]) -> Vec<PathBuf> {
    urls.iter()
        .filter_map(|url| {
            let path = file_url_path(url);
            if path.is_none() {
                core_fsafe::app_log!("not a file URL, so not opened: {url:?}");
            }
            path
        })
        .collect()
}

/// Opens each path as File › Open does ([`crate::open_path`]); no open
/// project is closed or replaced. The document windows that opened (or
/// came to the front) at once.
pub fn open_files(paths: &[PathBuf], cx: &mut App) -> Vec<WindowHandle<DocumentWindow>> {
    let opened = open_each(paths, cx);
    crate::alerts::present(cx);
    opened
}

/// [`open_files`] without showing the alerts and questions yet (the
/// launch opens its window first).
pub(crate) fn open_each(paths: &[PathBuf], cx: &mut App) -> Vec<WindowHandle<DocumentWindow>> {
    paths
        .iter()
        .filter_map(|p| crate::open_unpresented(&tidy(p), cx))
        .collect()
}

/// `path` without the slash a folder's URL (or a completed argument) ends
/// with, so the project is saved and shown under the path the panels give.
fn tidy(path: &Path) -> PathBuf {
    path.components().collect()
}
