//! What the plug-in trace says about a window's keyboard focus (plan b018
//! Task 2): the facts one tick read, and the line they make, written only
//! when it differs from the last. Pure, so it is the same on every
//! platform; only macOS reads real facts (`macos.rs`).

/// What AppKit says about a plug-in window's focus.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FocusFacts {
    /// The window is the key window.
    pub key: bool,
    /// `editor:<Class>`, `container`, `gpui`, `window`, `other:<Class>` or
    /// `none`.
    pub first_responder: String,
    /// The window's child windows (a plug-in's menu or popup).
    pub children: usize,
    /// `self`, `child:<Class>`, `other:<Class>` or `none`.
    pub key_window: String,
    /// The application is the active one.
    pub app_active: bool,
}

/// The last focus line a window wrote.
#[derive(Debug, Default)]
pub(crate) struct FocusLog {
    last: Option<String>,
}

fn yes_no(b: bool) -> &'static str {
    if b { "yes" } else { "no" }
}

impl FocusLog {
    /// The line for GPUI's focus (`editor`, `root` or `none`) and the
    /// facts, or `None` when it is the same as the last one.
    pub(crate) fn line(&mut self, gpui_focus: &str, facts: Option<&FocusFacts>) -> Option<String> {
        let line = match facts {
            Some(f) => format!(
                "focus gpui={gpui_focus} key={} fr={} keywin={} children={} active={}",
                yes_no(f.key),
                f.first_responder,
                f.key_window,
                f.children,
                yes_no(f.app_active)
            ),
            None => format!("focus gpui={gpui_focus}"),
        };
        if self.last.as_deref() == Some(line.as_str()) {
            return None;
        }
        self.last = Some(line.clone());
        Some(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_focus_line_is_written_only_when_something_changed() {
        let mut log = FocusLog::default();
        let f = FocusFacts {
            key: true,
            first_responder: "gpui".into(),
            children: 0,
            key_window: "self".into(),
            app_active: true,
        };
        assert_eq!(
            log.line("root", Some(&f)).as_deref(),
            Some("focus gpui=root key=yes fr=gpui keywin=self children=0 active=yes")
        );
        assert_eq!(log.line("root", Some(&f)), None);
        let g = FocusFacts {
            first_responder: "editor:SomeView".into(),
            children: 1,
            ..f
        };
        assert_eq!(
            log.line("editor", Some(&g)).as_deref(),
            Some("focus gpui=editor key=yes fr=editor:SomeView keywin=self children=1 active=yes")
        );
        assert_eq!(
            log.line("editor", None).as_deref(),
            Some("focus gpui=editor")
        );
    }
}
