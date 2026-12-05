//! Runs the command after `--` against a private PipeWire daemon with null
//! devices, for checks from a shell:
//!
//! ```text
//! cargo run -p platform-linux --features test-daemon --example with_daemon -- pw-dump
//! ```
//!
//! The command gets the daemon's socket as `PIPEWIRE_REMOTE` and none of the
//! user's other PipeWire, Pulse or JACK variables. The daemon ends with it.

use platform_linux::testing::Daemon;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match args.first().map(String::as_str) {
        Some("--") => &args[1..],
        _ => &args[..],
    };
    let Some((program, rest)) = args.split_first() else {
        eprintln!("usage: with_daemon -- <command> [arguments]");
        std::process::exit(2);
    };
    let daemon = Daemon::start();
    eprintln!("private daemon at {}", daemon.socket().display());
    let status = daemon.command(program).args(rest).status();
    drop(daemon);
    match status {
        Ok(s) => std::process::exit(s.code().unwrap_or(1)),
        Err(e) => {
            eprintln!("{program}: {e}");
            std::process::exit(127);
        }
    }
}
