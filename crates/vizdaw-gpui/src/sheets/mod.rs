//! The document sheets of the File menu (slices 7b Tasks 4–6 and 7c),
//! Audio › Normalize… (slice 10g), Takes › Rename… (slice 10h), the
//! Media Pool's Rename Media and copies offer (slice 10j), Co-Producer's
//! approval sheet (slice 10l), Import Stems Folder and the dialogs of the
//! user's own presets, each a
//! [`crate::sheet_host::Sheet`].

pub mod aaf;
pub mod add_surface;
pub(crate) mod audio_format;
pub mod bounce;
pub mod bounce_in_place;
pub mod co_producer_approval;
pub mod copies_offer;
pub mod customize_transport;
pub mod dawproject;
pub mod edit_destination;
pub mod export_midi;
pub mod for_daw;
pub mod import_midi;
pub mod key_slot;
pub mod learn_maps;
pub mod merge;
pub mod new_destination;
pub mod normalize;
pub mod pattern_row;
pub(crate) mod preset_name;
pub mod project_settings;
pub mod reference;
pub mod relink;
pub mod rename_media;
pub mod rename_region;
pub mod rename_take;
pub mod repeat;
pub mod report;
pub mod sequence_comment;
pub mod stems;
pub mod track_synth;
