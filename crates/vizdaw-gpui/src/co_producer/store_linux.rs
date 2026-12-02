//! Standing approvals in the Secret Service, the desktop's password store
//! on Linux (plan Ruling 5): one item in the default collection, found by
//! [`ATTRIBUTES`], holding the approvals as JSON. As with the macOS
//! store, it may ask the composer to unlock it; that prompt is
//! followed and waited for, at most `PROMPT_WAIT`; every call is bounded
//! by `METHOD_TIMEOUT`, so a stuck service fails safe (none read, the
//! save refused) rather than freezing the UI thread. Tests never use it (`MemoryApprovalStore`),
//! nor does the e2e (`VIZDAW_TEST_HOOKS=1`).
//!
//! Accepted Linux gap (owner, 27.1.0): the session is `plain`, so the
//! approvals' JSON crosses the local session bus unencrypted, as with any
//! Secret Service client that does not negotiate a key. A process on the
//! same session bus could read it while it is sent; it names apps, never
//! song data.

use std::collections::HashMap;

use vizdaw_app::co_producer::{ApprovalStore, StandingApproval};
use zbus::blocking::{Connection, Proxy, connection};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use super::secret::{
    ALGORITHM, ATTRIBUTES, ATTRIBUTES_PROPERTY, BUS, COLLECTION, CONTENT_TYPE, DEFAULT_COLLECTION,
    ITEM, LABEL, LABEL_PROPERTY, METHOD_TIMEOUT, NO_PROMPT, PROMPT, PROMPT_WAIT, SERVICE,
    SERVICE_PATH, SESSION, save_error, within,
};

/// The protocol's `Secret`: the session, its parameters (none for
/// `plain`), the value and its content type.
type Secret = (OwnedObjectPath, Vec<u8>, Vec<u8>, String);

/// The approvals' Secret Service item.
#[derive(Debug, Default, Clone)]
pub struct SecretServiceApprovalStore {
    address: Option<String>,
}

impl SecretServiceApprovalStore {
    /// The store on the session bus. Building it connects to nothing.
    pub fn new() -> Self {
        Self::at(None)
    }

    /// The store on the bus at `address` (a D-Bus address), or the
    /// session bus for None.
    pub fn at(address: Option<String>) -> Self {
        Self { address }
    }

    /// The bus, with every call bounded by [`METHOD_TIMEOUT`]; opening it
    /// (its handshake included) is bounded too.
    fn connect(&self) -> zbus::Result<Connection> {
        let address = self.address.clone();
        within(METHOD_TIMEOUT, move || {
            let builder = match address {
                Some(a) => connection::Builder::address(a.as_str())?,
                None => connection::Builder::session()?,
            };
            builder.method_timeout(METHOD_TIMEOUT).build()
        })
        .unwrap_or_else(|| Err(late("the session bus")))
    }

    fn load_items(&self) -> zbus::Result<Vec<StandingApproval>> {
        let bus = self.connect()?;
        let service = Proxy::new(&bus, BUS, SERVICE_PATH, SERVICE)?;
        let session = open_session(&service)?;
        let found = (|| {
            let (unlocked, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
                service.call("SearchItems", &(attributes(),))?;
            let item = match unlocked.into_iter().next() {
                Some(item) => item,
                None => {
                    let Some(item) = locked.into_iter().next() else {
                        return Ok(Vec::new());
                    };
                    unlock(&bus, &service, vec![item.clone()])?;
                    item
                }
            };
            let item = Proxy::new(&bus, BUS, item, ITEM)?;
            let secret: Secret = item.call("GetSecret", &(&session,))?;
            Ok(StandingApproval::decode_all(&secret.2))
        })();
        close(&bus, session);
        found
    }

    fn save_items(&self, bytes: Vec<u8>) -> zbus::Result<()> {
        let bus = self.connect()?;
        let service = Proxy::new(&bus, BUS, SERVICE_PATH, SERVICE)?;
        let session = open_session(&service)?;
        let saved = (|| {
            let default = OwnedObjectPath::try_from(DEFAULT_COLLECTION)?;
            unlock(&bus, &service, vec![default])?;
            let collection = Proxy::new(&bus, BUS, DEFAULT_COLLECTION, COLLECTION)?;
            let properties: HashMap<&str, Value> = HashMap::from([
                (LABEL_PROPERTY, Value::from(LABEL)),
                (ATTRIBUTES_PROPERTY, Value::from(attributes())),
            ]);
            let secret: Secret = (session.clone(), Vec::new(), bytes, CONTENT_TYPE.to_owned());
            let (item, prompt): (OwnedObjectPath, OwnedObjectPath) =
                collection.call("CreateItem", &(properties, secret, true))?;
            if item.as_str() == NO_PROMPT && !follow(&bus, prompt)? {
                return Err(zbus::Error::Failure("the prompt was dismissed".to_owned()));
            }
            Ok(())
        })();
        close(&bus, session);
        saved
    }
}

impl ApprovalStore for SecretServiceApprovalStore {
    /// Every approval; a missing service, item or anything unreadable is
    /// none, so VizDAW asks.
    fn load(&self) -> Vec<StandingApproval> {
        self.load_items().unwrap_or_default()
    }

    /// Replaces the item (`CreateItem` with `replace`).
    fn save(&self, all: &[StandingApproval]) -> Result<(), String> {
        let bytes = StandingApproval::encode_all(all)?;
        self.save_items(bytes).map_err(|e| save_error(&why(&e)))
    }

    fn kind(&self) -> &'static str {
        "secret-service"
    }
}

fn attributes() -> HashMap<&'static str, &'static str> {
    ATTRIBUTES.into_iter().collect()
}

/// A `plain` session (see the module's gap note).
fn open_session(service: &Proxy<'_>) -> zbus::Result<OwnedObjectPath> {
    let (_output, session): (OwnedValue, OwnedObjectPath) =
        service.call("OpenSession", &(ALGORITHM, Value::from("")))?;
    Ok(session)
}

fn close(bus: &Connection, session: OwnedObjectPath) {
    if let Ok(p) = Proxy::new(bus, BUS, session, SESSION) {
        let _: zbus::Result<()> = p.call("Close", &());
    }
}

/// Unlocks `objects`, following the prompt if one comes.
fn unlock(
    bus: &Connection,
    service: &Proxy<'_>,
    objects: Vec<OwnedObjectPath>,
) -> zbus::Result<()> {
    let (_unlocked, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
        service.call("Unlock", &(objects,))?;
    follow(bus, prompt).map(|_| ())
}

/// Shows `prompt` (none is "/") and waits for the composer's answer, at
/// most [`PROMPT_WAIT`]: true unless dismissed. Past the wait the prompt
/// is dismissed and the call fails.
fn follow(bus: &Connection, prompt: OwnedObjectPath) -> zbus::Result<bool> {
    if prompt.as_str() == NO_PROMPT {
        return Ok(true);
    }
    let p = Proxy::new(bus, BUS, prompt, PROMPT)?;
    let mut completed = p.receive_signal("Completed")?;
    let _: () = p.call("Prompt", &("",))?;
    let Some(answer) = within(PROMPT_WAIT, move || completed.next()) else {
        let _: zbus::Result<()> = p.call("Dismiss", &());
        return Err(late("the unlock prompt"));
    };
    let Some(done) = answer else {
        return Ok(false);
    };
    let (dismissed, _result): (bool, OwnedValue) = done.body().deserialize()?;
    Ok(!dismissed)
}

/// `what` did not answer in time.
fn late(what: &str) -> zbus::Error {
    zbus::Error::Failure(format!("{what} did not answer in time"))
}

/// The D-Bus error's name, else the failure's text.
fn why(e: &zbus::Error) -> String {
    match e {
        zbus::Error::MethodError(name, _, _) => name.to_string(),
        other => other.to_string(),
    }
}
