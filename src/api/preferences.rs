use std::collections::{BTreeMap, BTreeSet};

#[cfg(test)]
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct NotificationPreferences {
    pub browser_enabled: bool,
    pub sound_enabled: bool,
    pub sound_source: Option<String>,
    pub sound_volume: u8,
    pub messages: Option<bool>,
    pub mentions: Option<bool>,
    pub channel_activity: Option<bool>,
    pub record_created: Option<bool>,
    pub record_updated: Option<bool>,
    pub record_assigned: Option<bool>,
    pub record_status: Option<bool>,
    pub record_replies: Option<bool>,
    pub attachment_received: Option<bool>,
    pub workflow_changes: Option<bool>,
    pub task_activity: Option<bool>,
    pub digest: Option<String>,
    pub quiet_hours_start: Option<String>,
    pub quiet_hours_end: Option<String>,
}

impl Default for NotificationPreferences {
    fn default() -> Self {
        Self {
            browser_enabled: false,
            sound_enabled: true,
            sound_source: Some("default".to_string()),
            sound_volume: 70,
            messages: None,
            mentions: None,
            channel_activity: None,
            record_created: None,
            record_updated: None,
            record_assigned: None,
            record_status: None,
            record_replies: None,
            attachment_received: None,
            workflow_changes: None,
            task_activity: None,
            digest: None,
            quiet_hours_start: None,
            quiet_hours_end: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct ModuleReadingPreferences {
    pub bold_fields: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub layout: Option<RecordReadingLayout>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub columns: BTreeMap<String, ColumnPresentation>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum RecordReadingLayout {
    Table,
    Form,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ColumnPresentation {
    pub style: String,
    pub tone: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
#[serde(default, deny_unknown_fields)]
pub struct UserPreferences {
    pub theme: Option<String>,
    pub accent_color: Option<String>,
    pub auto_scale: Option<bool>,
    pub ui_scale_percent: Option<u16>,
    pub font_size_px: Option<u16>,
    pub font_family: Option<String>,
    pub radius: Option<String>,
    #[serde(default)]
    pub font_scale_percent: Option<u16>,
    pub density: Option<String>,
    pub content_width: Option<String>,
    pub reduced_motion: Option<bool>,
    pub auto_refresh_seconds: Option<u32>,
    pub default_workspace: Option<String>,
    pub module_reading: BTreeMap<String, ModuleReadingPreferences>,
    pub notifications: NotificationPreferences,
}

#[derive(Debug, Deserialize)]
pub struct SavePreferencesRequest {
    pub preferences: UserPreferences,
    pub revision: Option<i64>,
}

#[cfg(test)]
pub(crate) fn ensure_preferences_schema(connection: &rusqlite::Connection) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_user_preferences (
            user_uid         TEXT PRIMARY KEY NOT NULL,
            revision         INTEGER NOT NULL DEFAULT 1 CHECK(revision >= 1),
            preferences_json TEXT NOT NULL DEFAULT '{}',
            updated_at       INTEGER NOT NULL,
            FOREIGN KEY(user_uid) REFERENCES users(uid) ON DELETE CASCADE
        );
        CREATE TABLE IF NOT EXISTS mx_user_notification_sounds (
            user_uid   TEXT PRIMARY KEY NOT NULL,
            object_key TEXT NOT NULL UNIQUE,
            file_name  TEXT NOT NULL,
            mime_type  TEXT NOT NULL,
            size       INTEGER NOT NULL CHECK(size > 0),
            updated_at INTEGER NOT NULL,
            FOREIGN KEY(user_uid) REFERENCES users(uid) ON DELETE CASCADE
        );
        "#,
    )
}

fn valid_clock(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 5
        || bytes[2] != b':'
        || !bytes[..2].iter().all(u8::is_ascii_digit)
        || !bytes[3..].iter().all(u8::is_ascii_digit)
    {
        return false;
    }
    value[..2].parse::<u8>().is_ok_and(|hour| hour < 24)
        && value[3..].parse::<u8>().is_ok_and(|minute| minute < 60)
}

pub(crate) fn valid_status_tone(tone: &str) -> bool {
    matches!(
        tone,
        "slate" | "blue" | "green" | "amber" | "violet" | "rose" | "red" | "teal"
    )
}

pub(crate) fn validate(preferences: &UserPreferences) -> Result<(), &'static str> {
    if preferences
        .theme
        .as_deref()
        .is_some_and(|value| !matches!(value, "light" | "dark" | "system"))
    {
        return Err("theme must be light, dark, system, or unset");
    }
    if preferences.accent_color.as_deref().is_some_and(|value| {
        value.len() != 7
            || !value.starts_with('#')
            || !value[1..].bytes().all(|byte| byte.is_ascii_hexdigit())
    }) {
        return Err("accent color must be a six-digit hexadecimal color or unset");
    }
    if preferences
        .ui_scale_percent
        .is_some_and(|value| !(85..=160).contains(&value))
    {
        return Err("interface scale must be between 85 and 160 percent");
    }
    if preferences
        .font_size_px
        .is_some_and(|value| !(10..=32).contains(&value))
    {
        return Err("font size must be between 10 and 32 pixels");
    }
    if preferences
        .font_family
        .as_deref()
        .is_some_and(|family| !super::deployment::valid_font_family(family))
    {
        return Err("font family must be one of the workspace font choices or unset");
    }
    if preferences
        .radius
        .as_deref()
        .is_some_and(|radius| !super::deployment::valid_corner_style(radius))
    {
        return Err("corner style must be a supported shape or unset");
    }
    if preferences
        .font_scale_percent
        .is_some_and(|value| !(85..=200).contains(&value))
    {
        return Err("font scale must be between 85 and 200 percent");
    }
    if preferences
        .density
        .as_deref()
        .is_some_and(|value| !matches!(value, "compact" | "normal" | "comfortable"))
    {
        return Err("density must be compact, normal, comfortable, or unset");
    }
    if preferences
        .content_width
        .as_deref()
        .is_some_and(|value| !matches!(value, "standard" | "wide" | "full"))
    {
        return Err("content width must be standard, wide, full, or unset");
    }
    if preferences
        .auto_refresh_seconds
        .is_some_and(|value| value != 0 && !(10..=86_400).contains(&value))
    {
        return Err("automatic refresh must be off or between 10 seconds and 24 hours");
    }
    if preferences
        .notifications
        .digest
        .as_deref()
        .is_some_and(|value| !matches!(value, "immediate" | "daily" | "weekly" | "off"))
    {
        return Err("notification digest must be immediate, daily, weekly, off, or unset");
    }
    if preferences
        .notifications
        .sound_source
        .as_deref()
        .is_some_and(|value| !matches!(value, "default" | "custom"))
    {
        return Err("notification sound source must be default, custom, or unset");
    }
    if preferences.notifications.sound_volume > 100 {
        return Err("notification sound volume must be between 0 and 100");
    }
    // These are personal presentation references, never module access grants.
    // Bound the stored map and use stable IDs so renaming fields cannot retarget it.
    let valid_id = |id: &str| {
        !id.is_empty()
            && id.len() <= 80
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
    };
    if preferences.module_reading.len() > 256
        || preferences
            .module_reading
            .values()
            .map(|v| v.bold_fields.len() + v.columns.len())
            .sum::<usize>()
            > 8192
        || preferences.module_reading.iter().any(|(module, reading)| {
            !valid_id(module)
                || reading.bold_fields.len() > 1024
                || reading.bold_fields.iter().any(|id| !valid_id(id))
                || reading.bold_fields.iter().collect::<BTreeSet<_>>().len()
                    != reading.bold_fields.len()
                || reading.columns.len() > 1024
                || reading.columns.iter().any(|(id, column)| {
                    !valid_id(id)
                        || !matches!(column.style.as_str(), "text" | "badge")
                        || (column.tone != "auto" && !valid_status_tone(&column.tone))
                })
        })
    {
        return Err(
            "Invalid column appearance: use supported text/badge styles, palette colors and unique field IDs within the module/field limits.",
        );
    }
    for value in [
        preferences.notifications.quiet_hours_start.as_deref(),
        preferences.notifications.quiet_hours_end.as_deref(),
    ] {
        if value.is_some_and(|value| !valid_clock(value)) {
            return Err("quiet hours must use HH:MM in 24-hour time");
        }
    }
    Ok(())
}

pub(crate) fn notification_sound_type(
    mime_type: &str,
    file_name: &str,
) -> Option<(&'static str, &'static str)> {
    let mime = mime_type.trim().to_ascii_lowercase();
    let name = file_name.to_ascii_lowercase();
    match mime.as_str() {
        "audio/mpeg" | "audio/mp3" => Some(("mp3", "audio/mpeg")),
        "audio/wav" | "audio/x-wav" | "audio/wave" => Some(("wav", "audio/wav")),
        "audio/ogg" => Some(("ogg", "audio/ogg")),
        "audio/webm" => Some(("webm", "audio/webm")),
        "audio/mp4" | "audio/x-m4a" => Some(("m4a", "audio/mp4")),
        "audio/aac" => Some(("aac", "audio/aac")),
        _ if name.ends_with(".mp3") => Some(("mp3", "audio/mpeg")),
        _ if name.ends_with(".wav") => Some(("wav", "audio/wav")),
        _ if name.ends_with(".ogg") => Some(("ogg", "audio/ogg")),
        _ if name.ends_with(".webm") => Some(("webm", "audio/webm")),
        _ if name.ends_with(".m4a") => Some(("m4a", "audio/mp4")),
        _ if name.ends_with(".aac") => Some(("aac", "audio/aac")),
        _ => None,
    }
}

#[cfg(test)]
fn save_preferences_db(
    connection: &rusqlite::Connection,
    uid: &str,
    text: &str,
    expected_revision: Option<i64>,
) -> rusqlite::Result<(i64, i64)> {
    let tx =
        rusqlite::Transaction::new_unchecked(connection, rusqlite::TransactionBehavior::Immediate)?;
    let revision = tx
        .query_row(
            "SELECT revision FROM mx_user_preferences WHERE user_uid=?1",
            [uid],
            |r| r.get::<_, i64>(0),
        )
        .optional()?
        .unwrap_or(0);
    if expected_revision.is_some_and(|expected| expected != revision) {
        return Err(rusqlite::Error::InvalidParameterName(
            "MX_PREFERENCES_CONFLICT".into(),
        ));
    }
    let now = chrono::Utc::now().timestamp_millis();
    tx.execute("INSERT INTO mx_user_preferences(user_uid,revision,preferences_json,updated_at) VALUES(?1,1,?2,?3) ON CONFLICT(user_uid) DO UPDATE SET revision=mx_user_preferences.revision+1,preferences_json=excluded.preferences_json,updated_at=excluded.updated_at", params![uid,text,now])?;
    tx.commit()?;
    Ok((revision + 1, now))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn personal_reading_is_bounded_and_backwards_compatible() {
        let mut preferences: UserPreferences = serde_json::from_str(r#"{"theme":"dark"}"#).unwrap();
        assert!(preferences.module_reading.is_empty());
        preferences.font_size_px = Some(32);
        preferences.font_scale_percent = Some(200);
        preferences.module_reading.insert(
            "module-1".into(),
            ModuleReadingPreferences {
                bold_fields: vec!["field-1".into()],
                ..Default::default()
            },
        );
        assert!(validate(&preferences).is_ok());
        preferences.font_size_px = Some(33);
        assert!(validate(&preferences).is_err());
        preferences.font_size_px = Some(32);
        preferences
            .module_reading
            .get_mut("module-1")
            .unwrap()
            .bold_fields
            .push("field-1".into());
        assert!(
            validate(&preferences).is_err(),
            "Duplicate references rejected"
        );
        preferences
            .module_reading
            .get_mut("module-1")
            .unwrap()
            .bold_fields = vec!["field/<script>".into()];
        assert!(validate(&preferences).is_err());
    }

    #[test]
    fn column_appearance_is_bounded_safe_and_backwards_compatible() {
        let mut preferences: UserPreferences =
            serde_json::from_str(r#"{"module_reading":{"module-1":{"bold_fields":["field-1"]}}}"#)
                .unwrap();
        assert!(preferences.module_reading["module-1"].columns.is_empty());
        assert!(
            !serde_json::to_string(&preferences)
                .unwrap()
                .contains("columns")
        );
        let reading = preferences.module_reading.get_mut("module-1").unwrap();
        reading.columns.insert(
            "field-1".into(),
            ColumnPresentation {
                style: "badge".into(),
                tone: "blue".into(),
            },
        );
        assert!(validate(&preferences).is_ok());
        let encoded = serde_json::to_string(&preferences).unwrap();
        assert_eq!(
            serde_json::from_str::<UserPreferences>(&encoded).unwrap(),
            preferences
        );
        for (style, tone) in [
            ("html", "blue"),
            ("badge", "url(secret)"),
            ("text", "#ffffff"),
        ] {
            preferences
                .module_reading
                .get_mut("module-1")
                .unwrap()
                .columns
                .get_mut("field-1")
                .unwrap()
                .style = style.into();
            preferences
                .module_reading
                .get_mut("module-1")
                .unwrap()
                .columns
                .get_mut("field-1")
                .unwrap()
                .tone = tone.into();
            assert!(validate(&preferences).is_err());
        }
        assert!(
            serde_json::from_str::<ColumnPresentation>(
                r#"{"style":"badge","tone":"blue","css":"injected"}"#
            )
            .is_err()
        );
    }

    #[test]
    fn preference_revision_conflicts_cannot_overwrite_another_save_or_account() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection.execute_batch("CREATE TABLE users(uid TEXT PRIMARY KEY);INSERT INTO users VALUES('alice'),('bob');").unwrap();
        ensure_preferences_schema(&connection).unwrap();
        assert_eq!(
            save_preferences_db(&connection, "alice", r#"{"theme":"light"}"#, Some(0))
                .unwrap()
                .0,
            1
        );
        assert!(save_preferences_db(&connection, "alice", "{}", Some(0)).is_err());
        assert_eq!(
            save_preferences_db(&connection, "bob", "{}", Some(0))
                .unwrap()
                .0,
            1
        );
        let saved: String = connection
            .query_row(
                "SELECT preferences_json FROM mx_user_preferences WHERE user_uid='alice'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(saved, r#"{"theme":"light"}"#);
        assert_eq!(
            save_preferences_db(&connection, "alice", "{}", Some(1))
                .unwrap()
                .0,
            2
        );
    }

    #[test]
    fn validates_supported_preference_ranges() {
        let mut preferences = UserPreferences::default();
        assert!(preferences.notifications.sound_enabled);
        assert_eq!(
            preferences.notifications.sound_source.as_deref(),
            Some("default")
        );
        assert_eq!(preferences.notifications.sound_volume, 70);
        preferences.theme = Some("dark".to_string());
        preferences.accent_color = Some("#2563eb".to_string());
        preferences.ui_scale_percent = Some(100);
        preferences.font_size_px = Some(16);
        preferences.font_scale_percent = Some(110);
        assert!(validate(&preferences).is_ok());

        preferences.ui_scale_percent = Some(10);
        assert!(validate(&preferences).is_err());

        preferences.ui_scale_percent = Some(100);
        preferences.accent_color = Some("blue".to_string());
        assert!(validate(&preferences).is_err());
        preferences.accent_color = None;
        preferences.notifications.sound_source = Some("remote-url".to_string());
        assert!(validate(&preferences).is_err());
        preferences.notifications.sound_source = Some("custom".to_string());
        preferences.notifications.sound_volume = 101;
        assert!(validate(&preferences).is_err());
    }

    #[test]
    fn accepts_only_browser_audio_notification_formats() {
        assert_eq!(
            notification_sound_type("audio/mpeg", "sound.bin"),
            Some(("mp3", "audio/mpeg"))
        );
        assert_eq!(
            notification_sound_type("application/octet-stream", "sound.ogg"),
            Some(("ogg", "audio/ogg"))
        );
        assert_eq!(notification_sound_type("text/plain", "sound.txt"), None);
    }
}
