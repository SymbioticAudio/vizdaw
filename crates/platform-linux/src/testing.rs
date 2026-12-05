//! A private PipeWire daemon for the live tests (feature `test-daemon`): null
//! devices only, in a folder of its own under the temp folder, never the
//! user's session.
//!
//! - The daemon runs `CONFIG`, written here: no ALSA, no real-time module, no
//!   Pulse or JACK, no D-Bus; two null devices, the Dummy driver and a
//!   `default` metadata object.
//! - Every program started here gets the whole path of its socket as
//!   `PIPEWIRE_REMOTE`, the folder as its runtime folder, and none of the
//!   user's other `PIPEWIRE_*`, `PULSE_*` or `JACK_*` variables.
//! - This process passes the same path as `remote.name` ([`remote`]), and
//!   refuses to start when one of those variables of its own could send it
//!   elsewhere. A daemon whose core is not [`PRIVATE_CORE`] is refused
//!   before anything is made there.
//!
//! A test helper: it fails loudly.
#![allow(clippy::panic, clippy::expect_used, clippy::unwrap_used)]

use crate::pipewire::client::{Connection, PRIVATE_CORE};
use std::ffi::{CStr, CString};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// The daemon's configuration, from PipeWire 0.3.65's `minimal.conf`
/// without its real-time module, ALSA devices and the two `hw:0` nodes.
pub const CONFIG: &str = r#"# VizDAW's private test daemon: null devices only.
context.properties = {
    core.daemon = true
    core.name = vizdaw-test
    link.max-buffers = 16
    settings.check-quantum = true
    settings.check-rate = true
    support.dbus = false
    default.clock.rate = 48000
    default.clock.allowed-rates = [ 44100 48000 ]
    default.clock.min-quantum = 32
    default.clock.max-quantum = 2048
}
context.spa-libs = {
    audio.convert.* = audioconvert/libspa-audioconvert
    support.* = support/libspa-support
}
context.modules = [
    { name = libpipewire-module-protocol-native }
    { name = libpipewire-module-metadata }
    { name = libpipewire-module-spa-node-factory }
    { name = libpipewire-module-client-node }
    # Without it no client gets permissions; no `access.socket`: there is
    # no session manager to grant them.
    { name = libpipewire-module-access args = { } }
    { name = libpipewire-module-adapter }
    { name = libpipewire-module-link-factory }
]
context.objects = [
    { factory = metadata args = { metadata.name = default } }
    { factory = spa-node-factory
        args = {
            factory.name = support.node.driver
            node.name = Dummy-Driver
            node.group = pipewire.dummy
            priority.driver = 20000
        }
    }
    { factory = spa-node-factory
        args = {
            factory.name = support.node.driver
            node.name = Freewheel-Driver
            priority.driver = 19000
            node.group = pipewire.freewheel
            node.freewheel = true
        }
    }
    { factory = adapter
        args = {
            factory.name = support.null-audio-sink
            node.name = vizdaw.test.duplex
            node.description = "VizDAW Test Duplex"
            media.class = Audio/Duplex
            audio.position = [ FL FR ]
            priority.session = 2000
            adapter.auto-port-config = { mode = dsp monitor = true position = preserve }
        }
    }
    { factory = adapter
        args = {
            factory.name = support.null-audio-sink
            node.name = vizdaw.test.sink
            node.description = "VizDAW Test Sink"
            media.class = Audio/Sink
            audio.position = [ FL FR ]
            priority.session = 1000
            adapter.auto-port-config = { mode = dsp monitor = true position = preserve }
        }
    }
]
"#;

/// The Duplex test device's `node.name`.
pub const DUPLEX: &str = "vizdaw.test.duplex";
/// The Sink test device's `node.name`.
pub const SINK: &str = "vizdaw.test.sink";

/// The variables of this process that could send it to another daemon or
/// change our node.
const FORBIDDEN: [&str; 6] = [
    "PIPEWIRE_REMOTE",
    "PIPEWIRE_CORE",
    "PIPEWIRE_PROPS",
    "PIPEWIRE_QUANTUM",
    "PIPEWIRE_LATENCY",
    "PIPEWIRE_RATE",
];

/// How long the daemon may take to answer.
const START_LIMIT: Duration = Duration::from_secs(5);

/// The folder of this process's daemons, under the temp folder.
fn folder() -> PathBuf {
    std::env::temp_dir().join(format!("vizdaw-pipewire-{}", std::process::id()))
}

static REMOTE: OnceLock<CString> = OnceLock::new();

/// The private daemon's socket, once a [`Daemon`] was started in this
/// process; then the backend and `hal` connect only there.
pub fn remote() -> Option<&'static CStr> {
    REMOTE.get().map(CString::as_c_str)
}

/// A private PipeWire daemon. Dropping it kills it, waits for it and
/// removes its folder.
#[derive(Debug)]
pub struct Daemon {
    dir: PathBuf,
    child: Option<Child>,
}

impl Daemon {
    /// Starts one, and waits until its core answers with its own name.
    pub fn start() -> Daemon {
        for name in FORBIDDEN {
            assert!(
                std::env::var_os(name).is_none(),
                "{name} is set: the tests won't run where it could reach another daemon"
            );
        }
        let dir = folder();
        assert!(
            dir.starts_with(std::env::temp_dir()) && dir.is_absolute(),
            "the daemon's folder must be under the temp folder: {}",
            dir.display()
        );
        let socket = dir.join(PRIVATE_CORE);
        let remote = REMOTE.get_or_init(|| {
            CString::new(socket.to_str().expect("a path in UTF-8")).expect("a path without NUL")
        });
        assert_eq!(
            remote.to_str().ok(),
            socket.to_str(),
            "one folder per process"
        );
        std::fs::create_dir_all(&dir).expect("the daemon's folder");
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700))
            .expect("the folder is ours");
        std::fs::write(dir.join("vizdaw-test.conf"), CONFIG).expect("the configuration");
        let mut daemon = Daemon { dir, child: None };
        daemon.spawn();
        daemon
    }

    /// Its folder: the socket, the configuration and its log.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// The whole path of its socket.
    pub fn socket(&self) -> PathBuf {
        self.dir.join(PRIVATE_CORE)
    }

    /// `program`, to run against this daemon only.
    pub fn command(&self, program: &str) -> Command {
        let mut cmd = Command::new(program);
        for (name, _) in std::env::vars_os() {
            let name = name.to_string_lossy();
            if ["PIPEWIRE_", "PULSE_", "JACK_"]
                .iter()
                .any(|p| name.starts_with(p))
            {
                cmd.env_remove(&*name);
            }
        }
        cmd.env_remove("DBUS_SESSION_BUS_ADDRESS")
            .env("PIPEWIRE_REMOTE", self.socket())
            .env("PIPEWIRE_RUNTIME_DIR", &self.dir)
            .env("XDG_RUNTIME_DIR", &self.dir)
            .env("XDG_CONFIG_HOME", &self.dir);
        cmd
    }

    fn spawn(&mut self) {
        // What a killed daemon left.
        for name in ["", ".lock", "-manager", "-manager.lock"] {
            let _ = std::fs::remove_file(self.dir.join(format!("{PRIVATE_CORE}{name}")));
        }
        let log = std::fs::File::create(self.dir.join("daemon.log")).expect("the log");
        let child = self
            .command("pipewire")
            .arg("-c")
            .arg(self.dir.join("vizdaw-test.conf"))
            .stdin(Stdio::null())
            .stdout(log.try_clone().expect("the log"))
            .stderr(log)
            .spawn()
            .expect("pipewire, from the pipewire package");
        self.child = Some(child);
        let start = Instant::now();
        loop {
            if self.socket().exists() {
                // The core's name is checked here, before anything is made.
                match Connection::connect(Instant::now() + Duration::from_secs(1)) {
                    Ok(_) => return,
                    Err(e) if start.elapsed() > START_LIMIT => {
                        panic!("the private daemon doesn't answer: {e}\n{}", self.log())
                    }
                    Err(_) => {}
                }
            }
            if let Some(status) = self
                .child
                .as_mut()
                .and_then(|c| c.try_wait().ok())
                .flatten()
            {
                panic!("the private daemon ended: {status}\n{}", self.log());
            }
            assert!(
                start.elapsed() < START_LIMIT,
                "no socket from the private daemon\n{}",
                self.log()
            );
            std::thread::sleep(Duration::from_millis(20));
        }
    }

    /// What it wrote.
    pub fn log(&self) -> String {
        std::fs::read_to_string(self.dir.join("daemon.log")).unwrap_or_default()
    }

    /// Kills it at once, as a crash would, and waits for it.
    pub fn kill(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    /// Kills it if it runs, and starts it again in the same folder.
    pub fn restart(&mut self) {
        self.kill();
        self.spawn();
    }

    /// Adds a stereo null sink of this `node.name`, and waits until it is
    /// there.
    pub fn add_device(&self, name: &str) {
        let props = format!(
            "{{ factory.name = support.null-audio-sink node.name = \"{name}\" \
             node.description = \"{name}\" media.class = Audio/Sink audio.position = [ FL FR ] \
             object.linger = true \
             adapter.auto-port-config = {{ mode = dsp monitor = true position = preserve }} }}"
        );
        self.run("pw-cli", &["create-node", "adapter", &props]);
        self.until(|| self.device_id(name).is_some(), "the new device");
    }

    /// Removes the device of this `node.name`, and waits until it is gone.
    pub fn remove_device(&self, name: &str) {
        let id = self.device_id(name).expect("the device to remove");
        self.run("pw-cli", &["destroy", &id.to_string()]);
        self.until(|| self.device_id(name).is_none(), "the device's removal");
    }

    /// The global ID of the device of this `node.name`.
    pub fn device_id(&self, name: &str) -> Option<u32> {
        let conn = Connection::connect(Instant::now() + Duration::from_secs(1)).ok()?;
        let graph = conn.lock().with_state(|s| s.graph.clone());
        let mut all = graph.outputs();
        all.extend(graph.inputs());
        all.into_iter().find(|d| d.uid == name).map(|d| d.id)
    }

    /// Runs `program` against this daemon, and fails with what it said
    /// unless it succeeds within 5 seconds. What it prints goes through a
    /// file: a pipe could fill up and stop it.
    pub fn run(&self, program: &str, args: &[&str]) -> String {
        let (out, err) = (self.dir.join("run.out"), self.dir.join("run.err"));
        let file = |p: &Path| std::fs::File::create(p).expect("a file in the folder");
        let mut child = self
            .command(program)
            .args(args)
            .stdin(Stdio::null())
            .stdout(file(&out))
            .stderr(file(&err))
            .spawn()
            .unwrap_or_else(|e| panic!("{program}: {e}"));
        let start = Instant::now();
        let status = loop {
            if let Some(status) = child.try_wait().expect("the program's state") {
                break status;
            }
            if start.elapsed() > Duration::from_secs(5) {
                let _ = child.kill();
                let _ = child.wait();
                panic!("{program} {args:?} hangs");
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        let read = |p: &Path| std::fs::read_to_string(p).unwrap_or_default();
        let text = read(&out);
        assert!(
            status.success(),
            "{program} {args:?}: {status}\n{text}{}",
            read(&err)
        );
        text
    }

    fn until(&self, done: impl Fn() -> bool, what: &str) {
        let start = Instant::now();
        while !done() {
            assert!(start.elapsed() < Duration::from_secs(3), "no {what}");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Daemon {
    fn drop(&mut self) {
        self.kill();
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
