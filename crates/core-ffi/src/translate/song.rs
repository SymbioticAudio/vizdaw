//! The media and song-wide settings of the gap slice (Task 15: M3, M6,
//! L1 and the media pool's rename by ID): a media item's name, removing
//! it with the regions that use it, the song info and the click. Each
//! checks its targets against the song, so a hostile argument is a
//! `Model` error naming it, never a panic. Every one is the song's own,
//! so each asks (spec §5.3).

use super::args::{model, need_id, need_text, opt_flag, opt_text};
use crate::error::VizError;
use crate::mixer_chores::PluginLookup;
use core_control::registry::{self, ArgValue, SONG_INFO_FIELDS};
use core_model::command::media::regions_using;
use core_model::command::{Command, EventCmd, MediaCmd, SettingsCmd};
use core_model::document::{ClickMode, Document};
use core_model::ids::MediaId;

/// The media item `media` names, checked against `doc`.
fn media_of(id: &str, doc: &Document, args: &[(String, ArgValue)]) -> Result<MediaId, VizError> {
    let media = MediaId(need_id(id, args, "media")?);
    if !doc.media().contains_key(&media) {
        return Err(model(format!("{id}: `media` names no media item")));
    }
    Ok(media)
}

/// `media.rename`: the item's display name, to one the track rename rule
/// takes (trimmed, not empty, no control or zero-width characters). The
/// same name changes nothing.
pub(crate) fn rename_media(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let media = media_of(id, doc, args)?;
    let name = core_model::lane::valid_name(need_text(id, args, "name")?).ok_or_else(|| {
        model(format!(
            "{id}: `name` cannot be empty or hold control or zero-width characters"
        ))
    })?;
    if doc.media().get(&media).is_some_and(|m| m.name == name) {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Media(MediaCmd::Rename {
        media,
        name: name.to_string(),
    })])
}

/// `media.remove`: the regions that use the item go first, then the item.
/// The audio file is never touched: the step only edits the pool, so Undo
/// brings both back.
pub(crate) fn remove_media(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let media = media_of(id, doc, args)?;
    let users = regions_using(doc, media);
    let mut cmds = Vec::new();
    if !users.is_empty() {
        cmds.push(Command::Event(EventCmd::Delete { events: users }));
    }
    cmds.push(Command::Media(MediaCmd::Remove {
        media,
        replacement: None,
    }));
    Ok(cmds)
}

/// `file.set_song_info`: the fields given replace theirs (an empty text
/// clears one), the rest stay.
pub(crate) fn set_song_info(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let mut info = doc.settings().info.clone();
    let mut given = false;
    for (field, name) in info.fields_mut().into_iter().zip(SONG_INFO_FIELDS) {
        if let Some(text) = opt_text(id, args, name)? {
            *field = Some(text.to_string());
            given = true;
        }
    }
    if !given {
        return Err(model(format!("{id}: {}", registry::SONG_INFO_NEEDS)));
    }
    // The model trims and empties the fields as it applies them, so the
    // change is judged on what it would leave.
    let mut settled = info.clone();
    for f in settled.fields_mut() {
        *f = f
            .take()
            .map(|t| t.trim().to_owned())
            .filter(|t| !t.is_empty());
    }
    core_model::rules::check_info(&settled).map_err(|e| model(format!("{id}: {e}")))?;
    if settled == doc.settings().info {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Settings(SettingsCmd::SetInfo { info })])
}

/// `transport.set_click`: the metronome's `on`, `level_db` and `mode`
/// together; one not given stays. The live engine is sent the result by
/// the session's reload after the step, as for every click change.
pub(crate) fn set_click(
    doc: &Document,
    id: &str,
    args: &[(String, ArgValue)],
    _host: &dyn PluginLookup,
) -> Result<Vec<Command>, VizError> {
    let was = doc.settings().click;
    let mut click = was;
    let on = opt_flag(id, args, "on")?;
    let level = opt_text(id, args, "level_db")?;
    let mode = opt_text(id, args, "mode")?;
    if on.is_none() && level.is_none() && mode.is_none() {
        return Err(model(format!("{id}: {}", registry::SET_CLICK_NEEDS)));
    }
    if let Some(on) = on {
        click.on = on;
    }
    if let Some(t) = level {
        let (min, max) = registry::CLICK_LEVEL_DB;
        click.level_db =
            registry::decimal(t, min, max).map_err(|m| model(format!("{id}: `level_db` {m}")))?;
    }
    match mode {
        None => {}
        Some("play_and_record") => click.mode = ClickMode::PlayAndRecord,
        Some("record_only") => click.mode = ClickMode::RecordOnly,
        Some(_) => {
            return Err(model(format!(
                "{id}: `mode` is play_and_record or record_only"
            )));
        }
    }
    click.check().map_err(|e| model(format!("{id}: {e}")))?;
    if click == was {
        return Ok(Vec::new());
    }
    Ok(vec![Command::Settings(SettingsCmd::SetClick { click })])
}
