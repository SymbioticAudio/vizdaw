//! `audio_unavailable` answers `None` when the host is offline: there is
//! no audio server to ask about. (Its own process: `force_offline` is
//! process-wide.)

use vizdaw_ffi::host::{audio_unavailable, force_offline};

#[test]
fn offline_there_is_no_reason() {
    force_offline();
    assert_eq!(audio_unavailable(), None);
}
