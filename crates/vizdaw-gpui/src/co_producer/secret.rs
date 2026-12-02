//! The standing approvals' item in the Secret Service, the desktop's
//! password store on Linux (plan Ruling 5): its names and the D-Bus
//! protocol's constants. Built on every platform, so the names are tested
//! on macOS too; `store_linux` speaks the protocol.

/// The item's lookup attributes: VizDAW's approvals and nothing else.
pub const ATTRIBUTES: [(&str, &str); 2] =
    [("application", "vizdaw"), ("item", "co-producer-approvals")];
/// The item's label, as the password manager lists it: the macOS item's
/// service (`store_macos::SERVICE`).
pub const LABEL: &str = "VizDAW Co-Producer approvals";
/// The secret's content type: the approvals' JSON.
pub const CONTENT_TYPE: &str = "application/json";

/// The Secret Service's bus name.
pub const BUS: &str = "org.freedesktop.secrets";
/// The service object.
pub const SERVICE_PATH: &str = "/org/freedesktop/secrets";
/// The default collection, by its alias.
pub const DEFAULT_COLLECTION: &str = "/org/freedesktop/secrets/aliases/default";
/// The interfaces.
pub const SERVICE: &str = "org.freedesktop.Secret.Service";
pub const COLLECTION: &str = "org.freedesktop.Secret.Collection";
pub const ITEM: &str = "org.freedesktop.Secret.Item";
pub const SESSION: &str = "org.freedesktop.Secret.Session";
pub const PROMPT: &str = "org.freedesktop.Secret.Prompt";
/// `CreateItem`'s property keys.
pub const LABEL_PROPERTY: &str = "org.freedesktop.Secret.Item.Label";
pub const ATTRIBUTES_PROPERTY: &str = "org.freedesktop.Secret.Item.Attributes";
/// The session algorithm: no encryption (Ruling 5).
pub const ALGORITHM: &str = "plain";
/// The object path that means "no prompt" (and "no item").
pub const NO_PROMPT: &str = "/";

/// Why a save failed, as the sentence Swift's macOS store showed (its
/// `:50`, cited in `store_macos`): `why` is the store's status code on
/// macOS and the D-Bus error's name, or the connection's failure, on
/// Linux.
pub fn save_error(why: &str) -> String {
    format!("The Co-Producer approvals could not be saved ({why}).")
}
