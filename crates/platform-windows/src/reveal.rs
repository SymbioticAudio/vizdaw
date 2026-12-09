//! Shows a file selected in an Explorer window.

use std::io;
use std::os::windows::process::CommandExt;
use std::path::Path;
use std::process::Command;

/// Opens an Explorer window on `path`'s folder with `path` selected.
///
/// Explorer reads `/select,"<path>"` itself, not by the usual argument
/// rules, so the argument goes through as written (`raw_arg`). Explorer is
/// not waited for, and its exit code means nothing (it answers 1 even when
/// the window opened): only failing to start it is an error.
pub fn reveal(path: &Path) -> io::Result<()> {
    let path = std::path::absolute(path)?;
    Command::new("explorer.exe")
        .raw_arg(select_arg(&path))
        .spawn()
        .map(drop)
        .map_err(|e| io::Error::new(e.kind(), format!("could not show {}: {e}", path.display())))
}

/// Explorer's `/select,"<path>"` argument.
fn select_arg(path: &Path) -> String {
    format!("/select,\"{}\"", path.display())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_select_argument_quotes_the_whole_path() {
        assert_eq!(
            select_arg(Path::new(r"C:\Users\a b\Song, final.viz")),
            r#"/select,"C:\Users\a b\Song, final.viz""#
        );
    }
}
