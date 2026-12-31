//! Hiding and locking tracks: the commands' IDs, the two parameters of
//! `track.set_flags`, and whether the app offers them yet.

/// Whether the app offers hiding and locking tracks. While it does not,
/// the menus, the key and command lists, Help and Co-Producer leave the
/// commands, `track.set_flags`' two parameters and the manual's sections
/// about them out: nobody hides a track the app cannot show again. This is
/// the one switch.
pub const OFFERED: bool = false;

/// The commands on the selected tracks, in registry order.
pub const IDS: &[&str] = &["track.hide", "track.show_all_hidden", "track.lock"];

/// The command that takes [`PARAMS`].
pub const SET_FLAGS: &str = "track.set_flags";

/// What [`SET_FLAGS`] takes for hiding and locking.
pub const PARAMS: &[&str] = &["hidden", "locked"];

/// Whether lists leave command `id` out.
pub fn is_hidden(id: &str) -> bool {
    !OFFERED && IDS.contains(&id)
}

/// Whether Co-Producer may not name parameter `name` of command `id`.
pub fn is_hidden_param(id: &str, name: &str) -> bool {
    !OFFERED && id == SET_FLAGS && PARAMS.contains(&name)
}
