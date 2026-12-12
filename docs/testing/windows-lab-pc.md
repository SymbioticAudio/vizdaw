# The Windows lab PC

The lab PC (host name **ShedWin**, Windows 11, on the home LAN at the lab
PC's LAN address (to confirm)) repeats the `windows-latest` CI job by hand, so
a Windows failure can be debugged at a prompt.

- **It is never a CI runner.** CI runs on GitHub's hosted `windows-latest`
  only. Don't install a runner service on it.
- **For hand debugging only.** The controller connects over SSH, builds,
  runs the commands below and reads the output.
- **Never change its audio or MIDI settings** (devices, drivers, sample rate,
  default devices, privacy switches). Step 1 opens no audio or MIDI device;
  from step 2 some tests and the app do, in shared mode, and change no
  setting (see "Step 2: the app" below).
- **The owner runs anything that needs admin rights.** The controller works
  as a standard user and asks the owner for anything else.

## One-time setup (the owner, as admin)

Run these in an elevated PowerShell (Run as administrator).

1. **The C++ build tools.** Install the C++ build tools with the
   workload `Microsoft.VisualStudio.Workload.VCTools` (the MSVC compiler,
   linker and Windows SDK that `x86_64-pc-windows-msvc` needs). From the
   Build Tools installer, `vs_BuildTools.exe`:

   ```powershell
   .\vs_BuildTools.exe --quiet --wait --norestart --add Microsoft.VisualStudio.Workload.VCTools --includeRecommended
   ```

   Or tick "Desktop development with C++" in the installer's window.
2. **Git**, with Git Bash (`bash.exe`): CI's steps run under `shell: bash`,
   and the commands below do too. The installer's line-ending choice doesn't
   matter: the repository's `.gitattributes` sets the line endings.
3. **Long paths** (cargo's build folders nest deeply):

   ```powershell
   New-ItemProperty -Path 'HKLM:\SYSTEM\CurrentControlSet\Control\FileSystem' -Name LongPathsEnabled -Value 1 -PropertyType DWORD -Force
   git config --system core.longpaths true
   ```
4. **Developer Mode** (Settings, System, For developers, Developer Mode on).
   It lets a standard user make symbolic links, which the link tests need
   (without it, `test_symlink` answers false and those tests skip their link
   cases).
5. **OpenSSH Server**:

   ```powershell
   Add-WindowsCapability -Online -Name OpenSSH.Server~~~~0.0.1.0
   Set-Service -Name sshd -StartupType Automatic
   Start-Service sshd
   ```

   The capability adds a firewall rule for port 22 on private networks. Put
   the controller's public key in the build account's
   `%USERPROFILE%\.ssh\authorized_keys` (a standard account; an admin
   account reads `C:\ProgramData\ssh\administrators_authorized_keys`
   instead). Password logins can then be turned off in
   `C:\ProgramData\ssh\sshd_config` (`PasswordAuthentication no`, then
   `Restart-Service sshd`).
6. **The Rust toolchain**, as the build account (not admin): install
   `rustup` (`rustup-init.exe`, default host `x86_64-pc-windows-msvc`), then

   ```powershell
   rustup toolchain install stable --component clippy,rustfmt
   rustup target add x86_64-pc-windows-msvc
   ```

   CI uses the current stable; the workspace's MSRV is 1.86.
7. **A build folder** on the PC's own drive, owned by the build account, for
   example `C:\vizdaw-build`. Not a network share or a synced folder (cloud
   placeholders and remote files behave differently in the file-safety
   tests).

Tell the controller the account name and the address once it works; the
controller adds a `Host shedwin` entry to its own `~/.ssh/config`.

## Where builds go

- One clone per slice under the build folder, for example
  `C:\vizdaw-build\vizdaw`, with its `target` folder inside it.
- The drive is small. **Clear the build between slices**: `cargo clean`
  in the clone, or delete its `target` folder. Check the free space first
  (`Get-PSDrive C`).

## Running the CI commands over SSH

The default SSH shell is `cmd.exe`, so each command goes through Git Bash.
From the controller's machine:

```bash
ssh shedwin '"C:\Program Files\Git\bin\bash.exe" -lc "cd /c/vizdaw-build/vizdaw && git fetch origin && git checkout --detach <commit>"'
```

Then the windows job's steps, exactly as `.github/workflows/ci.yml` runs them
(read them there: they change):

```bash
ssh shedwin '"C:\Program Files\Git\bin\bash.exe" -lc "cd /c/vizdaw-build/vizdaw && \
  cargo test --workspace --no-fail-fast --exclude platform-macos --exclude platform-linux --exclude vizdaw-gpui --exclude vizdaw-scan --exclude uniffi-bindgen"'
```

- One test: `cargo test -p <crate> --test <file> -- <name> --exact --nocapture`.
- Clippy: the "Clippy the in-scope crates" step, with the same `-p` list and
  `-- -D warnings`.
- A long run can outlive the SSH session: run it under `nohup … > run.log 2>&1 &`
  in Git Bash and read `run.log`.

## Private folders

On Windows VizDAW keeps per-user data in `%LOCALAPPDATA%\VizDAW` (the plug-in
catalog, recovery, stand-in media, the control folder with the Co-Producer
socket) and `%APPDATA%\VizDAW` (preferences, the Co-Producer support folder),
and uses the Music folder for new songs. Three variables move them:

- `VIZDAW_LOCAL_APP_DATA` for `%LOCALAPPDATA%` (it also moves the user CLAP
  folder);
- `VIZDAW_ROAMING_APP_DATA` for `%APPDATA%`;
- `VIZDAW_MUSIC` for the Music folder.

The tests set these themselves where they need private folders, so a plain
`cargo test` doesn't touch the account's real folders. When running
`vizdaw-play`, `vizdaw-mcp` or `vizctl` by hand, point all three at a scratch
folder in the build folder, for example:

```bash
export VIZDAW_LOCAL_APP_DATA=/c/vizdaw-build/scratch/local \
  VIZDAW_ROAMING_APP_DATA=/c/vizdaw-build/scratch/roaming \
  VIZDAW_MUSIC=/c/vizdaw-build/scratch/music
```

The control folder and the Co-Producer folders must be private to the
build account: a protected ACL with one entry, the account itself. VizDAW
makes them so, and refuses a folder that others can open, so don't add other
users or groups to them by hand.

Some tests leave small folders in `%TEMP%` (`vizdaw-test-local-<pid>`, plug-in
DLL copies); delete them when clearing the build. What is skipped on Windows,
and why, is in `docs/windows-gaps.md`.

## Step 2: the app

From step 2 the PC also runs the app itself, with its real sound device
and MIDI ports. The CI job `windows-latest` builds the download; the PC
runs it and the lab-only tests, and the owner does the by-hand checks in
`docs/testing/manual-checks.md` ("Windows (lab PC)").

### Getting the download

On the Mac, download the CI artifact of the pull request's run, then copy it
to the PC's build folder:

```bash
env -u GITHUB_TOKEN gh run download <run> -n vizdaw-windows-x64 -D /some/scratch/folder
scp -r /some/scratch/folder/VizDAW shedwin:/c/vizdaw-build/download/
```

(`shedwin:` is the controller's `~/.ssh/config` entry; the artifact holds one
folder, `VizDAW\`.) Run the program **from the build folder, never from a
synced folder** (a cloud-synced or network folder makes file-safety checks
behave differently). The folder is the whole download: `VizDAW.exe`,
`vizdaw-scan.exe`, `vizdaw-mcp.exe`, `vizctl.exe`, `vizdaw-play.exe`,
`sounds\`, `licences\` and `README.txt`. Delete it with the build between
slices. The download is unsigned; Windows may warn the first time.

When running a program by hand, point the three private-folder variables at a
scratch folder (see "Private folders" above) unless the check says to use
the account's real folders. A check that needs the real `%APPDATA%\VizDAW`
and `%LOCALAPPDATA%\VizDAW` (the one-run "where it keeps things" look) says
so.

### The lab-only tests

Each opens the default sound device or the MIDI ports **in shared mode and
changes no setting**. Run them in the clone, as in "Running the CI commands
over SSH".

| Command | What it needs | Notes |
|---|---|---|
| `VIZDAW_LIVE_WASAPI=1 cargo test -p platform-windows --test wasapi_live -- --nocapture` | the default output device (a speaker or headphones); sound plays for a moment | Skips itself without the variable. Two tests: `the_default_device_plays_and_gives_the_renderer_back` and `a_44100_stream_on_any_device_converts`. Look for XRUN lines in the output. |
| `cargo test -p core-ffi --test plugins -- --ignored the_live_engine_uses_the_default_worker_count` | the default output device | The only test ignored with the reason "needs an audio output device; the lab PC runs it with --ignored" (`core-ffi/tests/plugins.rs`). Found with `grep -rn 'lab PC runs it' crates`. |
| `cargo test -p platform-windows --test winmm_hosted` | optional: any MIDI device | Runs everywhere. With a device it also opens a destination (`a_destination_opens_and_closes_when_there_is_one`). |
| `cargo test -p core-ffi --lib a_windows_live_host` | the default output device | Runs on hosted CI as "no device says why"; here it opens the real device. |

If a test names something that is not on this list as ignored for the lab PC,
add it here by name.

### Real port names

The surfaces' port matching (a keyboard's "DAW" port, the main port) is by
words in the port name, and Windows reports its own names (cut to 31 units,
and a second identical device as `2- <name>`). Read the real ones:

```bash
VizDAW/vizdaw-play.exe --list /c/vizdaw-build/clone/fixtures/demo.vizdaw
```

Paste the lines under `MIDI destinations:` and `MIDI sources:` here, one row
each (names Windows reports at run time may be pasted as printed), with a
generic description of the device in the second column ("a USB MIDI
keyboard", "the controller keyboard's DAW port").

| Kind | What the device is (generic) | Printed by `--list` |
|---|---|---|
| source | (to fill in on the PC) | |
| destination | (to fill in on the PC) | |

### What each check needs plugged in

The owner picks which checks move to the lab PC. Row numbers are those of
"Windows (lab PC)" in `docs/testing/manual-checks.md`.

| Check | Needs |
|---|---|
| W1 | headphones in the onboard jack, with the speakers as the default device |
| W2 | a USB audio interface or headset that can be unplugged and plugged in |
| W3 | the PC's own default device (any); a 44.1 kHz song |
| W4 | a microphone, and the privacy switch for microphones as it already is |
| W5 | a USB MIDI keyboard |
| W6 | a USB MIDI device (a keyboard) to plug in while the app is open, and to unplug and plug back in |
| W7 | the controller keyboard with a DAW port (or another control surface) on its real ports |
| W8 | the default output device; the `sounds\` folder beside the program (the only end-to-end proof of the SoundFont lookup; CI reads no SoundFont) |
| W9 | an external MIDI destination (a hardware synth or a MIDI interface with a synth on it) |
| W10 | nothing |
| W11 (icon, message box) | a build made with `VIZDAW_WINDOWS_ICON` set to an `.ico` file for the icon half; nothing for the message box (a missing folder) |
| W12 (open the device from the window) | the default output device; the window open on the desktop |
| W13 (editor on top) | a plug-in editor: plug-in A, B, C or D, or the test plug-in |
| W14 (resizable editor) | as W13 |
| W15 to W41 (copies of L and M checks) | what the check it copies needs: a plug-in of each kind for the editor checks; an audio interface, a MIDI keyboard and a second display for the device checks |

### The extra checks carried from the build tasks

Each is also a W row (what the owner can see) except where it is a test.

1. **The icon and the message box.** Build with `VIZDAW_WINDOWS_ICON`
   pointing at an `.ico` file of the owner's (never put one in the
   repository): `cargo build --release -p vizdaw-gpui` with the variable
   set. The icon shows on the window's title bar and the taskbar. The CI
   download has none and shows Windows' default. Separately, point
   `VIZDAW_LOCAL_APP_DATA` at a folder that does not exist and start the app:
   it names the missing folder in a Windows message box and exits (a scripted
   start waits on that box). (W11.)
2. **Opening the device from the window.** Start the app and open the default
   output device from the window itself (Settings, Audio, pick the default
   device, then play). It plays. Watch Faults (the warning mark in the
   transport bar) for **one** XRUN at the start of the stream, and for none
   after. This checks the COM apartment: GPUI's thread is an STA, and the
   stream is made in the MTA. (W12.)
3. **`wasapi_live`**: in the table above.
4. **MIDI unplugged and plugged back in while open**: W6. A destination that
   is unplugged and plugged in is not reopened until MIDI restarts (see
   `docs/windows-gaps.md`); write down what happens.
5. **The lab-only tests**: the table above, by name.
6. **A plug-in editor on screen** (W13, W14). It shows above the app's own
   content (the app draws through DirectComposition; the editor is a child
   window that must not hide behind it). Resizing it, and toggling its
   resizable frame, leaves the app window's own frame as it was.

### Rules for these checks

- Never change the PC's audio or MIDI settings (devices, defaults, rates,
  drivers) or its privacy switches (the microphone consent store under
  `HKCU\Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore\microphone`
  is read, never written). A check that would need that is the owner's to run
  by hand, or is skipped. W4 is run with the switch as it is.
- The tests and the app open the default device in shared mode only. They do
  not use exclusive mode and do not change the device's sample rate.
- This file has no IP address and no user name.
