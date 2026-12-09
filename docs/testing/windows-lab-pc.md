# The Windows lab PC

The lab PC (host name **ShedWin**, Windows 11, on the home LAN at the lab
PC's LAN address (to confirm)) repeats the `windows-latest` CI job by hand, so
a Windows failure can be debugged at a prompt.

- **It is never a CI runner.** CI runs on GitHub's hosted `windows-latest`
  only. Don't install a runner service on it.
- **For hand debugging only.** The controller connects over SSH, builds,
  runs the commands below and reads the output.
- **Never change its audio or MIDI settings** (devices, drivers, sample rate,
  default devices). Step 1 opens no audio or MIDI device; the tests run
  offline.
- **The owner runs anything that needs admin rights.** The controller works
  as a standard user and asks the owner for anything else.

## One-time setup (the owner, as admin)

Run these in an elevated PowerShell (Run as administrator).

1. **The C++ build tools.** Install the Visual Studio Build Tools with the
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
