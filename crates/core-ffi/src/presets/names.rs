//! A preset's name, and the file and folder names made from names.

use core_fsafe::windows_safe_name;
use core_model::mixer::PluginRef;

/// The longest preset name, in characters.
const MAX_NAME: usize = 100;
/// File and folder names are cut to this many bytes, which leaves room for
/// a number, the plug-in's digits and an ending in the usual 255.
const MAX_STEM_BYTES: usize = 200;

/// A preset's name: trimmed, 1 to 100 characters, none of them one that
/// hides (a control, a zero-width character, a blank that is no space).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PresetName(String);

/// Why a text is no preset name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NameError {
    /// Nothing is left after trimming.
    Empty,
    /// Over 100 characters.
    TooLong,
    /// A control, zero-width, blank, bidi or line separator character.
    BadCharacter,
}

impl PresetName {
    /// `text`, trimmed, when it is a name.
    pub fn new(text: &str) -> Result<PresetName, NameError> {
        let name = text.trim();
        if name.is_empty() {
            return Err(NameError::Empty);
        }
        if name.chars().nth(MAX_NAME).is_some() {
            return Err(NameError::TooLong);
        }
        if name.chars().any(unseen) {
            return Err(NameError::BadCharacter);
        }
        Ok(PresetName(name.to_owned()))
    }

    /// The name as it is shown.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name in lower case: two names with equal keys are one name.
    pub fn key(&self) -> String {
        self.0.to_lowercase()
    }
}

/// `text` as the name of a new preset of a plug-in with the factory presets
/// `factory`, or why not, for the user.
pub fn new_preset_name(factory: &[String], text: &str) -> Result<PresetName, String> {
    let name = PresetName::new(text).map_err(|e| match e {
        NameError::Empty => "Give the preset a name.",
        NameError::TooLong => "The name of a preset has at most 100 characters.",
        NameError::BadCharacter => "The name has a character that cannot be seen. Type it again.",
    })?;
    match factory_called(factory, name.as_str()) {
        Some(n) => Err(format!("\"{n}\" is a factory preset. Choose another name.")),
        None => Ok(name),
    }
}

/// The one of the factory presets `factory` that `name` calls, as a command
/// finds it.
pub(crate) fn factory_called<'a>(factory: &'a [String], name: &str) -> Option<&'a String> {
    let fold = |s: &str| s.trim().replace('\u{2212}', "-").to_lowercase();
    factory.iter().find(|n| fold(n) == fold(name))
}

/// Characters that could hide, or make two names look the same: controls,
/// zero-width characters, blanks that are no spaces, bidi controls and
/// marks, line and paragraph separators, and tags.
fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(
            c,
            '\u{00AD}'
                | '\u{034F}'
                | '\u{061C}'
                | '\u{115F}'..='\u{1160}'
                | '\u{180E}'
                | '\u{200B}'..='\u{200F}'
                | '\u{2028}'..='\u{202E}'
                | '\u{2060}'..='\u{206F}'
                | '\u{2800}'
                | '\u{3164}'
                | '\u{FEFF}'
                | '\u{FFA0}'
                | '\u{E0000}'..='\u{E007F}'
        )
}

/// The name of `name`'s file, without its ending. It is the same on every
/// system, so a folder can move between computers. Two names may give one
/// stem.
pub fn file_stem(name: &PresetName) -> String {
    safe(name.as_str())
}

/// The name of `plugin`'s folder: its name, for people, and 16 digits
/// made from its ID, which tell plug-ins apart.
pub fn folder_name(plugin: &PluginRef) -> String {
    let name = match plugin.name.trim() {
        "" => "Plug-in",
        name => name,
    };
    format!("{} {}", safe(name), folder_digits(plugin))
}

/// The 16 digits that end every folder of `plugin`, whatever its name was.
pub(super) fn folder_digits(plugin: &PluginRef) -> String {
    let digits = blake3::hash(plugin.id.as_bytes()).to_hex();
    format!("{digits:.16}")
}

/// `text` as a file name every system takes: the characters Windows
/// refuses, those [`unseen`] and a leading dot become `-`, and it is cut
/// to [`MAX_STEM_BYTES`] (a device name's extra `-` may add one).
fn safe(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.chars().enumerate() {
        let refused = matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
        let c = if refused || unseen(c) || (i == 0 && c == '.') {
            '-'
        } else {
            c
        };
        if out.len() + c.len_utf8() > MAX_STEM_BYTES {
            break;
        }
        out.push(c);
    }
    windows_safe_name(&out).into_owned()
}
