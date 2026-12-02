//! Standing approvals in the login Keychain (Swift
//! `S/KeychainApprovalStore.swift`; plan 8b Ruling 11): one
//! generic-password item, service "VizDAW Co-Producer approvals", account
//! "approvals", holding the approvals as JSON. Not preferences or a file,
//! which one command could write; the Keychain asks the composer before
//! another program reads or changes VizDAW's item. Tests never use it
//! (`MemoryApprovalStore`), nor does the e2e (`VIZDAW_TEST_HOOKS=1`).

use std::ptr::{self, NonNull};

use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFRetained, CFString, CFType};
use objc2_security::{
    SecItemAdd, SecItemCopyMatching, SecItemUpdate, errSecItemNotFound, errSecSuccess,
    kSecAttrAccount, kSecAttrLabel, kSecAttrService, kSecClass, kSecClassGenericPassword,
    kSecMatchLimit, kSecMatchLimitOne, kSecReturnData, kSecValueData,
};
use vizdaw_app::co_producer::{ApprovalStore, StandingApproval};

use super::secret::save_error;

/// The item's service (`:13`), also its label.
pub const SERVICE: &str = "VizDAW Co-Producer approvals";
/// The item's account (`:14`).
pub const ACCOUNT: &str = "approvals";

/// The approvals' Keychain item.
#[derive(Debug, Default, Clone, Copy)]
pub struct KeychainApprovalStore;

/// A dictionary of `pairs`, for the SecItem calls.
fn dict(pairs: &[(&CFString, &CFType)]) -> CFRetained<CFDictionary<CFString, CFType>> {
    let keys: Vec<&CFString> = pairs.iter().map(|(k, _)| *k).collect();
    let values: Vec<&CFType> = pairs.iter().map(|(_, v)| *v).collect();
    CFDictionary::from_slices(&keys, &values)
}

impl ApprovalStore for KeychainApprovalStore {
    /// Every approval; an item that is missing or cannot be read is none,
    /// so VizDAW asks.
    fn load(&self) -> Vec<StandingApproval> {
        let service = CFString::from_str(SERVICE);
        let account = CFString::from_str(ACCOUNT);
        // SAFETY: the Security constants are immutable CFStrings the
        // framework defines for the life of the process.
        let query = unsafe {
            dict(&[
                (kSecClass, kSecClassGenericPassword),
                (kSecAttrService, &service),
                (kSecAttrAccount, &account),
                (kSecReturnData, CFBoolean::new(true)),
                (kSecMatchLimit, kSecMatchLimitOne),
            ])
        };
        let mut result: *const CFType = ptr::null();
        // SAFETY: `query` is a valid dictionary of CF keys and values, and
        // `result` a valid out-pointer for the one item's data.
        let status = unsafe { SecItemCopyMatching(query.as_opaque(), &mut result) };
        let Some(result) = NonNull::new(result.cast_mut()) else {
            return Vec::new();
        };
        // SAFETY: SecItemCopyMatching returns `result` retained ("Copy"),
        // so it is taken over exactly once here.
        let result = unsafe { CFRetained::from_raw(result) };
        if status != errSecSuccess {
            return Vec::new();
        }
        match result.downcast::<CFData>() {
            Ok(data) => StandingApproval::decode_all(&data.to_vec()),
            Err(_) => Vec::new(),
        }
    }

    /// Replaces the item's approvals: updates the item, else adds it.
    fn save(&self, all: &[StandingApproval]) -> Result<(), String> {
        let data = CFData::from_bytes(&StandingApproval::encode_all(all)?);
        let service = CFString::from_str(SERVICE);
        let account = CFString::from_str(ACCOUNT);
        // SAFETY: as in `load`, the constants live for the process.
        let (item, update, add) = unsafe {
            (
                dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, &service),
                    (kSecAttrAccount, &account),
                ]),
                dict(&[(kSecValueData, &data)]),
                dict(&[
                    (kSecClass, kSecClassGenericPassword),
                    (kSecAttrService, &service),
                    (kSecAttrAccount, &account),
                    (kSecValueData, &data),
                    (kSecAttrLabel, &service),
                ]),
            )
        };
        // SAFETY: both are valid dictionaries of CF keys and values.
        let mut status = unsafe { SecItemUpdate(item.as_opaque(), update.as_opaque()) };
        if status == errSecItemNotFound {
            // SAFETY: a valid dictionary; a null result is allowed (no
            // item is returned).
            status = unsafe { SecItemAdd(add.as_opaque(), ptr::null_mut()) };
        }
        if status != errSecSuccess {
            // "The Co-Producer approvals could not be saved (<status>)."
            // (`:50`).
            return Err(save_error(&status.to_string()));
        }
        Ok(())
    }

    fn kind(&self) -> &'static str {
        "keychain"
    }
}
