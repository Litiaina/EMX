// The PostgreSQL asset/call routes replaced the last runtime SQLite consumer.
// Retain this initializer only for the exercised inherited regression fixtures.
#[cfg(test)]
pub(crate) fn ensure_profile_photo_schema(
    connection: &rusqlite::Connection,
) -> rusqlite::Result<()> {
    if crate::db::schema::initialized(connection) {
        return Ok(());
    }
    connection.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS mx_user_profile_photos (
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

pub(crate) fn profile_photo_type(
    mime_type: &str,
    file_name: &str,
) -> Option<(&'static str, &'static str)> {
    let mime = mime_type.trim().to_ascii_lowercase();
    let name = file_name.to_ascii_lowercase();
    match mime.as_str() {
        "image/png" => Some(("png", "image/png")),
        "image/jpeg" => Some(("jpg", "image/jpeg")),
        "image/webp" => Some(("webp", "image/webp")),
        "image/gif" => Some(("gif", "image/gif")),
        _ if name.ends_with(".png") => Some(("png", "image/png")),
        _ if name.ends_with(".jpg") || name.ends_with(".jpeg") => Some(("jpg", "image/jpeg")),
        _ if name.ends_with(".webp") => Some(("webp", "image/webp")),
        _ if name.ends_with(".gif") => Some(("gif", "image/gif")),
        _ => None,
    }
}
