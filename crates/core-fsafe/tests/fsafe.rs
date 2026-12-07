//! The file-safety idiom on every platform (Task 2 of the Windows plan).

use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use core_fsafe::{
    PrivateError, create_private_dir, create_private_file, current_user, file_id, open_regular,
    owned_by_current_user, read_exact_at, verify_private_dir,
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
    use std::path::Path;
    use std::ptr;

    use windows_sys::Win32::Foundation::{ERROR_SUCCESS, LocalFree};
    use windows_sys::Win32::Security::Authorization::{
        ConvertSidToStringSidW, GetNamedSecurityInfoW, SE_FILE_OBJECT,
    };
    use windows_sys::Win32::Security::{
        ACCESS_ALLOWED_ACE, ACE_HEADER, ACL, ACL_SIZE_INFORMATION, AclSizeInformation,
        DACL_SECURITY_INFORMATION, GetAce, GetAclInformation, PSECURITY_DESCRIPTOR,
    };

    /// The SID string of each entry of `path`'s access list, in order.
    /// Each must be a plain allow entry.
    pub fn entries(path: &Path) -> Vec<String> {
        let wide: Vec<u16> = std::path::absolute(path)
            .unwrap()
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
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
