//! The file-safety idiom on every platform (Task 2 of the Windows plan).

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use core_fsafe::{
    PrivateError, create_private_dir, create_private_file, current_user, file_id, link_count,
    make_private_dir, open_regular, owned_by_current_user, read_exact_at, verify_private_dir,
};

/// Makes a link at `link` to the file or folder `target`. `None` when
/// Windows does not let this account make links (that needs admin or
/// Developer Mode): the caller skips that part.
fn symlink(target: &Path, link: &Path) -> Option<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(target, link).unwrap();
        Some(())
    }
    #[cfg(windows)]
    {
        let made = if target.is_dir() {
            std::os::windows::fs::symlink_dir(target, link)
        } else {
            std::os::windows::fs::symlink_file(target, link)
        };
        match made {
            Ok(()) => Some(()),
            // ERROR_PRIVILEGE_NOT_HELD
            Err(e)
                if e.kind() == std::io::ErrorKind::PermissionDenied
                    || e.raw_os_error() == Some(1314) =>
            {
                eprintln!("skipped: this account cannot make links ({e})");
                None
            }
            Err(e) => panic!("cannot make a link: {e}"),
        }
    }
}

/// A link is refused, as `O_NOFOLLOW` refuses it on Unix. On Windows a
/// "link" is a reparse point whose tag is a name surrogate (symbolic link,
/// junction, mount point); other reparse points (cloud-sync placeholders,
/// deduplicated files) open as regular files, provided the normal reopen
/// is the same file.
#[test]
fn open_regular_refuses_a_link_and_a_dir() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("file.txt");
    fs::write(&file, b"hello").unwrap();
    let dir = tmp.path().join("dir");
    fs::create_dir(&dir).unwrap();

    let mut text = String::new();
    open_regular(&file)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "hello");

    let e = open_regular(&dir).unwrap_err();
    assert_eq!(e.to_string(), "it is not a regular file");

    let link = tmp.path().join("link.txt");
    if symlink(&file, &link).is_some() {
        assert!(open_regular(&link).is_err(), "a link to a file is refused");
    }
    let dir_link = tmp.path().join("dir-link");
    if symlink(&dir, &dir_link).is_some() {
        assert!(
            open_regular(&dir_link).is_err(),
            "a link to a folder is refused"
        );
    }
}

#[test]
fn open_regular_opens_a_long_unicode_path() {
    let tmp = tempfile::tempdir().unwrap();
    let mut dir: PathBuf = tmp.path().to_path_buf();
    let mut n = 0;
    while dir.to_string_lossy().chars().count() < 300 {
        dir.push(format!("ün🎵-{n:02}-folder"));
        n += 1;
    }
    fs::create_dir_all(&dir).unwrap();
    let file = dir.join("ün🎵.txt");
    assert!(file.to_string_lossy().chars().count() > 300);
    fs::write(&file, "long and unicode").unwrap();

    let mut text = String::new();
    open_regular(&file)
        .unwrap()
        .read_to_string(&mut text)
        .unwrap();
    assert_eq!(text, "long and unicode");

    // A private folder and file at that depth work too.
    let private = dir.join("ün🎵-private");
    create_private_dir(&private).unwrap();
    verify_private_dir(&private).unwrap();
    create_private_file(&private.join("ün🎵.json")).unwrap();
    assert!(owned_by_current_user(&private).unwrap());
}

#[test]
fn read_exact_at_reads_at_an_offset() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("bytes");
    fs::write(&path, (0..=255u8).collect::<Vec<_>>()).unwrap();
    let f = open_regular(&path).unwrap();
    let mut buf = [0; 4];
    read_exact_at(&f, &mut buf, 10).unwrap();
    assert_eq!(buf, [10, 11, 12, 13]);

    let e = read_exact_at(&f, &mut buf, 254).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::UnexpectedEof);
}

#[test]
fn link_count_counts_hard_links() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    fs::write(&a, b"a").unwrap();
    assert_eq!(link_count(&open_regular(&a).unwrap()).unwrap(), 1);
    fs::hard_link(&a, tmp.path().join("b")).unwrap();
    assert_eq!(link_count(&open_regular(&a).unwrap()).unwrap(), 2);
}

#[test]
fn file_id_is_stable_and_distinct() {
    let tmp = tempfile::tempdir().unwrap();
    let a = tmp.path().join("a");
    let b = tmp.path().join("b");
    fs::write(&a, b"a").unwrap();
    fs::write(&b, b"b").unwrap();
    let a1 = file_id(&open_regular(&a).unwrap()).unwrap();
    let a2 = file_id(&open_regular(&a).unwrap()).unwrap();
    let b1 = file_id(&open_regular(&b).unwrap()).unwrap();
    assert_eq!(a1, a2);
    assert_ne!(a1, b1);
}

#[test]
fn a_private_dir_verifies() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("parent").join("private");
    create_private_dir(&dir).unwrap();
    verify_private_dir(&dir).unwrap();
    assert!(owned_by_current_user(&dir).unwrap());
    // Making it again leaves it as it is.
    create_private_dir(&dir).unwrap();
    verify_private_dir(&dir).unwrap();
    // Read independently, from the folder's own handle: one entry, for
    // this user.
    #[cfg(windows)]
    assert_eq!(acl::dir_entries(&dir), vec![current_user().unwrap().0]);
}

#[cfg(windows)]
#[test]
fn verify_private_dir_refuses_an_extra_ace() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("private");
    create_private_dir(&dir).unwrap();
    verify_private_dir(&dir).unwrap();
    acl::allow_everyone(&dir);
    assert_eq!(acl::dir_entries(&dir).len(), 2);
    let e = verify_private_dir(&dir).unwrap_err();
    assert!(matches!(e, PrivateError::TooOpen), "{e:?}");
}

#[test]
fn verify_private_dir_refuses_a_file_and_a_link() {
    let tmp = tempfile::tempdir().unwrap();
    let file = tmp.path().join("file");
    fs::write(&file, b"").unwrap();
    assert!(matches!(
        verify_private_dir(&file),
        Err(PrivateError::NotADir)
    ));
    let dir = tmp.path().join("private");
    create_private_dir(&dir).unwrap();
    let link = tmp.path().join("link");
    if symlink(&dir, &link).is_some() {
        assert!(matches!(verify_private_dir(&link), Err(PrivateError::Link)));
    }
    assert!(matches!(
        verify_private_dir(&tmp.path().join("missing")),
        Err(PrivateError::Io(_))
    ));
}

#[cfg(unix)]
#[test]
fn verify_private_dir_refuses_a_world_readable_dir() {
    use std::os::unix::fs::PermissionsExt;
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("open");
    fs::create_dir(&dir).unwrap();
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    let e = verify_private_dir(&dir).unwrap_err();
    assert!(matches!(e, PrivateError::TooOpen));
    assert_eq!(e.to_string(), "is open to other users");
}

#[cfg(windows)]
#[test]
fn verify_private_dir_refuses_an_inherited_acl() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("inherited");
    fs::create_dir_all(&dir).unwrap();
    let e = verify_private_dir(&dir).unwrap_err();
    assert!(matches!(e, PrivateError::TooOpen), "{e:?}");
    // Making it "again" does not loosen or adopt it.
    create_private_dir(&dir).unwrap();
    assert!(matches!(
        verify_private_dir(&dir),
        Err(PrivateError::TooOpen)
    ));
}

#[test]
fn a_private_file_is_private() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("private.json");
    {
        use std::io::Write;
        let mut f = create_private_file(&path).unwrap();
        f.write_all(b"{}").unwrap();
    }
    assert_eq!(fs::read(&path).unwrap(), b"{}");
    assert_eq!(
        create_private_file(&path).unwrap_err().kind(),
        std::io::ErrorKind::AlreadyExists
    );
    assert!(owned_by_current_user(&path).unwrap());

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    #[cfg(windows)]
    assert_eq!(acl::entries(&path), vec![current_user().unwrap().0]);
}

#[test]
fn current_user_is_stable() {
    assert_eq!(current_user().unwrap(), current_user().unwrap());
}

/// Reads a file's access list with Win32 itself, so the test does not
/// trust the crate's own reading.
#[cfg(windows)]
mod acl {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;
    use std::path::Path;
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, EXPLICIT_ACCESS_W, GRANT_ACCESS, GetNamedSecurityInfoW,
        GetSecurityInfo, NO_MULTIPLE_TRUSTEE, SE_FILE_OBJECT, SetEntriesInAclW,
        SetNamedSecurityInfoW, TRUSTEE_IS_SID, TRUSTEE_IS_WELL_KNOWN_GROUP, TRUSTEE_W,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        CreateWellKnownSid, DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, NO_INHERITANCE,
        PROTECTED_DACL_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR, WinWorldSid,
    };
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, READ_CONTROL,
    };

    fn wide(path: &Path) -> Vec<u16> {
        std::path::absolute(path)
            .unwrap()
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect()
    }

    /// The SID string of each entry of the folder `dir`'s access list,
    /// read with `GetSecurityInfo` from the folder's own handle.
    pub fn dir_entries(dir: &Path) -> Vec<String> {
        let f = std::fs::OpenOptions::new()
            .access_mode(READ_CONTROL)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(dir)
            .unwrap();
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: the handle is open with `READ_CONTROL`; `sd` is freed in
        // `sids`.
        let e = unsafe {
            GetSecurityInfo(
                f.as_raw_handle(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(e, ERROR_SUCCESS);
        sids(dacl, sd)
    }

    /// Adds an allow entry for Everyone to `path`'s list and keeps the
    /// list protected.
    pub fn allow_everyone(path: &Path) {
        let wide = wide(path);
        let mut everyone = [0u32; 17];
        let mut len = size_of_val(&everyone) as u32;
        // SAFETY: `everyone` has `len` bytes; every pointer is valid for
        // its call; the old descriptor and the new list are freed.
        unsafe {
            assert_ne!(
                CreateWellKnownSid(
                    WinWorldSid,
                    ptr::null_mut(),
                    everyone.as_mut_ptr().cast(),
                    &mut len
                ),
                0
            );
            let mut old: *mut ACL = ptr::null_mut();
            let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
            assert_eq!(
                GetNamedSecurityInfoW(
                    wide.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    &mut old,
                    ptr::null_mut(),
                    &mut sd,
                ),
                ERROR_SUCCESS
            );
            let ea = EXPLICIT_ACCESS_W {
                grfAccessPermissions: FILE_GENERIC_READ,
                grfAccessMode: GRANT_ACCESS,
                grfInheritance: NO_INHERITANCE,
                Trustee: TRUSTEE_W {
                    pMultipleTrustee: ptr::null_mut(),
                    MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
                    TrusteeForm: TRUSTEE_IS_SID,
                    TrusteeType: TRUSTEE_IS_WELL_KNOWN_GROUP,
                    ptstrName: everyone.as_mut_ptr().cast(),
                },
            };
            let mut new: *mut ACL = ptr::null_mut();
            assert_eq!(SetEntriesInAclW(1, &ea, old, &mut new), ERROR_SUCCESS);
            assert_eq!(
                SetNamedSecurityInfoW(
                    wide.as_ptr(),
                    SE_FILE_OBJECT,
                    DACL_SECURITY_INFORMATION | PROTECTED_DACL_SECURITY_INFORMATION,
                    ptr::null_mut(),
                    ptr::null_mut(),
                    new,
                    ptr::null(),
                ),
                ERROR_SUCCESS
            );
            LocalFree(new.cast());
            LocalFree(sd);
        }
    }

    /// The SID string of each entry of `path`'s access list, in order.
    /// Each must be a plain allow entry.
    pub fn entries(path: &Path) -> Vec<String> {
        let wide = wide(path);
        let mut dacl: *mut ACL = ptr::null_mut();
        let mut sd: PSECURITY_DESCRIPTOR = ptr::null_mut();
        // SAFETY: `wide` is NUL-terminated; the outputs are freed below.
        let e = unsafe {
            GetNamedSecurityInfoW(
                wide.as_ptr(),
                SE_FILE_OBJECT,
                DACL_SECURITY_INFORMATION,
                ptr::null_mut(),
                ptr::null_mut(),
                &mut dacl,
                ptr::null_mut(),
                &mut sd,
            )
        };
        assert_eq!(e, ERROR_SUCCESS);
        sids(dacl, sd)
    }

    /// The SID strings of `dacl`'s entries (each a plain allow entry);
    /// frees `sd`, the descriptor `dacl` points into.
    fn sids(dacl: *mut ACL, sd: PSECURITY_DESCRIPTOR) -> Vec<String> {
        assert!(!dacl.is_null(), "a missing list lets everyone in");
        let mut info = ACL_SIZE_INFORMATION::default();
        let mut out = Vec::new();
        // SAFETY: `dacl` is a valid list inside `sd`; each SID string is
        // freed after it is copied.
        unsafe {
            assert_ne!(
                GetAclInformation(
                    dacl,
                    (&mut info as *mut ACL_SIZE_INFORMATION).cast(),
                    size_of::<ACL_SIZE_INFORMATION>() as u32,
                    AclSizeInformation,
                ),
                0
            );
            for i in 0..info.AceCount {
                let mut ace = ptr::null_mut();
                assert_ne!(GetAce(dacl, i, &mut ace), 0);
                assert_eq!((*ace.cast::<ACE_HEADER>()).AceType, 0, "an allow entry");
                let sid = ptr::addr_of_mut!((*ace.cast::<ACCESS_ALLOWED_ACE>()).SidStart);
                let mut s = ptr::null_mut();
                assert_ne!(ConvertSidToStringSidW(sid.cast(), &mut s), 0);
                let len = (0..).take_while(|&i| *s.add(i) != 0).count();
                out.push(String::from_utf16_lossy(std::slice::from_raw_parts(s, len)));
                LocalFree(s.cast());
            }
            LocalFree(sd);
        }
        out
    }
}

/// An existing folder of this user's that others may use is narrowed to
/// this user only (the `chmod 700` fix): Unix 0o755 becomes 0o700; on
/// Windows a plain folder's inherited access list becomes the private one.
#[test]
fn make_private_dir_narrows_an_open_folder() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("open");
    fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    assert!(matches!(
        verify_private_dir(&dir),
        Err(PrivateError::TooOpen)
    ));
    make_private_dir(&dir).unwrap();
    verify_private_dir(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::symlink_metadata(&dir).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o700);
    }
}

/// A link to a folder is refused, and the folder it names is unchanged;
/// a file is not a folder.
#[test]
fn make_private_dir_refuses_a_link() {
    let tmp = tempfile::tempdir().unwrap();
    let dir = tmp.path().join("open");
    fs::create_dir_all(&dir).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&dir, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let link = tmp.path().join("link");
    if symlink(&dir, &link).is_some() {
        assert!(matches!(make_private_dir(&link), Err(PrivateError::Link)));
        assert!(matches!(
            verify_private_dir(&dir),
            Err(PrivateError::TooOpen)
        ));
    }
    let file = tmp.path().join("file");
    fs::write(&file, b"").unwrap();
    assert!(matches!(
        make_private_dir(&file),
        Err(PrivateError::NotADir)
    ));
}

/// `%LOCALAPPDATA%` is an absolute folder that exists.
#[cfg(windows)]
#[test]
fn local_app_data_is_an_absolute_folder() {
    let p = core_fsafe::local_app_data().unwrap();
    assert!(p.is_absolute(), "{}", p.display());
    assert!(p.is_dir(), "{}", p.display());
}

/// `%COMMONPROGRAMFILES%` is an absolute folder that exists.
#[cfg(windows)]
#[test]
fn program_files_common_is_an_absolute_folder() {
    let p = core_fsafe::program_files_common().unwrap();
    assert!(p.is_absolute(), "{}", p.display());
    assert!(p.is_dir(), "{}", p.display());
}

/// A regular file and a folder are not sockets; a missing path is an
/// error. (A real socket is checked in core-control's server tests.)
#[test]
fn is_af_unix_socket_refuses_a_file_and_a_folder() {
    let d = tempfile::tempdir().unwrap();
    let file = d.path().join("f.sock");
    std::fs::write(&file, b"").unwrap();
    assert!(!core_fsafe::is_af_unix_socket(&file).unwrap());
    assert!(!core_fsafe::is_af_unix_socket(d.path()).unwrap());
    let e = core_fsafe::is_af_unix_socket(&d.path().join("missing")).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound);
}

/// The secure generator fills the buffer, and two draws differ.
#[test]
fn random_bytes_fills_and_differs() {
    let (mut a, mut b) = ([0u8; 32], [0u8; 32]);
    core_fsafe::random_bytes(&mut a).unwrap();
    core_fsafe::random_bytes(&mut b).unwrap();
    assert_ne!(a, [0u8; 32]);
    assert_ne!(a, b);
    core_fsafe::random_bytes(&mut []).unwrap();
}

/// Windows: a file or a folder moves to a free name; a taken name is
/// `AlreadyExists` and both stay as they were.
#[cfg(windows)]
#[test]
fn rename_noreplace_moves_and_never_replaces() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    std::fs::write(p("a"), b"a").unwrap();
    std::fs::write(p("b"), b"b").unwrap();
    let e = core_fsafe::rename_noreplace(&p("a"), &p("b")).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(p("a")).unwrap(), b"a");
    assert_eq!(std::fs::read(p("b")).unwrap(), b"b");
    core_fsafe::rename_noreplace(&p("a"), &p("c")).unwrap();
    assert_eq!(std::fs::read(p("c")).unwrap(), b"a");
    std::fs::create_dir(p("dir")).unwrap();
    std::fs::write(p("dir").join("x"), b"x").unwrap();
    std::fs::create_dir(p("taken")).unwrap();
    let e = core_fsafe::rename_noreplace(&p("dir"), &p("taken")).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    core_fsafe::rename_noreplace(&p("dir"), &p("moved")).unwrap();
    assert_eq!(std::fs::read(p("moved").join("x")).unwrap(), b"x");
    // Past 260 characters too.
    let deep = d.path().join("d".repeat(120)).join("e".repeat(120));
    std::fs::create_dir_all(&deep).unwrap();
    let (tmp, dst) = (deep.join("x".repeat(40)), deep.join("y".repeat(40)));
    std::fs::write(&tmp, b"long").unwrap();
    core_fsafe::rename_noreplace(&tmp, &dst).unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"long");
    std::fs::write(&tmp, b"other").unwrap();
    let e = core_fsafe::rename_noreplace(&tmp, &dst).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::AlreadyExists);
    assert_eq!(std::fs::read(&dst).unwrap(), b"long");
}

/// Windows: the save move replaces a file that is there, takes a free
/// name, works past 260 characters, and a missing source is `NotFound`
/// with both names left as they were. No test can show the move
/// survives a power cut (`MOVEFILE_WRITE_THROUGH`): that is a lab check.
#[cfg(windows)]
#[test]
fn rename_replace_replaces_and_a_missing_source_is_not_found() {
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    std::fs::write(p("new"), b"new").unwrap();
    std::fs::write(p("song"), b"old").unwrap();
    core_fsafe::rename_replace(&p("new"), &p("song")).unwrap();
    assert_eq!(std::fs::read(p("song")).unwrap(), b"new");
    assert!(!p("new").exists());
    let e = core_fsafe::rename_replace(&p("new"), &p("song")).unwrap_err();
    assert_eq!(e.kind(), std::io::ErrorKind::NotFound, "{e}");
    assert_eq!(std::fs::read(p("song")).unwrap(), b"new");
    std::fs::write(p("free.tmp"), b"free").unwrap();
    core_fsafe::rename_replace(&p("free.tmp"), &p("free")).unwrap();
    assert_eq!(std::fs::read(p("free")).unwrap(), b"free");
    let deep = d.path().join("d".repeat(120)).join("e".repeat(120));
    std::fs::create_dir_all(&deep).unwrap();
    let (tmp, dst) = (deep.join("x".repeat(40)), deep.join("y".repeat(40)));
    assert!(dst.as_os_str().len() > 260);
    std::fs::write(&tmp, b"long").unwrap();
    std::fs::write(&dst, b"short").unwrap();
    core_fsafe::rename_replace(&tmp, &dst).unwrap();
    assert_eq!(std::fs::read(&dst).unwrap(), b"long");
}

/// Windows: a destination another program holds open with delete sharing
/// (as a player might) is refused by `MoveFileExW` itself, so the save
/// goes through the `std::fs::rename` fallback (not write-through) and
/// the name ends up with the new bytes, the old handle still open.
#[cfg(windows)]
#[test]
fn rename_replace_falls_back_when_another_program_holds_the_file() {
    use std::os::windows::ffi::OsStrExt;
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Foundation::{ERROR_ACCESS_DENIED, ERROR_SHARING_VIOLATION};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, MOVEFILE_REPLACE_EXISTING,
        MOVEFILE_WRITE_THROUGH, MoveFileExW,
    };
    let d = tempfile::tempdir().unwrap();
    let p = |n: &str| d.path().join(n);
    std::fs::write(p("song.wav"), b"old").unwrap();
    std::fs::write(p("probe"), b"probe").unwrap();
    std::fs::write(p("new"), b"new").unwrap();
    let held = std::fs::OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .open(p("song.wav"))
        .unwrap();
    // The write-through move alone is refused while the file is open.
    let wide = |q: &Path| -> Vec<u16> { q.as_os_str().encode_wide().chain([0]).collect() };
    let (probe, song) = (wide(&p("probe")), wide(&p("song.wav")));
    // SAFETY: both are NUL-terminated UTF-16 strings that live for the
    // whole call.
    let moved = unsafe {
        MoveFileExW(
            probe.as_ptr(),
            song.as_ptr(),
            MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH,
        )
    };
    let code = std::io::Error::last_os_error().raw_os_error();
    assert_eq!(moved, 0, "MoveFileExW replaced a file held open");
    assert!(
        code.and_then(|c| u32::try_from(c).ok())
            .is_some_and(|c| c == ERROR_ACCESS_DENIED || c == ERROR_SHARING_VIOLATION),
        "{code:?}"
    );
    assert_eq!(std::fs::read(p("song.wav")).unwrap(), b"old");
    // The helper falls back and replaces it all the same.
    core_fsafe::rename_replace(&p("new"), &p("song.wav")).unwrap();
    assert_eq!(std::fs::read(p("song.wav")).unwrap(), b"new");
    assert!(!p("new").exists());
    drop(held);
    assert_eq!(std::fs::read(p("song.wav")).unwrap(), b"new");
}

/// Windows: this process runs; a child that has exited does not.
#[cfg(windows)]
#[test]
fn process_exists_tells_a_dead_child() {
    assert!(core_fsafe::process_exists(std::process::id()));
    let mut c = std::process::Command::new("cmd")
        .args(["/C", "exit"])
        .spawn()
        .unwrap();
    c.wait().unwrap();
    let pid = c.id();
    drop(c);
    assert!(!core_fsafe::process_exists(pid));
}

/// Windows: of claimers racing for one file, exactly one moves it; a taken
/// name is never replaced.
#[cfg(windows)]
#[test]
fn claim_rename_has_one_winner() {
    let d = tempfile::tempdir().unwrap();
    for round in 0..20 {
        let from = d.path().join(format!("owner-{round}"));
        std::fs::write(&from, b"").unwrap();
        let won: Vec<usize> = std::thread::scope(|s| {
            let claims: Vec<_> = (0..8)
                .map(|t| {
                    let (from, to) = (from.clone(), d.path().join(format!("mine-{round}-{t}")));
                    s.spawn(move || core_fsafe::claim_rename(&from, &to).unwrap().then_some(t))
                })
                .collect();
            claims
                .into_iter()
                .filter_map(|c| c.join().unwrap())
                .collect()
        });
        assert_eq!(won.len(), 1, "{won:?}");
        assert!(!from.exists());
    }
    let (a, b) = (d.path().join("a"), d.path().join("b"));
    std::fs::write(&a, b"a").unwrap();
    std::fs::write(&b, b"b").unwrap();
    assert!(core_fsafe::claim_rename(&a, &b).is_err());
    assert_eq!(std::fs::read(&b).unwrap(), b"b");
    assert!(!core_fsafe::claim_rename(&d.path().join("gone"), &a).unwrap());
}
