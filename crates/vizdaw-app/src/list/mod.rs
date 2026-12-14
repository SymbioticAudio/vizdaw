//! The List editor's logic (Swift `ListFormat`, `ListRows`, `ListEdit`,
//! `ListEditorModel`, `ListPreferences`): cell text and typing, rows,
//! inserts and deletes. No GPUI; the table is the GPUI crate's.

mod edit;
mod format;
mod model;
mod rows;

pub use edit::{ListChange, ListDelete, ListEdit, ListEditError, ListInsert};
pub(crate) use format::trim_ws;
pub use format::{
    Bbu, Bend14, DurationText, KeyName, PitchName, Smpte, UNITS_PER_BEAT, VALUE_RESOLUTION, Value7,
    ValueResolution, Velocity7, parse_position,
};
pub use model::{
    FIRST_METER_STAYS, FIRST_TEMPO_STAYS, INSERT_BEND_TAKEN, INSERT_METER_TAKEN, INSERT_NO_NOTE,
    INSERT_NO_TRACK, INSERT_NOTE_EMPTY, INSERT_REFERENCE, ListModel, ListPrefs, MapChange,
};
pub use rows::{
    ListColumn, ListColumns, ListContext, ListFilter, ListInput, ListKind, ListLane, ListRow,
    ListSource, ListText, ParsedShape, TickAtSeconds, build_rows, parse_shape, per_note_title,
    shape_text,
};
