//! `windows_safe_name` on every platform (Task 4 of the Windows plan).

#[test]
fn reserved_names_and_trailing_dots_are_mapped() {
    use core_fsafe::windows_safe_name as w;
    for (i, o) in [
        ("NUL.wav", "NUL-.wav"),
        ("con", "con-"),
        ("Com1.tar.gz", "Com1-.tar.gz"),
        ("LPT¹.mid", "LPT¹-.mid"),
        ("CONIN$.txt", "CONIN$-.txt"),
        ("aux .wav", "aux- .wav"),
        ("Take 1.", "Take 1-"),
        ("Mix  ", "Mix--"),
        ("CONSOLE.wav", "CONSOLE.wav"),
        ("NULL.wav", "NULL.wav"),
        ("Keys.midi2", "Keys.midi2"),
    ] {
        assert_eq!(w(i), o, "{i}");
        assert_eq!(w(o), o, "idempotent: {o}");
    }
}

#[test]
fn a_name_that_needs_no_change_is_borrowed() {
    use core_fsafe::windows_safe_name as w;
    assert!(matches!(w("Kick.wav"), std::borrow::Cow::Borrowed(_)));
    assert!(matches!(w(""), std::borrow::Cow::Borrowed(_)));
    assert!(matches!(w("NUL.wav"), std::borrow::Cow::Owned(_)));
}
