//! The Windows arms: handles that never follow a final reparse point, and
//! protected access lists that name only the current user.
//!
//! Every path handed to Win32 is made absolute and verbatim (`\\?\`), so
//! paths longer than 260 characters work.

use std::ffi::c_void;
use std::fs::{self, File};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::FileExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
use std::path::{Component, Path, Prefix};
use std::ptr;

use windows_sys::Win32::Foundation::{
    ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GENERIC_READ, GENERIC_WRITE, HANDLE, HLOCAL,
    INVALID_HANDLE_VALUE, LocalFree,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetSecurityInfo, NO_MULTIPLE_TRUSTEE,
    SE_FILE_OBJECT, SetEntriesInAclW, SetSecurityInfo, TRUSTEE_IS_SID, TRUSTEE_IS_USER, TRUSTEE_W,
};
use windows_sys::Win32::Security::{
    ACCESS_ALLOWED_ACE, ACE_FLAGS, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
    CopySid, DACL_SECURITY_INFORMATION, EqualSid, GetAce, GetAclInformation, GetLengthSid,
    GetSecurityDescriptorControl, GetTokenInformation, InitializeSecurityDescriptor,
    NO_INHERITANCE, OBJECT_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION,
    PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, PSID, SE_DACL_PROTECTED,
    SECURITY_ATTRIBUTES, SECURITY_DESCRIPTOR, SUB_CONTAINERS_AND_OBJECTS_INHERIT,
    SetSecurityDescriptorControl, SetSecurityDescriptorDacl, SetSecurityDescriptorOwner,
    TOKEN_INFORMATION_CLASS, TOKEN_OWNER, TOKEN_QUERY, TOKEN_USER, TokenOwner, TokenUser,
};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, CREATE_NEW, CreateDirectoryW, CreateFileW, FILE_ALL_ACCESS,
    FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_TAG_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_ID_INFO, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_TYPE_DISK, FileAttributeTagInfo, FileIdInfo, GetFileInformationByHandle,
    GetFileInformationByHandleEx, GetFileType, OPEN_EXISTING, READ_CONTROL, WRITE_DAC, WRITE_OWNER,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
use windows_sys::core::{BOOL, PWSTR};

use crate::{FileId, PrivateError, UserId};

/// `SECURITY_DESCRIPTOR_REVISION`.
const SD_REVISION: u32 = 1;
/// `ACCESS_ALLOWED_ACE_TYPE` and `ACCESS_DENIED_ACE_TYPE`: the only entry
/// kinds a private folder may hold (both carry a plain SID).
const ACE_ALLOWED: u8 = 0;
const ACE_DENIED: u8 = 1;
/// `ERROR_INVALID_PARAMETER` and `ERROR_NOT_SUPPORTED`: the file system
/// does not offer `FileIdInfo`.
const ERROR_INVALID_PARAMETER: i32 = 87;
const ERROR_NOT_SUPPORTED: i32 = 50;

fn not_regular() -> io::Error {
    io::Error::other("it is not a regular file")
}

fn check(ok: BOOL) -> io::Result<()> {
    if ok == 0 {
        Err(io::Error::last_os_error())
    } else {
        Ok(())
    }
}

fn win32(code: u32) -> io::Result<()> {
    if code == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(io::Error::from_raw_os_error(code as i32))
    }
}

/// `path` as an absolute, verbatim (`\\?\`), NUL-terminated wide string.
fn verbatim(path: &Path) -> io::Result<Vec<u16>> {
    let abs = std::path::absolute(path)?;
    let wide: Vec<u16> = abs.as_os_str().encode_wide().collect();
    if wide.contains(&0) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the path holds a NUL character",
        ));
    }
    let prefixed = |head: &str, rest: &[u16]| -> Vec<u16> {
        head.encode_utf16().chain(rest.iter().copied()).collect()
    };
    let mut out = match abs.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::Disk(_) => prefixed(r"\\?\", &wide),
            // `\\server\share\…` becomes `\\?\UNC\server\share\…`.
            Prefix::UNC(..) => prefixed(r"\\?\UNC\", &wide[2..]),
            Prefix::Verbatim(_)
            | Prefix::VerbatimUNC(..)
            | Prefix::VerbatimDisk(_)
            | Prefix::DeviceNS(_) => wide,
        },
        _ => wide,
    };
    out.push(0);
    Ok(out)
}

const SHARE_ALL: u32 = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;

/// Opens an existing `path` with `access` and `flags`.
fn open_handle(path: &Path, access: u32, flags: u32) -> io::Result<OwnedHandle> {
    let w = verbatim(path)?;
    // SAFETY: `w` is a NUL-terminated wide string that outlives the call;
    // no security attributes or template are passed.
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            access,
            SHARE_ALL,
            ptr::null(),
            OPEN_EXISTING,
            flags,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `h` is a valid handle that nothing else owns.
    Ok(unsafe { OwnedHandle::from_raw_handle(h) })
}

fn raw(file: &File) -> HANDLE {
    file.as_raw_handle()
}

/// `IsReparseTagNameSurrogate`: the reparse point names another file or
/// folder (a symbolic link, junction or mount point). Only these count as
/// links, which is what `O_NOFOLLOW` refuses on Unix.
const REPARSE_TAG_NAME_SURROGATE: u32 = 0x2000_0000;

/// The open `file`'s attributes and, when it is a reparse point, whether
/// that reparse point is a link (a name surrogate).
fn attributes(file: &File) -> io::Result<(u32, bool)> {
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: `info` is a `FILE_ATTRIBUTE_TAG_INFO` of the size passed.
    check(unsafe {
        GetFileInformationByHandleEx(
            raw(file),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast::<c_void>(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    })?;
    let link = info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && info.ReparseTag & REPARSE_TAG_NAME_SURROGATE != 0;
    Ok((info.FileAttributes, link))
}

fn is_dir(attrs: u32) -> bool {
    attrs & FILE_ATTRIBUTE_DIRECTORY != 0
}

/// A disk file that is not a folder.
fn disk_file(file: &File, attrs: u32) -> bool {
    // SAFETY: the handle is open for the duration of the call.
    let disk = unsafe { GetFileType(raw(file)) } == FILE_TYPE_DISK;
    disk && !is_dir(attrs)
}

/// Links (name surrogates) are refused, as `O_NOFOLLOW` refuses them on
/// Unix. Any other reparse point (a cloud-sync placeholder, a
/// deduplicated file) is a regular file whose data a file-system filter
/// supplies: the path is opened again normally, so the filter can, and
/// that handle must be the same file as the first one.
pub(crate) fn open_regular(path: &Path) -> io::Result<File> {
    let file = match open_handle(path, GENERIC_READ, FILE_FLAG_OPEN_REPARSE_POINT) {
        Ok(h) => File::from(h),
        Err(e) => {
            // Without backup semantics a folder (or a folder link) does
            // not open; name it the way the Unix arm does.
            if fs::symlink_metadata(path).is_ok_and(|m| !m.is_file()) {
                return Err(not_regular());
            }
            return Err(e);
        }
    };
    let (attrs, link) = attributes(&file)?;
    if link || !disk_file(&file, attrs) {
        return Err(not_regular());
    }
    if attrs & FILE_ATTRIBUTE_REPARSE_POINT == 0 {
        return Ok(file);
    }
    let again = File::from(open_handle(path, GENERIC_READ, 0)?);
    let (attrs, _) = attributes(&again)?;
    if !disk_file(&again, attrs) || file_id(&again)? != file_id(&file)? {
        return Err(not_regular());
    }
    Ok(again)
}

pub(crate) fn read_exact_at(file: &File, mut buf: &mut [u8], mut offset: u64) -> io::Result<()> {
    while !buf.is_empty() {
        match file.seek_read(buf, offset) {
            Ok(0) => {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "failed to fill whole buffer",
                ));
            }
            Ok(n) => {
                buf = &mut buf[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

pub(crate) fn link_count(file: &File) -> io::Result<u64> {
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `info` is a `BY_HANDLE_FILE_INFORMATION`, written by the call.
    check(unsafe { GetFileInformationByHandle(raw(file), &mut info) })?;
    Ok(u64::from(info.nNumberOfLinks))
}

pub(crate) fn file_id(file: &File) -> io::Result<FileId> {
    let mut info = FILE_ID_INFO::default();
    // SAFETY: `info` is a `FILE_ID_INFO` of the size passed.
    let ok = unsafe {
        GetFileInformationByHandleEx(
            raw(file),
            FileIdInfo,
            (&mut info as *mut FILE_ID_INFO).cast::<c_void>(),
            size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if ok != 0 {
        return Ok(FileId(
            info.VolumeSerialNumber,
            u128::from_le_bytes(info.FileId.Identifier),
        ));
    }
    let e = io::Error::last_os_error();
    if !matches!(
        e.raw_os_error(),
        Some(ERROR_INVALID_PARAMETER | ERROR_NOT_SUPPORTED)
    ) {
        return Err(e);
    }
    // A file system without 128-bit ids (FAT, exFAT): the 32-bit serial
    // and the 64-bit file index.
    let mut info = BY_HANDLE_FILE_INFORMATION::default();
    // SAFETY: `info` is a `BY_HANDLE_FILE_INFORMATION`.
    check(unsafe { GetFileInformationByHandle(raw(file), &mut info) })?;
    let index = (u64::from(info.nFileIndexHigh) << 32) | u64::from(info.nFileIndexLow);
    Ok(FileId(
        u64::from(info.dwVolumeSerialNumber),
        u128::from(index),
    ))
}

/// Memory Win32 handed out with `LocalAlloc`; freed with `LocalFree`.
struct Local(*mut c_void);

impl Drop for Local {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: the pointer came from a Win32 call that allocates
            // with `LocalAlloc`, and is freed once.
            unsafe { LocalFree(self.0 as HLOCAL) };
        }
    }
}

/// A copy of a SID, in a 4-byte-aligned buffer.
struct Sid(Vec<u32>);

impl Sid {
    fn ptr(&self) -> PSID {
        self.0.as_ptr() as PSID
    }
}

/// The process token's user SID (`TokenUser`).
fn current_sid() -> io::Result<Sid> {
    // SAFETY: a `TOKEN_USER` buffer starts with its `SID_AND_ATTRIBUTES`.
    token_sid(TokenUser, |buf| unsafe {
        (*buf.cast::<TOKEN_USER>()).User.Sid
    })
}

/// The process token's default owner for new objects (`TokenOwner`). In
/// an elevated administrator's process this is the Administrators group,
/// not the user.
fn default_owner_sid() -> io::Result<Sid> {
    // SAFETY: a `TOKEN_OWNER` buffer starts with its owner SID pointer.
    token_sid(TokenOwner, |buf| unsafe {
        (*buf.cast::<TOKEN_OWNER>()).Owner
    })
}

/// A copy of the SID that `class`'s token information points to; `sid`
/// reads that pointer from the buffer.
fn token_sid(
    class: TOKEN_INFORMATION_CLASS,
    sid: impl FnOnce(*const u64) -> PSID,
) -> io::Result<Sid> {
    let mut token: HANDLE = ptr::null_mut();
    // SAFETY: the pseudo-handle needs no closing; `token` receives a new
    // handle on success.
    check(unsafe { OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) })?;
    // SAFETY: `token` is a valid handle that nothing else owns.
    let token = unsafe { OwnedHandle::from_raw_handle(token) };
    let mut len = 0u32;
    // SAFETY: a size query: no buffer, `len` receives the size needed.
    unsafe { GetTokenInformation(token.as_raw_handle(), class, ptr::null_mut(), 0, &mut len) };
    if len == 0 {
        return Err(io::Error::last_os_error());
    }
    // The information holds a pointer: an 8-byte-aligned buffer.
    let mut buf = vec![0u64; (len as usize).div_ceil(8)];
    // SAFETY: `buf` has at least `len` bytes.
    check(unsafe {
        GetTokenInformation(
            token.as_raw_handle(),
            class,
            buf.as_mut_ptr().cast(),
            len,
            &mut len,
        )
    })?;
    // On success the SID points into `buf`, which is alive until the copy
    // below.
    let sid = sid(buf.as_ptr());
    // SAFETY: `sid` is a valid SID.
    let n = unsafe { GetLengthSid(sid) };
    let mut out = vec![0u32; (n as usize).div_ceil(4)];
    // SAFETY: `out` has room for `n` bytes.
    check(unsafe { CopySid(n, out.as_mut_ptr().cast(), sid) })?;
    Ok(Sid(out))
}

/// `sid` as `S-1-…`.
fn sid_string(sid: PSID) -> io::Result<String> {
    let mut p: PWSTR = ptr::null_mut();
    // SAFETY: `sid` is a valid SID; `p` receives a `LocalAlloc` string.
    check(unsafe { ConvertSidToStringSidW(sid, &mut p) })?;
    let _free = Local(p.cast());
    // SAFETY: `p` is NUL-terminated.
    let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
    // SAFETY: `p` has `len` readable wide characters.
    let wide = unsafe { std::slice::from_raw_parts(p, len) };
    Ok(String::from_utf16_lossy(wide))
}

pub(crate) fn current_user() -> io::Result<UserId> {
    let sid = current_sid()?;
    Ok(UserId(sid_string(sid.ptr())?))
}

/// An access list with one entry: `sid` has full control, inherited as
/// `inherit` says.
fn private_acl(sid: &Sid, inherit: ACE_FLAGS) -> io::Result<Local> {
    let ea = EXPLICIT_ACCESS_W {
        grfAccessPermissions: FILE_ALL_ACCESS,
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: inherit,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: ptr::null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_USER,
            ptstrName: sid.ptr().cast(),
        },
    };
    let mut acl: *mut ACL = ptr::null_mut();
    // SAFETY: one entry, no old list; `acl` receives a `LocalAlloc` list.
    win32(unsafe { SetEntriesInAclW(1, &ea, ptr::null(), &mut acl) })?;
    Ok(Local(acl.cast()))
}

/// Runs `f` with security attributes for a new private object: owner
/// `sid`, the protected one-entry list from [`private_acl`]. `f` also gets
/// the list, to set it again on the new object's handle.
fn with_private_sd<R>(
    sid: &Sid,
    inherit: ACE_FLAGS,
    f: impl FnOnce(&SECURITY_ATTRIBUTES, *const ACL) -> io::Result<R>,
) -> io::Result<R> {
    let acl = private_acl(sid, inherit)?;
    let mut sd = SECURITY_DESCRIPTOR::default();
    let psd: PSECURITY_DESCRIPTOR = (&mut sd as *mut SECURITY_DESCRIPTOR).cast();
    // SAFETY: `sd` is an absolute security descriptor; the SID and list
    // it points to outlive `f`.
    unsafe {
        check(InitializeSecurityDescriptor(psd, SD_REVISION))?;
        check(SetSecurityDescriptorOwner(psd, sid.ptr(), 0))?;
        check(SetSecurityDescriptorDacl(psd, 1, acl.0.cast(), 0))?;
        check(SetSecurityDescriptorControl(
            psd,
            SE_DACL_PROTECTED,
            SE_DACL_PROTECTED,
        ))?;
    }
    let sa = SECURITY_ATTRIBUTES {
        nLength: size_of::<SECURITY_ATTRIBUTES>() as u32,
        lpSecurityDescriptor: psd,
        bInheritHandle: 0,
    };
    f(&sa, acl.0.cast())
}

/// Sets owner `sid` and the protected list `acl` on the open handle `h`.
fn set_private(h: HANDLE, sid: &Sid, acl: *const ACL) -> io::Result<()> {
    let what: OBJECT_SECURITY_INFORMATION = OWNER_SECURITY_INFORMATION
        | DACL_SECURITY_INFORMATION
        | PROTECTED_DACL_SECURITY_INFORMATION;
    // SAFETY: `h` is open with `WRITE_DAC | WRITE_OWNER`; `sid` and `acl`
    // are valid.
    win32(unsafe {
        SetSecurityInfo(
            h,
            SE_FILE_OBJECT,
            what,
            sid.ptr(),
            ptr::null_mut(),
            acl,
            ptr::null(),
        )
    })
}

/// Opens an existing `path` itself (never what a reparse point names),
/// folder or file.
fn open_itself(path: &Path, access: u32) -> io::Result<File> {
    open_handle(
        path,
        access,
        FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS,
    )
    .map(File::from)
}

pub(crate) fn create_private_dir(path: &Path) -> io::Result<()> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        fs::create_dir_all(parent)?;
    }
    let sid = current_sid()?;
    let w = verbatim(path)?;
    with_private_sd(&sid, SUB_CONTAINERS_AND_OBJECTS_INHERIT, |sa, acl| {
        // SAFETY: `w` is NUL-terminated; `sa` is valid for the call.
        if unsafe { CreateDirectoryW(w.as_ptr(), sa) } == 0 {
            let e = io::Error::last_os_error();
            // Like the Unix arm's recursive `DirBuilder`: a folder already
            // there is left alone, and `verify_private_dir` judges it. A
            // link or junction there is an error.
            if e.raw_os_error() == Some(ERROR_ALREADY_EXISTS as i32)
                && open_itself(path, FILE_READ_ATTRIBUTES)
                    .and_then(|f| attributes(&f))
                    .is_ok_and(|(attrs, link)| is_dir(attrs) && !link)
            {
                return Ok(());
            }
            return Err(e);
        }
        let dir = open_itself(path, READ_CONTROL | WRITE_DAC | WRITE_OWNER)?;
        let (attrs, link) = attributes(&dir)?;
        if !is_dir(attrs) || link {
            return Err(io::Error::other(
                "the new private folder was replaced while it was made",
            ));
        }
        set_private(raw(&dir), &sid, acl)
    })
}

/// The owner and access list of the open `file`; the descriptor they
/// point into is freed when the returned `Local` drops.
fn security(file: &File) -> io::Result<(PSID, *mut ACL, Local)> {
    let mut owner: PSID = ptr::null_mut();
    let mut dacl: *mut ACL = ptr::null_mut();
    let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
    // SAFETY: the handle is open with `READ_CONTROL`; the outputs point
    // into `sd`, a `LocalAlloc` descriptor.
    win32(unsafe {
        GetSecurityInfo(
            raw(file),
            SE_FILE_OBJECT,
            OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION,
            &mut owner,
            ptr::null_mut(),
            &mut dacl,
            ptr::null_mut(),
            &mut sd,
        )
    })?;
    Ok((owner, dacl, Local(sd)))
}

pub(crate) fn verify_private_dir(path: &Path) -> Result<(), PrivateError> {
    // Every check is on the folder itself, opened without following a
    // final reparse point. Only a link (a name surrogate) is refused as
    // one; another kind of reparse point is checked like any folder.
    let dir = open_itself(path, READ_CONTROL)?;
    let (attrs, link) = attributes(&dir)?;
    if link {
        return Err(PrivateError::Link);
    }
    if !is_dir(attrs) {
        return Err(PrivateError::NotADir);
    }
    let (owner, dacl, sd) = security(&dir)?;
    let me = current_sid()?;
    if !dacl_is_private(sd.0, dacl, &me)? {
        return Err(PrivateError::TooOpen);
    }
    // SAFETY: both are valid SIDs (`owner` points into `sd`).
    if owner.is_null() || unsafe { EqualSid(owner, me.ptr()) } == 0 {
        return Err(PrivateError::WrongOwner);
    }
    Ok(())
}

/// The open folder's owner is the token's user or its default owner; then
/// it gets [`create_private_dir`]'s protected one-entry list. The owner
/// becomes the user too: when it was the default owner (an elevated
/// process), through a second handle opened for `WRITE_OWNER`, which the
/// new list grants, and which must be the same folder.
pub(crate) fn make_private_dir(path: &Path) -> Result<(), PrivateError> {
    let dir = open_itself(path, FILE_READ_ATTRIBUTES | READ_CONTROL | WRITE_DAC)?;
    let (attrs, link) = attributes(&dir)?;
    if link {
        return Err(PrivateError::Link);
    }
    if !is_dir(attrs) {
        return Err(PrivateError::NotADir);
    }
    let me = current_sid()?;
    let owner_is_me = {
        let (owner, _dacl, _sd) = security(&dir)?;
        if owner.is_null() {
            return Err(PrivateError::WrongOwner);
        }
        let default_owner = default_owner_sid()?;
        // SAFETY: all are valid SIDs (`owner` points into `_sd`).
        let (is_me, is_default) = unsafe {
            (
                EqualSid(owner, me.ptr()) != 0,
                EqualSid(owner, default_owner.ptr()) != 0,
            )
        };
        if !is_me && !is_default {
            return Err(PrivateError::WrongOwner);
        }
        is_me
    };
    let acl = private_acl(&me, SUB_CONTAINERS_AND_OBJECTS_INHERIT)?;
    // SAFETY: `dir` is open with `WRITE_DAC`; `acl` is a valid list.
    win32(unsafe {
        SetSecurityInfo(
            raw(&dir),
            SE_FILE_OBJECT,
            DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
            ptr::null_mut(),
            ptr::null_mut(),
            acl.0.cast(),
            ptr::null(),
        )
    })?;
    if !owner_is_me {
        let again = open_itself(path, FILE_READ_ATTRIBUTES | WRITE_OWNER)?;
        if file_id(&again)? != file_id(&dir)? {
            return Err(PrivateError::Io(io::Error::other(
                "the folder was replaced while it was made private",
            )));
        }
        // SAFETY: `again` is open with `WRITE_OWNER`; `me` is a valid SID.
        win32(unsafe {
            SetSecurityInfo(
                raw(&again),
                SE_FILE_OBJECT,
                OWNER_SECURITY_INFORMATION,
                me.ptr(),
                ptr::null_mut(),
                ptr::null(),
                ptr::null(),
            )
        })?;
    }
    Ok(())
}

/// Whether the descriptor `sd`'s list `dacl` is protected (nothing
/// inherited from the parent) and every entry is a plain allow or deny
/// for `me`. A missing list (everyone may do anything) is not private.
fn dacl_is_private(sd: PSECURITY_DESCRIPTOR, dacl: *mut ACL, me: &Sid) -> io::Result<bool> {
    if dacl.is_null() {
        return Ok(false);
    }
    let mut control = 0u16;
    let mut revision = 0u32;
    // SAFETY: `sd` is a valid descriptor.
    check(unsafe { GetSecurityDescriptorControl(sd, &mut control, &mut revision) })?;
    if control & SE_DACL_PROTECTED == 0 {
        return Ok(false);
    }
    let mut info = ACL_SIZE_INFORMATION::default();
    // SAFETY: `dacl` is a valid list; `info` is the size class's struct.
    check(unsafe {
        GetAclInformation(
            dacl,
            (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
            size_of::<ACL_SIZE_INFORMATION>() as u32,
            AclSizeInformation,
        )
    })?;
    for i in 0..info.AceCount {
        let mut ace: *mut c_void = ptr::null_mut();
        // SAFETY: `i` is below the entry count.
        check(unsafe { GetAce(dacl, i, &mut ace) })?;
        // SAFETY: every entry starts with an `ACE_HEADER`.
        let header = unsafe { *ace.cast::<ACE_HEADER>() };
        if header.AceType != ACE_ALLOWED && header.AceType != ACE_DENIED {
            return Ok(false);
        }
        // SAFETY: allow and deny entries share `ACCESS_ALLOWED_ACE`'s
        // layout; the SID starts at `SidStart`.
        let sid = unsafe { ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart) };
        // SAFETY: both are valid SIDs.
        if unsafe { EqualSid(sid.cast(), me.ptr()) } == 0 {
            return Ok(false);
        }
    }
    Ok(true)
}

pub(crate) fn create_private_file(path: &Path) -> io::Result<File> {
    let sid = current_sid()?;
    let w = verbatim(path)?;
    with_private_sd(&sid, NO_INHERITANCE, |sa, acl| {
        // SAFETY: `w` is NUL-terminated; `sa` is valid for the call.
        let h = unsafe {
            CreateFileW(
                w.as_ptr(),
                GENERIC_READ | GENERIC_WRITE | READ_CONTROL | WRITE_DAC | WRITE_OWNER,
                SHARE_ALL,
                sa,
                CREATE_NEW,
                FILE_ATTRIBUTE_NORMAL,
                ptr::null_mut(),
            )
        };
        if h == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `h` is a valid handle that nothing else owns.
        let file = File::from(unsafe { OwnedHandle::from_raw_handle(h) });
        set_private(raw(&file), &sid, acl)?;
        Ok(file)
    })
}

/// The owner may be the token's user or the token's default owner: in an
/// elevated administrator's process, what the process makes is owned by
/// the Administrators group, and is still ours.
pub(crate) fn owned_by_current_user(path: &Path) -> io::Result<bool> {
    let file = open_itself(path, READ_CONTROL)?;
    let (owner, _dacl, _sd) = security(&file)?;
    if owner.is_null() {
        return Ok(false);
    }
    for me in [current_sid()?, default_owner_sid()?] {
        // SAFETY: both are valid SIDs (`owner` points into `_sd`).
        if unsafe { EqualSid(owner, me.ptr()) } != 0 {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn local_app_data() -> io::Result<std::path::PathBuf> {
    known_folder(
        &windows_sys::Win32::UI::Shell::FOLDERID_LocalAppData,
        "FOLDERID_LocalAppData",
    )
}

pub(crate) fn roaming_app_data() -> io::Result<std::path::PathBuf> {
    known_folder(
        &windows_sys::Win32::UI::Shell::FOLDERID_RoamingAppData,
        "FOLDERID_RoamingAppData",
    )
}

pub(crate) fn music_folder() -> io::Result<std::path::PathBuf> {
    known_folder(
        &windows_sys::Win32::UI::Shell::FOLDERID_Music,
        "FOLDERID_Music",
    )
}

pub(crate) fn program_files_common() -> io::Result<std::path::PathBuf> {
    known_folder(
        &windows_sys::Win32::UI::Shell::FOLDERID_ProgramFilesCommon,
        "FOLDERID_ProgramFilesCommon",
    )
}

/// The path of the known folder `id` (`SHGetKnownFolderPath`); a failure
/// names the folder (`name`).
fn known_folder(id: &windows_sys::core::GUID, name: &str) -> io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use windows_sys::Win32::System::Com::CoTaskMemFree;
    use windows_sys::Win32::UI::Shell::SHGetKnownFolderPath;
    let mut p: PWSTR = ptr::null_mut();
    // SAFETY: `p` receives a `CoTaskMemAlloc` string (freed below, also
    // on failure, as the documentation asks); no token is passed.
    let hr = unsafe { SHGetKnownFolderPath(id, 0, ptr::null_mut(), &mut p) };
    let path = if hr >= 0 && !p.is_null() {
        // SAFETY: on success `p` is NUL-terminated.
        let len = (0..).take_while(|&i| unsafe { *p.add(i) } != 0).count();
        // SAFETY: `p` has `len` readable wide characters.
        let wide = unsafe { std::slice::from_raw_parts(p, len) };
        Ok(std::path::PathBuf::from(std::ffi::OsString::from_wide(
            wide,
        )))
    } else {
        let e = io::Error::from_raw_os_error(hr);
        Err(io::Error::new(
            e.kind(),
            format!("the known folder {name} could not be found: {e}"),
        ))
    };
    // SAFETY: `p` is null or came from the call above; freed once.
    unsafe { CoTaskMemFree(p.cast::<c_void>().cast_const()) };
    path
}

/// `IO_REPARSE_TAG_AF_UNIX`: the reparse tag of an AF_UNIX socket file.
const IO_REPARSE_TAG_AF_UNIX: u32 = 0x8000_0023;

pub(crate) fn is_af_unix_socket(path: &Path) -> io::Result<bool> {
    let file = open_itself(path, FILE_READ_ATTRIBUTES)?;
    let mut info = FILE_ATTRIBUTE_TAG_INFO::default();
    // SAFETY: `info` is a `FILE_ATTRIBUTE_TAG_INFO` of the size passed.
    check(unsafe {
        GetFileInformationByHandleEx(
            raw(&file),
            FileAttributeTagInfo,
            (&mut info as *mut FILE_ATTRIBUTE_TAG_INFO).cast::<c_void>(),
            size_of::<FILE_ATTRIBUTE_TAG_INFO>() as u32,
        )
    })?;
    Ok(info.FileAttributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
        && !is_dir(info.FileAttributes)
        && info.ReparseTag == IO_REPARSE_TAG_AF_UNIX)
}

pub(crate) fn random_bytes(buf: &mut [u8]) -> io::Result<()> {
    use windows_sys::Win32::Security::Cryptography::{
        BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom,
    };
    // BCryptGenRandom takes a u32 length: fill in chunks.
    for chunk in buf.chunks_mut(u32::MAX as usize) {
        // SAFETY: `chunk` is valid for writes of its length; no algorithm
        // handle is needed with the system-preferred flag.
        let status = unsafe {
            BCryptGenRandom(
                ptr::null_mut(),
                chunk.as_mut_ptr(),
                chunk.len() as u32,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status != 0 {
            return Err(io::Error::other(format!(
                "the system's random generator failed (NTSTATUS {status:#x})"
            )));
        }
    }
    Ok(())
}

pub(crate) fn rename_noreplace(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Storage::FileSystem::{MOVEFILE_WRITE_THROUGH, MoveFileExW};
    let wide = |p: &Path| -> Vec<u16> { p.as_os_str().encode_wide().chain([0]).collect() };
    let (from, to) = (wide(from), wide(to));
    // SAFETY: both are NUL-terminated UTF-16 strings that live for the
    // whole call.
    if unsafe { MoveFileExW(from.as_ptr(), to.as_ptr(), MOVEFILE_WRITE_THROUGH) } != 0 {
        return Ok(());
    }
    // ERROR_ALREADY_EXISTS and ERROR_FILE_EXISTS are `AlreadyExists`
    // already; the system's error is kept as it is.
    Err(io::Error::last_os_error())
}

pub(crate) fn rename_replace(from: &Path, to: &Path) -> io::Result<()> {
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::{
        MOVEFILE_REPLACE_EXISTING, MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let (from_path, to_path) = (from, to);
    // Verbatim, as `std::fs::rename` makes them: a long path still works.
    let (from, to) = (verbatim(from)?, verbatim(to)?);
    // SAFETY: both are NUL-terminated UTF-16 strings that live for the
    // whole call.
    let moved = unsafe {
        MoveFileExW(
            from.as_ptr(),
            to.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    if moved != 0 {
        return Ok(());
    }
    // A missing source is `NotFound`; the system's error is kept as it is.
    let e = io::Error::last_os_error();
    // `MoveFileExW` refuses to replace a file another program holds open
    // (a player, an indexer), even with delete sharing. `std::fs::rename`
    // renames by handle with POSIX semantics where the volume has them,
    // which can replace such a file, so a save that worked before still
    // does. That fallback is not write-through. When it fails too, the
    // first error is the one told.
    let busy = e
        .raw_os_error()
        .and_then(|c| u32::try_from(c).ok())
        .is_some_and(|c| c == ERROR_ACCESS_DENIED || c == ERROR_SHARING_VIOLATION);
    if busy && fs::rename(from_path, to_path).is_ok() {
        return Ok(());
    }
    Err(e)
}

pub(crate) fn claim_rename(from: &Path, to: &Path) -> io::Result<bool> {
    use windows_sys::Win32::Foundation::{
        ERROR_FILE_NOT_FOUND, ERROR_PATH_NOT_FOUND, ERROR_SHARING_VIOLATION,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        DELETE, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_RENAME_INFO,
        FileRenameInfo, SetFileInformationByHandle,
    };
    let src = verbatim(from)?;
    // Share mode 0: while this handle is open nobody else can open the
    // name, so two claimers never hold the same file.
    // SAFETY: `src` is NUL-terminated and outlives the call; no security
    // attributes or template are passed.
    let h = unsafe {
        CreateFileW(
            src.as_ptr(),
            DELETE,
            0,
            ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            ptr::null_mut(),
        )
    };
    if h == INVALID_HANDLE_VALUE {
        let e = io::Error::last_os_error();
        return match e.raw_os_error().and_then(|c| u32::try_from(c).ok()) {
            Some(ERROR_FILE_NOT_FOUND | ERROR_PATH_NOT_FOUND | ERROR_SHARING_VIOLATION) => {
                Ok(false)
            }
            _ => Err(e),
        };
    }
    // SAFETY: `h` is a valid handle that nothing else owns; it is closed
    // when `owned` drops.
    let owned = unsafe { OwnedHandle::from_raw_handle(h) };
    let mut dest = verbatim(to)?;
    dest.pop(); // the NUL: the length is given
    let name_bytes = dest.len() * 2;
    let head = std::mem::offset_of!(FILE_RENAME_INFO, FileName);
    let size = head + name_bytes + 2;
    // u64 words: aligned for FILE_RENAME_INFO.
    let mut buf = vec![0u64; size.div_ceil(8)];
    let info = buf.as_mut_ptr().cast::<FILE_RENAME_INFO>();
    // SAFETY: `buf` holds `size` zeroed bytes, aligned for the struct;
    // the name is copied into the bytes after the header, within `size`.
    unsafe {
        (*info).Anonymous.ReplaceIfExists = false;
        (*info).RootDirectory = ptr::null_mut();
        (*info).FileNameLength = u32::try_from(name_bytes).map_err(io::Error::other)?;
        ptr::copy_nonoverlapping(
            dest.as_ptr(),
            buf.as_mut_ptr().cast::<u8>().add(head).cast::<u16>(),
            dest.len(),
        );
    }
    // SAFETY: the handle is open with DELETE access; `info` points at
    // `size` valid bytes.
    let ok = unsafe {
        SetFileInformationByHandle(
            owned.as_raw_handle(),
            FileRenameInfo,
            info.cast::<c_void>(),
            u32::try_from(size).map_err(io::Error::other)?,
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(true)
}

pub(crate) fn free_bytes(path: &Path) -> io::Result<u64> {
    use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut available = 0u64;
    // SAFETY: `wide` is NUL-terminated and lives for the call; the one
    // out-pointer is valid, the others may be null.
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut available,
            ptr::null_mut(),
            ptr::null_mut(),
        )
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(available)
}

pub(crate) fn process_exists(pid: u32) -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, ERROR_INVALID_PARAMETER, STILL_ACTIVE};
    use windows_sys::Win32::System::Threading::{
        GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    if pid == 0 {
        return true;
    }
    // SAFETY: plain call; the handle, when there is one, is closed below.
    let h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
    if h.is_null() {
        let e = io::Error::last_os_error().raw_os_error();
        return e != Some(ERROR_INVALID_PARAMETER as i32);
    }
    let mut code = 0u32;
    // SAFETY: `h` is a valid process handle and `code` a valid out-pointer.
    let ok = unsafe { GetExitCodeProcess(h, &mut code) };
    // SAFETY: `h` is ours and closed once.
    unsafe { CloseHandle(h) };
    ok == 0 || code == STILL_ACTIVE as u32
}
