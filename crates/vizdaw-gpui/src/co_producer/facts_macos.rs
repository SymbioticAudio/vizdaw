//! The facts `ClientIdentity::decide` reads about real processes (Swift
//! `S/DarwinClientFacts.swift`; plan 8b Ruling 11): Security for the code
//! signature (found by audit token for the socket's peer, by pid for its
//! parents), then `proc_pidpath`, `proc_pidinfo(PROC_PIDTBSDINFO)` and
//! `sysctl(KERN_PROCARGS2)`. Nothing here trusts what a process says about
//! itself; anything that cannot be read is absent, which `decide` treats
//! as not verified.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::ptr::{self, NonNull};

use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFRetained, CFString, CFType, CFURL,
};
use objc2_security::{
    SecCSFlags, SecCode, SecCodeSignatureFlags, SecStaticCode, errSecSuccess,
    kSecCSRequirementInformation, kSecCSSigningInformation, kSecCodeInfoEntitlementsDict,
    kSecCodeInfoFlags, kSecCodeInfoIdentifier, kSecCodeInfoTeamIdentifier, kSecCodeInfoUnique,
    kSecGuestAttributeAudit, kSecGuestAttributePid,
};
use vizdaw_app::co_producer::{ClientFacts, CodeFacts, parse_proc_args};

use super::live::server_path;

/// The entitlement that lets a debugger attach.
const GET_TASK_ALLOW: &str = "com.apple.security.get-task-allow";
/// The largest `Info.plist` read for an app's name.
const MAX_INFO_PLIST: u64 = 1 << 20;

/// The platform's facts on macOS.
#[derive(Debug, Default, Clone, Copy)]
pub struct DarwinClientFacts;

impl ClientFacts for DarwinClientFacts {
    fn peer(&self, audit_token: &[u32]) -> Option<CodeFacts> {
        if audit_token.len() != 8 {
            return None;
        }
        let bytes: Vec<u8> = audit_token.iter().flat_map(|w| w.to_ne_bytes()).collect();
        let token = CFData::from_bytes(&bytes);
        // SAFETY: the Security constant lives for the process.
        let key = unsafe { kSecGuestAttributeAudit };
        let code = guest(key, &token)?;
        facts(audit_token[5] as i32, &code)
    }

    fn process(&self, pid: i32) -> Option<CodeFacts> {
        if pid <= 0 {
            return None;
        }
        let number = CFNumber::new_i32(pid);
        // SAFETY: the Security constant lives for the process.
        let key = unsafe { kSecGuestAttributePid };
        let code = guest(key, &number)?;
        facts(pid, &code)
    }

    /// The cdhash of the `vizdaw-mcp` beside VizDAW's own executable, when
    /// its signature checks out.
    fn bundled_mcp_hash(&self) -> Option<Vec<u8>> {
        let url = CFURL::from_file_path(server_path())?;
        let mut code: *const SecStaticCode = ptr::null();
        // SAFETY: `url` is a valid CFURL and `code` a valid out-pointer.
        let status = unsafe {
            SecStaticCode::create_with_path(&url, SecCSFlags(0), NonNull::from(&mut code))
        };
        let code = NonNull::new(code.cast_mut())?;
        // SAFETY: a "Create" call's result is ours to release, once.
        let code = unsafe { CFRetained::from_raw(code) };
        if status != errSecSuccess {
            return None;
        }
        // SAFETY: `code` is a valid static code; no requirement.
        if unsafe { code.check_validity(SecCSFlags(0), None) } != errSecSuccess {
            return None;
        }
        signing(&code).cdhash
    }

    /// The `.app`'s display name, else its name, from its `Info.plist`.
    fn bundle_name(&self, app: &Path) -> Option<String> {
        let plist = read_info_plist(app)?;
        let get = |k| platform_macos::plist::string_value(&plist, k);
        get("CFBundleDisplayName")
            .or_else(|| get("CFBundleName"))
            .filter(|n| !n.is_empty())
    }
}

/// The code of the guest process `key` names with `value`.
fn guest(key: &CFString, value: &CFType) -> Option<CFRetained<SecCode>> {
    let attributes = CFDictionary::<CFString, CFType>::from_slices(&[key], &[value]);
    let mut code: *mut SecCode = ptr::null_mut();
    // SAFETY: `attributes` is a valid dictionary of CF keys and values and
    // `code` a valid out-pointer; no host means the system's.
    let status = unsafe {
        SecCode::copy_guest_with_attributes(
            None,
            Some(attributes.as_opaque()),
            SecCSFlags(0),
            NonNull::from(&mut code),
        )
    };
    let code = NonNull::new(code)?;
    // SAFETY: a "Copy" call's result is ours to release, once.
    let code = unsafe { CFRetained::from_raw(code) };
    (status == errSecSuccess).then_some(code)
}

/// What a signature says: the team, identifier, cdhash, flags and
/// whether a debugger may attach.
#[derive(Default)]
struct Signing {
    team: Option<String>,
    identifier: Option<String>,
    cdhash: Option<Vec<u8>>,
    flags: u32,
    get_task_allow: bool,
}

/// `code`'s signing information.
fn signing(code: &SecStaticCode) -> Signing {
    let mut info: *const CFDictionary = ptr::null();
    let flags = SecCSFlags(kSecCSSigningInformation | kSecCSRequirementInformation);
    // SAFETY: `code` is a valid static code and `info` a valid out-pointer.
    let status =
        unsafe { SecCode::copy_signing_information(code, flags, NonNull::from(&mut info)) };
    let Some(info) = NonNull::new(info.cast_mut()) else {
        return Signing::default();
    };
    // SAFETY: a "Copy" call's result is ours to release, once.
    let info = unsafe { CFRetained::from_raw(info) };
    if status != errSecSuccess {
        return Signing::default();
    }
    // SAFETY: the signing dictionary is keyed by CFStrings; every value is
    // read as a `CFType` and checked with `downcast_ref` before use.
    let info = unsafe { info.cast_unchecked::<CFString, CFType>() };
    let string = |k: &CFString| {
        info.get(k)
            .and_then(|v| v.downcast_ref::<CFString>().map(ToString::to_string))
    };
    // SAFETY (each constant below): the Security constants live for the
    // process.
    let team = string(unsafe { kSecCodeInfoTeamIdentifier }).filter(|t| !t.is_empty());
    let identifier = string(unsafe { kSecCodeInfoIdentifier });
    let cdhash = info
        .get(unsafe { kSecCodeInfoUnique })
        .and_then(|v| v.downcast_ref::<CFData>().map(CFData::to_vec));
    let flags = info
        .get(unsafe { kSecCodeInfoFlags })
        .and_then(|v| v.downcast_ref::<CFNumber>().and_then(CFNumber::as_i64))
        .map_or(0, |f| f as u32);
    let get_task_allow = info
        .get(unsafe { kSecCodeInfoEntitlementsDict })
        .and_then(|v| {
            let e = v.downcast_ref::<CFDictionary>()?;
            // SAFETY: entitlements are keyed by CFStrings; the value is
            // checked with `downcast_ref`.
            let e = unsafe { e.cast_unchecked::<CFString, CFType>() };
            let allow = e.get(&CFString::from_str(GET_TASK_ALLOW))?;
            allow.downcast_ref::<CFBoolean>().map(CFBoolean::as_bool)
        })
        .unwrap_or(false);
    Signing {
        team,
        identifier,
        cdhash,
        flags,
        get_task_allow,
    }
}

/// `code`'s signature, and process `pid`'s facts (read with the code in
/// hand, so the process cannot have been replaced before it).
fn facts(pid: i32, code: &SecCode) -> Option<CodeFacts> {
    let bsd = bsd_info(pid)?;
    // SAFETY: `code` is a valid code object; no requirement.
    let valid = unsafe { code.check_validity(SecCSFlags(0), None) } == errSecSuccess;
    let mut static_code: *const SecStaticCode = ptr::null();
    // SAFETY: `code` is valid and `static_code` a valid out-pointer.
    let status = unsafe { code.copy_static_code(SecCSFlags(0), NonNull::from(&mut static_code)) };
    let info = match NonNull::new(static_code.cast_mut()) {
        Some(sc) => {
            // SAFETY: a "Copy" call's result is ours to release, once.
            let sc = unsafe { CFRetained::from_raw(sc) };
            if status == errSecSuccess {
                signing(&sc)
            } else {
                Signing::default()
            }
        }
        None => Signing::default(),
    };
    let path = pid_path(pid);
    Some(CodeFacts {
        pid,
        parent: bsd.pbi_ppid as i32,
        started: bsd
            .pbi_start_tvsec
            .wrapping_mul(1_000_000)
            .wrapping_add(bsd.pbi_start_tvusec),
        valid,
        team: info.team,
        identifier: info.identifier,
        cdhash: info.cdhash,
        hardened: info.flags & SecCodeSignatureFlags::Runtime.0 != 0,
        get_task_allow: info.get_task_allow,
        app_bundle: path.as_deref().and_then(app_bundle),
        path,
        launch: launch(pid),
    })
}

fn bsd_info(pid: i32) -> Option<libc::proc_bsdinfo> {
    // SAFETY: `proc_bsdinfo` is plain old data; all zeroes is valid.
    let mut info: libc::proc_bsdinfo = unsafe { std::mem::zeroed() };
    let size = std::mem::size_of::<libc::proc_bsdinfo>() as i32;
    // SAFETY: `info` is a writable buffer of `size` bytes for the call.
    let n = unsafe {
        libc::proc_pidinfo(
            pid,
            libc::PROC_PIDTBSDINFO,
            0,
            (&raw mut info).cast::<c_void>(),
            size,
        )
    };
    (n == size).then_some(info)
}

fn pid_path(pid: i32) -> Option<String> {
    let mut buffer = vec![0u8; libc::PROC_PIDPATHINFO_MAXSIZE as usize];
    // SAFETY: `buffer` is writable for its whole length.
    let n = unsafe { libc::proc_pidpath(pid, buffer.as_mut_ptr().cast(), buffer.len() as u32) };
    if n <= 0 {
        return None;
    }
    buffer.truncate(n as usize);
    Some(String::from_utf8_lossy(&buffer).into_owned())
}

/// The `.app` whose main executable is at `path`, else None: the path is
/// `<x>.app/Contents/MacOS/<exe>` and the bundle's `CFBundleExecutable`
/// names that very file.
fn app_bundle(path: &str) -> Option<PathBuf> {
    let exe = Path::new(path);
    let mac_os = exe.parent()?;
    let contents = mac_os.parent()?;
    let app = contents.parent()?;
    let is_app = app
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("app"));
    if mac_os.file_name()? != "MacOS" || contents.file_name()? != "Contents" || !is_app {
        return None;
    }
    let plist = read_info_plist(app)?;
    let main = platform_macos::plist::string_value(&plist, "CFBundleExecutable")?;
    let main = std::fs::canonicalize(mac_os.join(main)).ok()?;
    (main == std::fs::canonicalize(exe).ok()?).then(|| app.to_path_buf())
}

fn read_info_plist(app: &Path) -> Option<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(app.join("Contents").join("Info.plist")).ok()?;
    let mut bytes = Vec::new();
    file.take(MAX_INFO_PLIST).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// The arguments and environment (`KERN_PROCARGS2`); empty when they
/// cannot be read.
fn launch(pid: i32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
    let mut size: usize = 0;
    // SAFETY: `mib` holds 3 names; a null buffer asks only for the size,
    // written to `size`.
    let r = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            ptr::null_mut(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if r != 0 || size <= 4 {
        return Vec::new();
    }
    let mut buffer = vec![0u8; size];
    // SAFETY: `buffer` is writable for `size` bytes, and `size` says so.
    let r = unsafe {
        libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buffer.as_mut_ptr().cast(),
            &mut size,
            ptr::null_mut(),
            0,
        )
    };
    if r != 0 || size <= 4 {
        return Vec::new();
    }
    buffer.truncate(size);
    parse_proc_args(&buffer)
}
