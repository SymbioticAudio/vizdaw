//! `core-media`: VizDAW's audio files (sub-project 5 spec §5). The CAF
//! reader and writer every media file goes through, the WAV reader for
//! files from elsewhere, the import pipeline over a platform
//! `MediaImporter`, the disk streamer the real-time
//! thread reads regions from, the recording ring and writer (5c), the
//! looper's layer files, the
//! WAV, AIFF and CAF export writers (5f-2), and the sample-rate converter,
//! the AIFF reader and the FLAC, MP3 and M4A decoders (host track H4).
//! Platform-neutral: no OS audio APIs here.
#![deny(missing_docs)]
#![cfg_attr(
    not(test),
    deny(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic
    )
)]

pub mod aiff;
pub mod caf;
mod decode;
mod error;
pub mod export;
mod flac;
pub mod import;
pub mod loops;
pub mod loudness;
mod mp4_trim;
pub mod overview;
mod pread;
pub mod record;
pub mod resample;
pub mod stream;
pub mod wav;

pub use error::MediaError;
