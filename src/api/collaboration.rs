#[cfg(test)]
use rusqlite::{OptionalExtension, params};
use serde::Deserialize;
#[cfg(test)]
use serde::Serialize;
#[cfg(test)]
use serde_json::Value;

#[cfg(test)]
use crate::api::{
    account::handler::ensure_profile_photo_schema, lifecycle::ensure_record_lifecycle_schema,
};
#[cfg(test)]
use crate::api::{modules::module_can_for_user, notifications::ensure_notification_schema};

#[cfg(test)]
type ChannelReadAdvance = (ChannelReadState, Vec<(String, String)>, bool, usize);

#[cfg(test)]
#[derive(Debug, Serialize)]
struct ChannelSummary {
    uid: String,
    kind: String,
    name: String,
    description: String,
    created_by: String,
    created_at: i64,
    role: String,
    notification_level: String,
    invite_policy: String,
    member_count: i64,
    unread_count: i64,
    last_message_at: Option<i64>,
    direct_user_uid: Option<String>,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct ChannelReadState {
    user_uid: String,
    user_name: String,
    last_read_at: i64,
    last_read_message_id: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct ChannelMember {
    user_uid: String,
    user_name: String,
    profile_photo_updated_at: Option<i64>,
    role: String,
    joined_at: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct MessageFile {
    uid: String,
    file_name: String,
    mime_type: String,
    size: i64,
    created_at: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct ChannelFile {
    uid: String,
    message_uid: String,
    file_name: String,
    mime_type: String,
    size: i64,
    created_at: i64,
    sender_uid: String,
    sender_name: String,
    message_created_at: i64,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct MessageRecordLink {
    uid: String,
    module_uid: String,
    module_name: String,
    singular_name: String,
    label: String,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct MessageReplyPreview {
    uid: String,
    sender_uid: String,
    sender_name: String,
    body: String,
    deleted_at: Option<i64>,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct ReactionUser {
    uid: String,
    name: String,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct MessageReaction {
    emoji: String,
    users: Vec<ReactionUser>,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct MessageMention {
    uid: String,
    name: String,
}

#[cfg(test)]
#[derive(Debug, Clone, Serialize)]
struct ChatMessage {
    uid: String,
    channel_uid: String,
    sender_uid: String,
    sender_name: String,
    sender_profile_photo_updated_at: Option<i64>,
    body: String,
    event_kind: Option<String>,
    reply_to_uid: Option<String>,
    reply_preview: Option<MessageReplyPreview>,
    created_at: i64,
    edited_at: Option<i64>,
    deleted_at: Option<i64>,
    sequence: i64,
    files: Vec<MessageFile>,
    record_links: Vec<MessageRecordLink>,
    drive_links: Vec<Value>,
    reactions: Vec<MessageReaction>,
    mentions: Vec<MessageMention>,
    pinned_at: Option<i64>,
    pinned_by_uid: Option<String>,
    pinned_by_name: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct CreateChannelRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub member_uids: Vec<String>,
    #[serde(default = "default_group_kind")]
    pub kind: String,
}

fn default_group_kind() -> String {
    "group".to_string()
}

#[derive(Debug, Deserialize)]
pub struct CreateDirectRequest {
    pub user_uid: String,
}

#[derive(Debug, Deserialize)]
pub struct SendMessageRequest {
    pub body: String,
    pub reply_to_uid: Option<String>,
    #[serde(default)]
    pub mention_uids: Vec<String>,
    #[serde(default)]
    pub record_uids: Vec<String>,
    pub operation_uid: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct EditMessageRequest {
    pub body: String,
}

#[derive(Debug, Deserialize)]
pub struct ToggleReactionRequest {
    pub emoji: String,
}

#[derive(Debug, Deserialize)]
pub struct AddMemberRequest {
    pub user_uid: String,
    #[serde(default = "default_member_role")]
    pub role: String,
}

#[derive(Debug, Deserialize)]
pub struct UpdateChannelRequest {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub invite_policy: Option<String>,
}

fn default_member_role() -> String {
    "member".to_string()
}

#[derive(Debug, Deserialize, Default)]
pub struct MessageQuery {
    pub before: Option<i64>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ChannelSearchQuery {
    pub message_uid: Option<String>,
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
}

#[derive(Debug, Deserialize, Default)]
pub struct ChannelFileQuery {
    #[serde(default)]
    pub q: String,
    pub limit: Option<usize>,
    pub offset: Option<usize>,
}

// Native conversation, Drive and call routes now own their PostgreSQL schemas.
// These SQLite initializers serve the retained regression oracles only.
#[cfg(test)]
pub(crate) fn ensure_collaboration_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    ensure_record_lifecycle_schema(connection)?;
    ensure_profile_photo_schema(connection)?;
    ensure_space_directory_schema(connection)?;
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_messages (
            uid           TEXT PRIMARY KEY NOT NULL,
            channel_uid   TEXT NOT NULL,
            sender_uid    TEXT NOT NULL,
            body          TEXT NOT NULL DEFAULT '',
            reply_to_uid  TEXT,
            created_at    INTEGER NOT NULL,
            edited_at     INTEGER,
            deleted_at    INTEGER,
            event_kind    TEXT,
            FOREIGN KEY(channel_uid) REFERENCES mx_channels(uid) ON DELETE CASCADE,
            FOREIGN KEY(sender_uid) REFERENCES users(uid) ON DELETE RESTRICT,
            FOREIGN KEY(reply_to_uid) REFERENCES mx_messages(uid) ON DELETE SET NULL
        );

        CREATE TABLE IF NOT EXISTS mx_message_files (
            uid          TEXT PRIMARY KEY NOT NULL,
            message_uid  TEXT NOT NULL,
            file_name    TEXT NOT NULL,
            mime_type    TEXT NOT NULL,
            size         INTEGER NOT NULL CHECK(size >= 0),
            object_key   TEXT NOT NULL UNIQUE,
            version_id   TEXT,
            created_at   INTEGER NOT NULL,
            deleted_at   INTEGER,
            FOREIGN KEY(message_uid) REFERENCES mx_messages(uid) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_message_mentions (
            message_uid TEXT NOT NULL,
            user_uid    TEXT NOT NULL,
            PRIMARY KEY(message_uid, user_uid),
            FOREIGN KEY(message_uid) REFERENCES mx_messages(uid) ON DELETE CASCADE,
            FOREIGN KEY(user_uid) REFERENCES users(uid) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_message_pins (
            message_uid TEXT PRIMARY KEY NOT NULL,
            channel_uid TEXT NOT NULL,
            pinned_by   TEXT NOT NULL,
            pinned_at   INTEGER NOT NULL,
            FOREIGN KEY(message_uid) REFERENCES mx_messages(uid) ON DELETE CASCADE,
            FOREIGN KEY(channel_uid) REFERENCES mx_channels(uid) ON DELETE CASCADE,
            FOREIGN KEY(pinned_by) REFERENCES users(uid) ON DELETE RESTRICT
        );

        CREATE TABLE IF NOT EXISTS mx_message_record_links (
            message_uid TEXT NOT NULL,
            record_uid  TEXT NOT NULL,
            PRIMARY KEY(message_uid, record_uid),
            FOREIGN KEY(message_uid) REFERENCES mx_messages(uid) ON DELETE CASCADE,
            FOREIGN KEY(record_uid) REFERENCES mx_records(uid) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_message_reactions (
            message_uid TEXT NOT NULL,
            user_uid    TEXT NOT NULL,
            emoji       TEXT NOT NULL,
            created_at  INTEGER NOT NULL,
            PRIMARY KEY(message_uid, user_uid, emoji),
            FOREIGN KEY(message_uid) REFERENCES mx_messages(uid) ON DELETE CASCADE,
            FOREIGN KEY(user_uid) REFERENCES users(uid) ON DELETE CASCADE
        );

        CREATE TABLE IF NOT EXISTS mx_message_drive_links (
            message_uid TEXT NOT NULL REFERENCES mx_messages(uid) ON DELETE CASCADE,
            item_uid TEXT NOT NULL,
            PRIMARY KEY(message_uid, item_uid)
        );

        CREATE INDEX IF NOT EXISTS idx_mx_channel_members_user ON mx_channel_members(user_uid, channel_uid);
        CREATE INDEX IF NOT EXISTS idx_mx_messages_channel_created ON mx_messages(channel_uid, created_at DESC);
        CREATE INDEX IF NOT EXISTS idx_mx_message_files_message ON mx_message_files(message_uid, created_at);
        CREATE INDEX IF NOT EXISTS idx_mx_message_reactions_message ON mx_message_reactions(message_uid, created_at);
        CREATE INDEX IF NOT EXISTS idx_mx_message_pins_channel ON mx_message_pins(channel_uid, pinned_at DESC);
        "#,
    )?;

    let has_invite_policy: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_channels') WHERE name = 'invite_policy')",
        [],
        |row| row.get(0),
    )?;
    if !has_invite_policy {
        connection.execute(
            "ALTER TABLE mx_channels ADD COLUMN invite_policy TEXT NOT NULL DEFAULT 'admins' CHECK(invite_policy IN ('owner','admins','members'))",
            [],
        )?;
    }

    // Databases created by earlier MX builds only have the timestamp marker.
    // Keep it for display, but use the message rowid for exact receipts so two
    // messages created in the same millisecond cannot share a read state.
    let has_exact_read_marker: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_channel_members') WHERE name = 'last_read_message_id')",
        [],
        |row| row.get(0),
    )?;
    if !has_exact_read_marker {
        connection.execute(
            "ALTER TABLE mx_channel_members ADD COLUMN last_read_message_id INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    let has_event_kind: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_messages') WHERE name = 'event_kind')",
        [],
        |row| row.get(0),
    )?;
    if !has_event_kind {
        connection.execute("ALTER TABLE mx_messages ADD COLUMN event_kind TEXT", [])?;
    }
    connection.execute(
        r#"
        UPDATE mx_channel_members
        SET last_read_message_id = COALESCE((
            SELECT MAX(message.rowid)
            FROM mx_messages message
            WHERE message.channel_uid = mx_channel_members.channel_uid
              AND message.created_at <= mx_channel_members.last_read_at
        ), 0)
        WHERE last_read_message_id = 0 AND last_read_at > 0
        "#,
        [],
    )?;
    Ok(())
}

/// Drive's space grants depend only on this directory, not message/record tables.
#[cfg(test)]
pub(crate) fn ensure_space_directory_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    connection.execute_batch(r#"
      CREATE TABLE IF NOT EXISTS mx_channels (
        uid TEXT PRIMARY KEY NOT NULL,kind TEXT NOT NULL CHECK(kind IN ('channel','group','direct')),
        name TEXT NOT NULL,description TEXT NOT NULL DEFAULT '',direct_key TEXT UNIQUE,
        created_by TEXT NOT NULL REFERENCES users(uid) ON DELETE RESTRICT,created_at INTEGER NOT NULL,
        archived_at INTEGER,invite_policy TEXT NOT NULL DEFAULT 'admins' CHECK(invite_policy IN ('owner','admins','members')));
      CREATE TABLE IF NOT EXISTS mx_channel_members (
        channel_uid TEXT NOT NULL REFERENCES mx_channels(uid) ON DELETE CASCADE,
        user_uid TEXT NOT NULL REFERENCES users(uid) ON DELETE CASCADE,
        role TEXT NOT NULL DEFAULT 'member' CHECK(role IN ('owner','admin','member')),
        notification_level TEXT NOT NULL DEFAULT 'all' CHECK(notification_level IN ('all','mentions','muted')),
        joined_at INTEGER NOT NULL,last_read_at INTEGER NOT NULL DEFAULT 0,last_read_message_id INTEGER NOT NULL DEFAULT 0,
        PRIMARY KEY(channel_uid,user_uid));
      CREATE INDEX IF NOT EXISTS idx_mx_channel_members_user ON mx_channel_members(user_uid,channel_uid);
    "#)
}

#[cfg(test)]
fn clean_message_text(value: &str, maximum: usize) -> String {
    value
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .chars()
        .filter(|character| *character == '\n' || *character == '\t' || !character.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(maximum)
        .collect()
}

#[cfg(test)]
fn like_pattern(value: &str) -> String {
    format!(
        "%{}%",
        value
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

pub(crate) fn safe_component(value: &str, fallback: &str) -> String {
    let value = value
        .trim()
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() || matches!(character, '.' | '-' | '_') {
                character
            } else {
                '_'
            }
        })
        .collect::<String>();
    let value = value.trim_matches(['.', '-', '_']).to_string();
    if value.is_empty() {
        fallback.to_string()
    } else {
        value
    }
}

#[cfg(test)]
fn member_role(
    connection: &rusqlite::Connection,
    channel_uid: &str,
    user_uid: &str,
) -> rusqlite::Result<Option<String>> {
    connection
        .query_row(
            "SELECT role FROM mx_channel_members WHERE channel_uid = ?1 AND user_uid = ?2",
            params![channel_uid, user_uid],
            |row| row.get(0),
        )
        .optional()
}

pub(crate) fn validate_member_save_permission(
    actor_role: &str,
    requested_role: &str,
    existing_role: Option<&str>,
) -> Result<(), &'static str> {
    if !matches!(actor_role, "owner" | "admin" | "member") {
        return Err("space membership is required");
    }
    if existing_role == Some("owner") {
        return Err("the space owner role cannot be changed");
    }
    if existing_role.is_some() && actor_role != "owner" {
        return Err("only the space owner can change existing member access");
    }
    if requested_role == "owner" {
        if actor_role != "owner" {
            return Err("only the current owner can transfer space ownership");
        }
        if existing_role.is_none() {
            return Err("add the person as a member before transferring ownership");
        }
    }
    if requested_role == "admin" && actor_role != "owner" {
        return Err("only the owner can assign space administrators");
    }
    if actor_role == "member" && requested_role != "member" {
        return Err("space members can only add standard members");
    }
    Ok(())
}

pub(crate) fn validate_member_remove_permission(
    actor_uid: &str,
    target_uid: &str,
    actor_role: &str,
    target_role: &str,
) -> Result<(), &'static str> {
    if actor_uid == target_uid {
        return if target_role == "owner" {
            Err("the space owner must transfer ownership before leaving")
        } else {
            Ok(())
        };
    }
    if !matches!(actor_role, "owner" | "admin") {
        return Err("space administrator access is required");
    }
    if target_role == "owner" {
        return Err("the space owner cannot be removed");
    }
    if actor_role != "owner" && target_role == "admin" {
        return Err("only the owner can remove a space administrator");
    }
    Ok(())
}

pub(crate) fn can_invite_member(actor_role: &str, invite_policy: &str) -> bool {
    match invite_policy {
        "owner" => actor_role == "owner",
        "admins" => matches!(actor_role, "owner" | "admin"),
        "members" => matches!(actor_role, "owner" | "admin" | "member"),
        _ => false,
    }
}

pub(crate) fn can_pin_message(channel_kind: &str, actor_role: &str) -> bool {
    channel_kind == "direct" || matches!(actor_role, "owner" | "admin")
}

// Membership checks and their mutations share one writer turn and transaction.
// Never hold this turn while delivering events or transferring file contents.

#[cfg(test)]
fn channel_members(
    connection: &rusqlite::Connection,
    channel_uid: &str,
) -> rusqlite::Result<Vec<(String, String)>> {
    let mut statement = connection.prepare(
        "SELECT user_uid, notification_level FROM mx_channel_members WHERE channel_uid = ?1",
    )?;
    statement
        .query_map(params![channel_uid], |row| Ok((row.get(0)?, row.get(1)?)))?
        .collect()
}

#[cfg(test)]
fn channel_member_details(
    connection: &rusqlite::Connection,
    channel_uid: &str,
) -> rusqlite::Result<Vec<ChannelMember>> {
    let mut statement = connection.prepare(
        r#"
        SELECT member.user_uid, user.name, photo.updated_at, member.role, member.joined_at
        FROM mx_channel_members member
        JOIN users user ON user.uid = member.user_uid
        LEFT JOIN mx_user_profile_photos photo ON photo.user_uid = member.user_uid
        WHERE member.channel_uid = ?1
        ORDER BY
            CASE member.role WHEN 'owner' THEN 0 WHEN 'admin' THEN 1 ELSE 2 END,
            user.name COLLATE NOCASE,
            member.user_uid
        "#,
    )?;
    statement
        .query_map(params![channel_uid], |row| {
            Ok(ChannelMember {
                user_uid: row.get(0)?,
                user_name: row.get(1)?,
                profile_photo_updated_at: row.get(2)?,
                role: row.get(3)?,
                joined_at: row.get(4)?,
            })
        })?
        .collect()
}

#[cfg(test)]
fn advance_channel_read(
    connection: &rusqlite::Connection,
    channel_uid: &str,
    user_uid: &str,
) -> rusqlite::Result<ChannelReadAdvance> {
    ensure_collaboration_schema(connection)?;
    ensure_notification_schema(connection)?;
    let transaction =
        rusqlite::Transaction::new_unchecked(connection, rusqlite::TransactionBehavior::Immediate)?;
    let (latest_message_id, latest_message_at): (i64, i64) = transaction.query_row(
        "SELECT COALESCE(MAX(rowid), 0), COALESCE(MAX(created_at), 0) FROM mx_messages WHERE channel_uid = ?1",
        params![channel_uid],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )?;
    let changed = transaction.execute(
        r#"
        UPDATE mx_channel_members
        SET last_read_at = MAX(last_read_at, ?1), last_read_message_id = ?2
        WHERE channel_uid = ?3 AND user_uid = ?4 AND last_read_message_id < ?2
        "#,
        params![latest_message_at, latest_message_id, channel_uid, user_uid],
    )? > 0;
    let state = transaction.query_row(
        r#"
        SELECT member.user_uid, user.name, member.last_read_at, member.last_read_message_id
        FROM mx_channel_members member
        JOIN users user ON user.uid = member.user_uid
        WHERE member.channel_uid = ?1 AND member.user_uid = ?2
        "#,
        params![channel_uid, user_uid],
        |row| {
            Ok(ChannelReadState {
                user_uid: row.get(0)?,
                user_name: row.get(1)?,
                last_read_at: row.get(2)?,
                last_read_message_id: row.get(3)?,
            })
        },
    )?;
    let members = if changed {
        channel_members(&transaction, channel_uid)?
    } else {
        Vec::new()
    };
    let notifications_read = transaction.execute(
        r#"
        UPDATE mx_notifications
        SET read_at = COALESCE(read_at, ?1)
        WHERE recipient_uid = ?2
          AND target_type = 'channel'
          AND target_uid = ?3
          AND read_at IS NULL
          AND (kind LIKE 'message.%' OR kind LIKE 'mention.%' OR kind LIKE 'file.%')
        "#,
        params![chrono::Utc::now().timestamp_millis(), user_uid, channel_uid],
    )?;
    transaction.commit()?;
    Ok((state, members, changed, notifications_read))
}

#[cfg(test)]
fn load_files(
    connection: &rusqlite::Connection,
    message_uid: &str,
) -> rusqlite::Result<Vec<MessageFile>> {
    let mut statement = connection.prepare(
        "SELECT uid, file_name, mime_type, size, created_at FROM mx_message_files WHERE message_uid = ?1 AND deleted_at IS NULL ORDER BY created_at",
    )?;
    statement
        .query_map(params![message_uid], |row| {
            Ok(MessageFile {
                uid: row.get(0)?,
                file_name: row.get(1)?,
                mime_type: row.get(2)?,
                size: row.get(3)?,
                created_at: row.get(4)?,
            })
        })?
        .collect()
}

#[cfg(test)]
fn load_record_links(
    connection: &rusqlite::Connection,
    message_uid: &str,
    user_uid: &str,
    access_level: i64,
) -> rusqlite::Result<Vec<MessageRecordLink>> {
    crate::api::mx::privacy::ensure(connection)?;
    let scope = crate::api::mx::privacy::field_sql("field", "record", user_uid, access_level);
    let rows = crate::api::mx::privacy::record_sql("record", user_uid, access_level);
    let mut statement = connection.prepare(&format!(
        r#"
        SELECT
            record.uid,
            record.module_uid,
            module.name,
            module.singular_name,
            COALESCE((
                SELECT CASE field.field_type
                    WHEN 'integer' THEN CAST(value.value_integer AS TEXT)
                    WHEN 'auto_number' THEN CAST(value.value_integer AS TEXT)
                    WHEN 'decimal' THEN CAST(value.value_real AS TEXT)
                    WHEN 'formula' THEN COALESCE(value.value_text,CAST(value.value_real AS TEXT))
                    WHEN 'boolean' THEN CASE value.value_boolean WHEN 1 THEN 'Yes' ELSE 'No' END
                    ELSE NULLIF(TRIM(value.value_text), '')
                END
                FROM mx_record_values value
                JOIN mx_fields field ON field.uid = value.field_uid
                WHERE value.record_uid = record.uid
                  AND field.active = 1 AND {scope}
                  AND field.field_type <> 'attachments'
                ORDER BY field.position, field.rowid
                LIMIT 1
            ), record.uid)
        FROM mx_message_record_links link
        JOIN mx_records record ON record.uid = link.record_uid
        JOIN mx_modules module ON module.uid = record.module_uid
        WHERE link.message_uid = ?1 AND {rows}
        ORDER BY module.name COLLATE NOCASE, record.rowid
        "#,
    ))?;
    let candidates = statement
        .query_map(params![message_uid], |row| {
            Ok(MessageRecordLink {
                uid: row.get(0)?,
                module_uid: row.get(1)?,
                module_name: row.get(2)?,
                singular_name: row.get(3)?,
                label: row.get(4)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(statement);

    candidates
        .into_iter()
        .filter_map(|record| {
            match module_can_for_user(
                connection,
                &record.module_uid,
                user_uid,
                access_level,
                "read",
            ) {
                Ok(true) => Some(Ok(record)),
                Ok(false) => None,
                Err(error) => Some(Err(error)),
            }
        })
        .collect()
}

#[cfg(test)]
fn load_message(
    connection: &rusqlite::Connection,
    uid: &str,
    user_uid: &str,
    access_level: i64,
) -> rusqlite::Result<ChatMessage> {
    let mut message = connection.query_row(
        r#"
        SELECT m.uid, m.channel_uid, m.sender_uid, u.name, photo.updated_at,
               m.body, m.reply_to_uid, m.created_at, m.edited_at, m.deleted_at, m.rowid,
               pin.pinned_at, pin.pinned_by, pin_user.name, m.event_kind
        FROM mx_messages m
        JOIN users u ON u.uid = m.sender_uid
        LEFT JOIN mx_user_profile_photos photo ON photo.user_uid = m.sender_uid
        LEFT JOIN mx_message_pins pin ON pin.message_uid = m.uid
        LEFT JOIN users pin_user ON pin_user.uid = pin.pinned_by
        WHERE m.uid = ?1
        "#,
        params![uid],
        |row| {
            Ok(ChatMessage {
                uid: row.get(0)?,
                channel_uid: row.get(1)?,
                sender_uid: row.get(2)?,
                sender_name: row.get(3)?,
                sender_profile_photo_updated_at: row.get(4)?,
                body: row.get(5)?,
                event_kind: row.get(14)?,
                reply_to_uid: row.get(6)?,
                reply_preview: None,
                created_at: row.get(7)?,
                edited_at: row.get(8)?,
                deleted_at: row.get(9)?,
                sequence: row.get(10)?,
                files: Vec::new(),
                record_links: Vec::new(),
                drive_links: Vec::new(),
                reactions: Vec::new(),
                mentions: Vec::new(),
                pinned_at: row.get(11)?,
                pinned_by_uid: row.get(12)?,
                pinned_by_name: row.get(13)?,
            })
        },
    )?;
    if message.deleted_at.is_some() {
        message.body.clear();
    } else {
        if let Some(reply_uid) = message.reply_to_uid.as_deref() {
            message.reply_preview = connection
                .query_row(
                    r#"
                    SELECT parent.uid, parent.sender_uid, sender.name, parent.body, parent.deleted_at
                    FROM mx_messages parent
                    JOIN users sender ON sender.uid = parent.sender_uid
                    WHERE parent.uid = ?1 AND parent.channel_uid = ?2
                    "#,
                    params![reply_uid, message.channel_uid],
                    |row| {
                        Ok(MessageReplyPreview {
                            uid: row.get(0)?,
                            sender_uid: row.get(1)?,
                            sender_name: row.get(2)?,
                            body: row.get(3)?,
                            deleted_at: row.get(4)?,
                        })
                    },
                )
                .optional()?;
            if let Some(preview) = message.reply_preview.as_mut()
                && preview.deleted_at.is_some()
            {
                preview.body.clear();
            }
        }
        message.files = load_files(connection, uid)?;
        message.record_links = load_record_links(connection, uid, user_uid, access_level)?;
        message.drive_links = crate::api::drive::message_links(connection, uid, user_uid)?;
        message.reactions = load_reactions(connection, uid)?;
        message.mentions = load_mentions(connection, uid)?;
    }
    Ok(message)
}

#[cfg(test)]
fn load_pinned_messages(
    connection: &rusqlite::Connection,
    channel_uid: &str,
    user_uid: &str,
    access_level: i64,
) -> rusqlite::Result<Vec<ChatMessage>> {
    let mut statement = connection.prepare(
        "SELECT message_uid FROM mx_message_pins WHERE channel_uid = ?1 ORDER BY pinned_at DESC LIMIT 100",
    )?;
    let ids = statement
        .query_map(params![channel_uid], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.iter()
        .map(|uid| load_message(connection, uid, user_uid, access_level))
        .collect()
}

#[cfg(test)]
fn load_mentions(
    connection: &rusqlite::Connection,
    message_uid: &str,
) -> rusqlite::Result<Vec<MessageMention>> {
    let mut statement = connection.prepare(
        r#"
        SELECT mention.user_uid, user.name
        FROM mx_message_mentions mention
        JOIN users user ON user.uid = mention.user_uid
        WHERE mention.message_uid = ?1
        ORDER BY user.name COLLATE NOCASE, mention.rowid
        "#,
    )?;
    statement
        .query_map(params![message_uid], |row| {
            Ok(MessageMention {
                uid: row.get(0)?,
                name: row.get(1)?,
            })
        })?
        .collect()
}

#[cfg(test)]
fn load_reactions(
    connection: &rusqlite::Connection,
    message_uid: &str,
) -> rusqlite::Result<Vec<MessageReaction>> {
    let mut statement = connection.prepare(
        r#"
        SELECT reaction.emoji, reaction.user_uid, user.name
        FROM mx_message_reactions reaction
        JOIN users user ON user.uid = reaction.user_uid
        WHERE reaction.message_uid = ?1
        ORDER BY reaction.created_at, reaction.rowid
        "#,
    )?;
    let rows = statement
        .query_map(params![message_uid], |row| {
            Ok((
                row.get::<_, String>(0)?,
                ReactionUser {
                    uid: row.get(1)?,
                    name: row.get(2)?,
                },
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    let mut reactions: Vec<MessageReaction> = Vec::new();
    for (emoji, user) in rows {
        if let Some(reaction) = reactions
            .iter_mut()
            .find(|reaction| reaction.emoji == emoji)
        {
            reaction.users.push(user);
        } else {
            reactions.push(MessageReaction {
                emoji,
                users: vec![user],
            });
        }
    }
    Ok(reactions)
}

#[cfg(test)]
fn search_channel_messages_db(
    connection: &rusqlite::Connection,
    channel_uid: &str,
    user_uid: &str,
    access_level: i64,
    needle: &str,
    limit: i64,
) -> rusqlite::Result<Vec<ChatMessage>> {
    let pattern = like_pattern(needle);
    let mut statement = connection.prepare(
        r#"
        SELECT DISTINCT message.uid, message.rowid
        FROM mx_messages message
        LEFT JOIN mx_message_files file
          ON file.message_uid = message.uid AND file.deleted_at IS NULL
        WHERE message.channel_uid = ?1
          AND message.deleted_at IS NULL
          AND (
            LOWER(message.body) LIKE LOWER(?2) ESCAPE '\'
            OR LOWER(COALESCE(file.file_name, '')) LIKE LOWER(?2) ESCAPE '\'
          )
        ORDER BY message.rowid DESC
        LIMIT ?3
        "#,
    )?;
    let ids = statement
        .query_map(params![channel_uid, pattern, limit], |row| {
            row.get::<_, String>(0)
        })?
        .collect::<Result<Vec<_>, _>>()?;
    ids.iter()
        .map(|uid| load_message(connection, uid, user_uid, access_level))
        .collect()
}

#[cfg(test)]
fn channel_files_db(
    connection: &rusqlite::Connection,
    channel_uid: &str,
    needle: &str,
    limit: i64,
    offset: i64,
) -> rusqlite::Result<(Vec<ChannelFile>, i64)> {
    let pattern = like_pattern(needle);
    let total = connection.query_row(
        r#"
        SELECT COUNT(*)
        FROM mx_message_files file
        JOIN mx_messages message ON message.uid = file.message_uid
        WHERE message.channel_uid = ?1
          AND message.deleted_at IS NULL
          AND file.deleted_at IS NULL
          AND (?2 = '' OR LOWER(file.file_name) LIKE LOWER(?3) ESCAPE '\')
        "#,
        params![channel_uid, needle, pattern],
        |row| row.get::<_, i64>(0),
    )?;
    let mut statement = connection.prepare(
        r#"
        SELECT file.uid, file.message_uid, file.file_name, file.mime_type,
               file.size, file.created_at, message.sender_uid, user.name,
               message.created_at
        FROM mx_message_files file
        JOIN mx_messages message ON message.uid = file.message_uid
        JOIN users user ON user.uid = message.sender_uid
        WHERE message.channel_uid = ?1
          AND message.deleted_at IS NULL
          AND file.deleted_at IS NULL
          AND (?2 = '' OR LOWER(file.file_name) LIKE LOWER(?3) ESCAPE '\')
        ORDER BY file.created_at DESC, file.rowid DESC
        LIMIT ?4 OFFSET ?5
        "#,
    )?;
    let files = statement
        .query_map(
            params![channel_uid, needle, pattern, limit, offset],
            |row| {
                Ok(ChannelFile {
                    uid: row.get(0)?,
                    message_uid: row.get(1)?,
                    file_name: row.get(2)?,
                    mime_type: row.get(3)?,
                    size: row.get(4)?,
                    created_at: row.get(5)?,
                    sender_uid: row.get(6)?,
                    sender_name: row.get(7)?,
                    message_created_at: row.get(8)?,
                })
            },
        )?
        .collect::<Result<Vec<_>, _>>()?;
    Ok((files, total))
}

#[cfg(test)]
fn tombstone_message(
    connection: &rusqlite::Connection,
    message_uid: &str,
    deleted_at: i64,
) -> rusqlite::Result<usize> {
    connection.execute(
        "UPDATE mx_messages SET deleted_at = ?1 WHERE uid = ?2 AND deleted_at IS NULL",
        params![deleted_at, message_uid],
    )
}

#[cfg(test)]
fn list_channels_db(
    connection: &rusqlite::Connection,
    user_uid: &str,
) -> rusqlite::Result<Vec<ChannelSummary>> {
    let mut statement = connection.prepare(
        r#"
        SELECT c.uid, c.kind,
               CASE WHEN c.kind = 'direct' THEN COALESCE(other.name, c.name) ELSE c.name END,
               c.description, c.created_by, c.created_at, mine.role, mine.notification_level,
               c.invite_policy,
               (SELECT COUNT(*) FROM mx_channel_members count_members WHERE count_members.channel_uid = c.uid),
               (SELECT COUNT(*) FROM mx_messages unread WHERE unread.channel_uid = c.uid AND unread.rowid > mine.last_read_message_id AND unread.sender_uid <> ?1),
               (SELECT MAX(created_at) FROM mx_messages latest WHERE latest.channel_uid = c.uid),
               other.uid
        FROM mx_channel_members mine
        JOIN mx_channels c ON c.uid = mine.channel_uid
        LEFT JOIN mx_channel_members other_member ON c.kind = 'direct' AND other_member.channel_uid = c.uid AND other_member.user_uid <> ?1
        LEFT JOIN users other ON other.uid = other_member.user_uid
        WHERE mine.user_uid = ?1 AND c.archived_at IS NULL
        ORDER BY COALESCE((SELECT MAX(created_at) FROM mx_messages latest WHERE latest.channel_uid = c.uid), c.created_at) DESC
        "#,
    )?;
    statement
        .query_map(params![user_uid], |row| {
            Ok(ChannelSummary {
                uid: row.get(0)?,
                kind: row.get(1)?,
                name: row.get(2)?,
                description: row.get(3)?,
                created_by: row.get(4)?,
                created_at: row.get(5)?,
                role: row.get(6)?,
                notification_level: row.get(7)?,
                invite_policy: row.get(8)?,
                member_count: row.get(9)?,
                unread_count: row.get(10)?,
                last_message_at: row.get(11)?,
                direct_user_uid: row.get(12)?,
            })
        })?
        .collect::<Result<Vec<_>, _>>()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn regular_space_members_can_invite_standard_members_only() {
        assert_eq!(
            validate_member_save_permission("member", "member", None),
            Ok(())
        );
        assert_eq!(
            validate_member_save_permission("member", "admin", None),
            Err("only the owner can assign space administrators")
        );
        assert_eq!(
            validate_member_save_permission("member", "member", Some("member")),
            Err("only the space owner can change existing member access")
        );
    }

    #[test]
    fn space_owners_retain_role_management_authority() {
        assert_eq!(
            validate_member_save_permission("owner", "admin", None),
            Ok(())
        );
        assert_eq!(
            validate_member_save_permission("owner", "member", Some("owner")),
            Err("the space owner role cannot be changed")
        );
    }

    #[test]
    fn invitation_policy_is_enforced_for_each_space_role() {
        assert!(can_invite_member("owner", "owner"));
        assert!(!can_invite_member("admin", "owner"));
        assert!(can_invite_member("admin", "admins"));
        assert!(!can_invite_member("member", "admins"));
        assert!(can_invite_member("member", "members"));
        assert!(!can_invite_member("member", "unexpected"));
    }

    #[test]
    fn ownership_transfer_requires_the_current_owner_and_an_existing_member() {
        assert_eq!(
            validate_member_save_permission("owner", "owner", Some("member")),
            Ok(())
        );
        assert_eq!(
            validate_member_save_permission("admin", "owner", Some("member")),
            Err("only the space owner can change existing member access")
        );
        assert_eq!(
            validate_member_save_permission("owner", "owner", None),
            Err("add the person as a member before transferring ownership")
        );
    }

    #[test]
    fn leave_and_kick_permissions_preserve_the_owner_and_admin_boundary() {
        assert_eq!(
            validate_member_remove_permission("member-1", "member-1", "member", "member"),
            Ok(())
        );
        assert_eq!(
            validate_member_remove_permission("owner", "owner", "owner", "owner"),
            Err("the space owner must transfer ownership before leaving")
        );
        assert_eq!(
            validate_member_remove_permission("admin", "member", "admin", "member"),
            Ok(())
        );
        assert_eq!(
            validate_member_remove_permission("admin-1", "admin-2", "admin", "admin"),
            Err("only the owner can remove a space administrator")
        );
        assert_eq!(
            validate_member_remove_permission("member-1", "member-2", "member", "member"),
            Err("space administrator access is required")
        );
    }

    #[test]
    fn pin_permissions_match_direct_and_space_moderation_rules() {
        assert!(can_pin_message("direct", "member"));
        assert!(can_pin_message("group", "owner"));
        assert!(can_pin_message("channel", "admin"));
        assert!(!can_pin_message("group", "member"));
    }

    #[test]
    fn existing_channel_schema_receives_private_invitation_default() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                CREATE TABLE mx_channels (
                    uid TEXT PRIMARY KEY NOT NULL,
                    kind TEXT NOT NULL,
                    name TEXT NOT NULL,
                    description TEXT NOT NULL DEFAULT '',
                    direct_key TEXT UNIQUE,
                    created_by TEXT NOT NULL,
                    created_at INTEGER NOT NULL,
                    archived_at INTEGER
                );
                "#,
            )
            .unwrap();

        ensure_collaboration_schema(&connection).unwrap();
        let has_invite_policy: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_channels') WHERE name='invite_policy')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(has_invite_policy);
    }

    #[test]
    fn message_cleanup_preserves_line_breaks_but_rejects_other_controls() {
        let cleaned = clean_message_text(
            "  Email: admin@example.test\r\nPassword:\tsecret\u{0000}\rNext line  ",
            20_000,
        );

        assert_eq!(
            cleaned,
            "Email: admin@example.test\nPassword:\tsecret\nNext line"
        );
        assert!(!cleaned.contains('\0'));
    }

    #[test]
    fn message_reactions_are_grouped_with_the_accounts_that_reacted() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('sender','Sender'),('reader','Reader');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('channel','group','Operations','','sender',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at)
                VALUES ('channel','sender','owner','all',1000),('channel','reader','member','all',1000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('message','channel','sender','Ready for review',2000);
                INSERT INTO mx_message_reactions(message_uid,user_uid,emoji,created_at)
                VALUES ('message','sender','👍',2100),('message','reader','👍',2200),('message','reader','🎉',2300);
                "#,
            )
            .unwrap();

        let message = load_message(&connection, "message", "", 0).unwrap();

        assert_eq!(message.reactions.len(), 2);
        assert_eq!(message.reactions[0].emoji, "👍");
        assert_eq!(message.reactions[0].users.len(), 2);
        assert_eq!(message.reactions[1].emoji, "🎉");
        assert_eq!(message.reactions[1].users[0].name, "Reader");
    }

    #[test]
    fn message_mentions_are_returned_with_their_account_names() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('sender','Sender'),('reader','Glayde John Mendoza');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('channel','group','Operations','','sender',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at)
                VALUES ('channel','sender','owner','all',1000),('channel','reader','member','mentions',1000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('message','channel','sender','@Glayde John Mendoza please review this',2000);
                INSERT INTO mx_message_mentions(message_uid,user_uid)
                VALUES ('message','reader');
                "#,
            )
            .unwrap();

        let message = load_message(&connection, "message", "", 0).unwrap();

        assert_eq!(message.mentions.len(), 1);
        assert_eq!(message.mentions[0].uid, "reader");
        assert_eq!(message.mentions[0].name, "Glayde John Mendoza");
    }

    #[test]
    fn pinned_messages_return_pin_actor_and_channel_index() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('sender','Sender'),('owner','Space Owner');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('channel','group','Operations','','owner',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at)
                VALUES ('channel','owner','owner','all',1000),('channel','sender','member','all',1000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('message','channel','sender','Final release checklist',2000);
                INSERT INTO mx_message_pins(message_uid,channel_uid,pinned_by,pinned_at)
                VALUES ('message','channel','owner',2500);
                "#,
            )
            .unwrap();

        let message = load_message(&connection, "message", "", 0).unwrap();
        assert_eq!(message.pinned_at, Some(2500));
        assert_eq!(message.pinned_by_uid.as_deref(), Some("owner"));
        assert_eq!(message.pinned_by_name.as_deref(), Some("Space Owner"));

        let pinned = load_pinned_messages(&connection, "channel", "", 0).unwrap();
        assert_eq!(pinned.len(), 1);
        assert_eq!(pinned[0].uid, "message");
    }

    #[test]
    fn read_markers_migrate_and_distinguish_same_millisecond_messages() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                CREATE TABLE mx_channel_members (
                    channel_uid TEXT NOT NULL,
                    user_uid TEXT NOT NULL,
                    role TEXT NOT NULL DEFAULT 'member',
                    notification_level TEXT NOT NULL DEFAULT 'all',
                    joined_at INTEGER NOT NULL,
                    last_read_at INTEGER NOT NULL DEFAULT 0,
                    PRIMARY KEY(channel_uid, user_uid)
                );
                "#,
            )
            .unwrap();

        ensure_collaboration_schema(&connection).unwrap();
        ensure_notification_schema(&connection).unwrap();
        let exact_marker_exists: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM pragma_table_info('mx_channel_members') WHERE name = 'last_read_message_id')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(exact_marker_exists);

        connection
            .execute_batch(
                r#"
                INSERT INTO users(uid,name) VALUES ('sender','Sender'),('reader','Reader');
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('channel','direct','Direct message','','sender',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at,last_read_at)
                VALUES ('channel','sender','member','all',1000,0),('channel','reader','member','all',1000,0);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('message-1','channel','sender','First',2000),('message-2','channel','sender','Second',2000);
                INSERT INTO mx_notifications(uid,recipient_uid,kind,title,target_type,target_uid,data_json,created_at)
                VALUES ('notification-1','reader','message.created','New message','channel','channel','{}',2000);
                "#,
            )
            .unwrap();

        let (state, members, changed, notifications_read) =
            advance_channel_read(&connection, "channel", "reader").unwrap();
        assert!(changed);
        assert_eq!(members.len(), 2);
        assert_eq!(state.last_read_message_id, 2);
        assert_eq!(state.last_read_at, 2000);
        assert_eq!(notifications_read, 1);
        let notification_read_at: Option<i64> = connection
            .query_row(
                "SELECT read_at FROM mx_notifications WHERE uid='notification-1'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(notification_read_at.is_some());

        let (_, members, changed, notifications_read) =
            advance_channel_read(&connection, "channel", "reader").unwrap();
        assert!(!changed);
        assert!(members.is_empty());
        assert_eq!(notifications_read, 0);

        connection
            .execute(
                "INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at) VALUES ('message-3','channel','sender','Third',2000)",
                [],
            )
            .unwrap();
        let unread: i64 = connection
            .query_row(
                "SELECT COUNT(*) FROM mx_messages WHERE channel_uid='channel' AND rowid > ?1 AND sender_uid <> 'reader'",
                params![state.last_read_message_id],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(unread, 1);
    }

    #[test]
    fn deleting_a_message_retains_its_content_but_exposes_only_a_tombstone() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('sender','Sender');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('channel','direct','Direct message','','sender',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at)
                VALUES ('channel','sender','member','all',1000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('message','channel','sender','Retained for audit',2000);
                "#,
            )
            .unwrap();

        assert_eq!(tombstone_message(&connection, "message", 3000).unwrap(), 1);
        assert_eq!(tombstone_message(&connection, "message", 4000).unwrap(), 0);
        let stored_body: String = connection
            .query_row(
                "SELECT body FROM mx_messages WHERE uid='message'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(stored_body, "Retained for audit");

        let exposed = load_message(&connection, "message", "", 0).unwrap();
        assert!(exposed.body.is_empty());
        assert_eq!(exposed.deleted_at, Some(3000));
        assert!(exposed.files.is_empty());
        assert!(exposed.record_links.is_empty());
    }

    #[test]
    fn channel_search_and_file_index_cover_complete_active_history() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('owner','Space Owner'),('member','Space Member');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('space','group','Operations','Shared work','owner',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,notification_level,joined_at)
                VALUES ('space','owner','owner','all',1000),('space','member','member','all',1001);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES
                    ('message-body','space','owner','Quarterly operations review',2000),
                    ('message-file','space','member','Please review the attachment',3000),
                    ('message-deleted','space','owner','Quarterly deleted item',4000);
                UPDATE mx_messages SET deleted_at=5000 WHERE uid='message-deleted';
                INSERT INTO mx_message_files(uid,message_uid,file_name,mime_type,size,object_key,created_at)
                VALUES
                    ('file-plan','message-file','Quarterly 100% Plan.docx','application/vnd.openxmlformats-officedocument.wordprocessingml.document',1024,'object-plan',3100),
                    ('file-notes','message-body','Meeting notes.pdf','application/pdf',2048,'object-notes',2100),
                    ('file-deleted','message-deleted','Quarterly hidden.pdf','application/pdf',512,'object-hidden',4100);
                "#,
            )
            .unwrap();

        let matches =
            search_channel_messages_db(&connection, "space", "", 0, "quarterly", 50).unwrap();
        assert_eq!(matches.len(), 2);
        assert!(matches.iter().any(|message| message.uid == "message-body"));
        assert!(matches.iter().any(|message| message.uid == "message-file"));
        assert!(
            !matches
                .iter()
                .any(|message| message.uid == "message-deleted")
        );

        let literal_percent =
            search_channel_messages_db(&connection, "space", "", 0, "100%", 50).unwrap();
        assert_eq!(literal_percent.len(), 1);
        assert_eq!(literal_percent[0].uid, "message-file");

        let (first_page, total) = channel_files_db(&connection, "space", "", 1, 0).unwrap();
        assert_eq!(total, 2);
        assert_eq!(first_page.len(), 1);
        assert_eq!(first_page[0].file_name, "Quarterly 100% Plan.docx");

        let (filtered, filtered_total) =
            channel_files_db(&connection, "space", "notes", 50, 0).unwrap();
        assert_eq!(filtered_total, 1);
        assert_eq!(filtered[0].sender_name, "Space Owner");

        let members = channel_member_details(&connection, "space").unwrap();
        assert_eq!(members[0].role, "owner");
        assert_eq!(members[1].user_name, "Space Member");
    }

    #[test]
    fn conversation_directory_is_membership_scoped_for_every_access_level() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES
                    ('editor','Editor Account'),
                    ('viewer','Viewer Account'),
                    ('outsider','Unrelated Account');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,direct_key,created_by,created_at)
                VALUES
                    ('private-dm','direct','Direct message','','editor:viewer','editor',1000),
                    ('private-space','group','Private Operations','Members only',NULL,'editor',1100),
                    ('unrelated-space','group','Unrelated Space','Hidden from both',NULL,'outsider',1200);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,joined_at)
                VALUES
                    ('private-dm','editor','member',1000),
                    ('private-dm','viewer','member',1000),
                    ('private-space','editor','owner',1100),
                    ('unrelated-space','outsider','owner',1200);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES
                    ('dm-secret','private-dm','editor','Private direct message',2000),
                    ('space-secret','private-space','editor','Private group message',2100),
                    ('unrelated-secret','unrelated-space','outsider','Unrelated message',2200);
                "#,
            )
            .unwrap();

        // Access level is intentionally absent from this lookup: an editor or
        // viewer receives the same membership-scoped collaboration behavior as
        // an administrator, never an administrator-wide view.
        let editor_channels = list_channels_db(&connection, "editor").unwrap();
        assert_eq!(editor_channels.len(), 2);
        assert!(editor_channels.iter().any(|item| item.uid == "private-dm"));
        assert!(
            editor_channels
                .iter()
                .any(|item| item.uid == "private-space")
        );
        assert!(
            !editor_channels
                .iter()
                .any(|item| item.uid == "unrelated-space")
        );

        let viewer_channels = list_channels_db(&connection, "viewer").unwrap();
        assert_eq!(viewer_channels.len(), 1);
        assert_eq!(viewer_channels[0].uid, "private-dm");
        assert_eq!(viewer_channels[0].name, "Editor Account");
        assert_eq!(
            viewer_channels[0].direct_user_uid.as_deref(),
            Some("editor")
        );

        let outsider_channels = list_channels_db(&connection, "outsider").unwrap();
        assert_eq!(outsider_channels.len(), 1);
        assert_eq!(outsider_channels[0].uid, "unrelated-space");

        assert!(
            member_role(&connection, "private-dm", "outsider")
                .unwrap()
                .is_none()
        );
        assert!(
            member_role(&connection, "private-space", "viewer")
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn reply_preview_survives_pagination_and_respects_message_deletion() {
        let connection = rusqlite::Connection::open_in_memory().unwrap();
        connection
            .execute_batch(
                r#"
                CREATE TABLE users (uid TEXT PRIMARY KEY NOT NULL, name TEXT NOT NULL);
                INSERT INTO users(uid,name) VALUES ('sender','Original Sender'),('replier','Reply Sender');
                "#,
            )
            .unwrap();
        ensure_collaboration_schema(&connection).unwrap();
        connection
            .execute_batch(
                r#"
                INSERT INTO mx_channels(uid,kind,name,description,created_by,created_at)
                VALUES ('conversation','direct','Direct message','','sender',1000);
                INSERT INTO mx_channel_members(channel_uid,user_uid,role,joined_at)
                VALUES ('conversation','sender','member',1000),('conversation','replier','member',1000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,created_at)
                VALUES ('original','conversation','sender','Original message outside the current page',2000);
                INSERT INTO mx_messages(uid,channel_uid,sender_uid,body,reply_to_uid,created_at)
                VALUES ('reply','conversation','replier','This is the reply','original',3000);
                "#,
            )
            .unwrap();

        let reply = load_message(&connection, "reply", "member", 2).unwrap();
        let preview = reply.reply_preview.expect("reply preview");
        assert_eq!(preview.uid, "original");
        assert_eq!(preview.sender_name, "Original Sender");
        assert_eq!(preview.body, "Original message outside the current page");
        assert!(preview.deleted_at.is_none());

        tombstone_message(&connection, "original", 4000).unwrap();
        let reply = load_message(&connection, "reply", "member", 2).unwrap();
        let preview = reply.reply_preview.expect("deleted reply preview");
        assert_eq!(preview.deleted_at, Some(4000));
        assert!(preview.body.is_empty());
    }
}
