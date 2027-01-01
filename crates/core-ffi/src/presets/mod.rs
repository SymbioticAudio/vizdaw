//! The user's own plug-in presets: one file per preset, in the app's
//! support folder (session tools design §4). A song never needs them.

mod file;
mod lock;
mod names;
mod store;

pub use file::{FileError, FileMark, PresetFile, PresetHeader, encode, read, read_header};
pub(crate) use names::factory_called;
pub use names::{NameError, PresetName, file_stem, folder_name, new_preset_name};
pub use store::{PresetList, PresetStore, StoreError};
