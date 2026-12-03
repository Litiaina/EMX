//! Unified discovery of existing business files. The SQL scope is applied
//! BEFORE directory grouping, search, pagination and export planning.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    query,
};
use crate::middleware::auth::Claims;
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::{PgRow, Postgres};
use std::sync::LazyLock;
use uuid::Uuid;

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Policy {
    pub revision: i64,
    pub enabled: bool,
    pub scope: String,
    pub browse_levels: Vec<i64>,
    pub export_levels: Vec<i64>,
}
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Grant {
    pub can_browse: bool,
    pub can_export: bool,
    pub scope: String,
}
#[derive(Deserialize, Default)]
pub(crate) struct Listing {
    #[serde(default)]
    pub prefix: String,
    #[serde(default)]
    pub q: String,
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub history: bool,
    #[serde(default)]
    pub flat: bool,
    #[serde(default)]
    pub recent: bool,
    #[serde(default)]
    pub kind: String,
    pub cursor: Option<String>,
    pub limit: Option<usize>,
}
pub(crate) struct PinnedFile {
    pub metadata: Value,
    pub object: Uuid,
    pub pin: Uuid,
}
struct Access {
    can_browse: bool,
    can_export: bool,
    scope: String,
    revision: i64,
}
async fn policy(tx: &mut Transaction<'_, Postgres>) -> Result<Policy> {
    let r = query("SELECT * FROM mx_workspace.file_browser_policy WHERE singleton")
        .fetch_one(&mut **tx)
        .await?;
    Ok(Policy {
        revision: r.try_get("revision")?,
        enabled: r.try_get("enabled")?,
        scope: r.try_get("scope")?,
        browse_levels: r.try_get("browse_levels")?,
        export_levels: r.try_get("export_levels")?,
    })
}
async fn access(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    export: bool,
) -> Result<Access> {
    read_actor(tx, claims).await?;
    let p = policy(tx).await?;
    let grant = query("SELECT * FROM mx_workspace.file_browser_grants WHERE user_uid=$1")
        .bind(&claims.uid)
        .fetch_optional(&mut **tx)
        .await?;
    let admin = claims.access_level == 0;
    let browse = admin
        || grant
            .as_ref()
            .map(|r| r.try_get::<bool, _>("can_browse"))
            .transpose()?
            .unwrap_or_else(|| p.browse_levels.contains(&claims.access_level));
    let can_export = admin
        || grant
            .as_ref()
            .map(|r| r.try_get::<bool, _>("can_export"))
            .transpose()?
            .unwrap_or_else(|| p.export_levels.contains(&claims.access_level));
    let scope = if admin {
        "accessible".into()
    } else {
        grant
            .map(|r| r.try_get("scope"))
            .transpose()?
            .unwrap_or(p.scope)
    };
    let a = Access {
        can_browse: p.enabled && browse,
        can_export: p.enabled && browse && can_export,
        scope,
        revision: p.revision,
    };
    if !a.can_browse || (export && !a.can_export) {
        return Err(Error::Forbidden);
    }
    Ok(a)
}
// No stored sender label or configured storage path is a permission grant.
pub(super) const SCOPE: &str = r#"
 ($3='accessible' OR b.owner_uid=$1)
 AND CASE b.source
 WHEN 'records' THEN EXISTS(
  SELECT FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid
  JOIN mx_workspace.fields f ON f.uid=b.field_uid
  WHERE r.uid=b.record_uid AND r.deleted_at IS NULL AND m.active
   AND ($2=0 OR (
    (coalesce(m.config->>'record_visibility','module')='module' OR r.creator_uid=$1)
    AND EXISTS(SELECT FROM mx_workspace.module_permissions p JOIN mx_workspace.module_account_permissions g ON g.module_uid=p.module_uid AND g.user_uid=$1
      WHERE p.module_uid=m.uid AND p.access_level=$2 AND p.can_read AND p.can_attachments AND g.can_read AND g.can_attachments)
    AND (coalesce(f.config->>'access_scope','module')='module' OR (f.config->>'access_scope'='creator' AND r.creator_uid=$1)))))
 WHEN 'collaboration' THEN EXISTS(SELECT FROM mx_workspace.channel_members m WHERE m.channel_uid=b.channel_uid AND m.user_uid=$1)
 WHEN 'drive' THEN mx_workspace.drive_role(b.drive_uid,$1) IS NOT NULL
 WHEN 'assets' THEN (b.asset_kind='deployment_logo' OR b.asset_kind='profile_photo' OR b.owner_uid=$1)
 ELSE FALSE END
"#;

// Most deployments can use PostgreSQL's Unicode casing directly. Keep an
// application-owned fallback for installations without ICU or a UTF-8 locale.
static SEARCH_LOWERCASE: LazyLock<(String, String)> = LazyLock::new(|| {
    (0..=0x10ffff)
        .filter_map(char::from_u32)
        .filter_map(|ch| {
            let mut lowercase = ch.to_lowercase();
            let first = lowercase.next()?;
            (first != ch && lowercase.next().is_none()).then_some((ch, first))
        })
        .unzip()
});

async fn search_collation(tx: &mut Transaction<'_, Postgres>) -> Result<Option<&'static str>> {
    let row = query(
        r#"
        SELECT collname FROM pg_catalog.pg_collation
        WHERE collnamespace='pg_catalog'::regnamespace
          AND collencoding IN (-1,pg_char_to_encoding(current_setting('server_encoding')))
          AND ((collname='unicode' AND collprovider='i') OR collname IN ('C.utf8','C.UTF-8'))
        ORDER BY (collname='unicode') DESC, collname LIMIT 1
    "#,
    )
    .fetch_optional(&mut **tx)
    .await?;
    Ok(
        match row.as_ref().map(|r| r.try_get::<&str, _>(0)).transpose()? {
            Some("unicode") => Some(r#"pg_catalog."unicode""#),
            Some("C.utf8") => Some(r#"pg_catalog."C.utf8""#),
            Some("C.UTF-8") => Some(r#"pg_catalog."C.UTF-8""#),
            _ => None,
        },
    )
}

fn search_key_sql(value: &str, collation: Option<&str>) -> String {
    // Inputs here are only SQL expressions from browse_workspace_files. User
    // search text and fallback casing data are always bound parameters.
    let lowered = match collation {
        Some(collation) => format!("lower(normalize({value}, NFC) COLLATE {collation})"),
        None => format!("translate(replace(normalize({value}, NFC), 'İ', 'i̇'), $12, $13)"),
    };
    format!(r#"normalize(replace(replace({lowered}, 'ς', 'σ'), 'ß', 'ss'), NFC) COLLATE "C""#)
}
// A browse grant alone does not confer write access to the source record.
const RENAME_REVISION: &str = r#"
    CASE WHEN b.source='records' AND $2 IN (0,1,2) THEN (
        SELECT r.revision FROM mx_workspace.records r
        JOIN mx_workspace.fields f ON f.uid=b.field_uid AND f.active
        WHERE r.uid=b.record_uid AND (
            $2=0 OR EXISTS(
                SELECT FROM mx_workspace.module_permissions p
                JOIN mx_workspace.module_account_permissions g ON g.module_uid=p.module_uid AND g.user_uid=$1
                WHERE p.module_uid=b.module_uid AND p.access_level=$2 AND p.can_update AND g.can_update
            )
        )
    ) END
"#;

fn meta(r: &PgRow) -> Result<Value> {
    Ok(
        json!({"rename_revision":r.try_get::<Option<i64>,_>("rename_revision")?,"id":r.try_get::<String,_>("id")?,"source":r.try_get::<String,_>("source")?,"file_name":r.try_get::<String,_>("file_name")?,"folder":r.try_get::<String,_>("folder")?,"mime_type":r.try_get::<String,_>("mime_type")?,"size":r.try_get::<i64,_>("size")?,"created_at":r.try_get::<i64,_>("created_at")?,"current_version":r.try_get::<bool,_>("current_version")?,"record_uid":r.try_get::<Option<String>,_>("record_uid")?,"module_uid":r.try_get::<Option<String>,_>("module_uid")?,"drive_uid":r.try_get::<Option<String>,_>("drive_uid")?,"channel_uid":r.try_get::<Option<String>,_>("channel_uid")?}),
    )
}
fn validate(q: &Listing) -> Result<usize> {
    if q.prefix.len() > 8192
        || (!q.prefix.is_empty() && !q.prefix.ends_with('/'))
        || q.prefix.chars().any(char::is_control)
        || q.q.len() > 240
        || !matches!(
            q.source.as_str(),
            "" | "records" | "drive" | "collaboration" | "assets"
        )
        || !matches!(
            q.kind.as_str(),
            "" | "document" | "spreadsheet" | "pdf" | "image" | "media"
        )
        || (q.recent
            && (q.cursor.is_some()
                || q.flat
                || q.history
                || !q.kind.is_empty()
                || !q.q.is_empty()
                || !q.prefix.is_empty()
                || !q.source.is_empty()))
        || !(1..=100).contains(&q.limit.unwrap_or(50))
    {
        return Err(Error::Validation(
            "Choose a valid folder, source, search and page size (1–100).".into(),
        ));
    }
    Ok(q.limit.unwrap_or(50))
}
async fn selected(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    a: &Access,
    id: &str,
) -> Result<PgRow> {
    if id.len() > 300 {
        return Err(Error::NotFound);
    }
    query(&format!(
        "SELECT b.*, {RENAME_REVISION} AS rename_revision FROM mx_workspace.browser_files b WHERE b.id=$4 AND {SCOPE}"
    ))
    .bind(&claims.uid)
    .bind(claims.access_level)
    .bind(&a.scope)
    .bind(id)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(Error::NotFound)
}
impl Database {
    /// Resolve one known file through the same per-source read scope as search.
    /// Workspace asset links additionally require the Files browser grant.
    pub(crate) async fn file_link(&self, claims: &Claims, id: &str) -> Result<Value> {
        self.require_ready()?;
        let (kind, resource) = id.split_once(':').ok_or(Error::NotFound)?;
        let (source, resource) = match kind {
            "record" => ("records", resource),
            "drive" => ("drive", resource),
            "message" => ("collaboration", resource),
            "asset" => (
                "assets",
                resource.rsplit_once(':').ok_or(Error::NotFound)?.0,
            ),
            _ => return Err(Error::NotFound),
        };
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let scope = if source == "assets" {
            access(&mut tx, claims, false).await?.scope
        } else {
            read_actor(&mut tx, claims).await?;
            "accessible".into()
        };
        let result = query(&format!(
            r#"SELECT jsonb_build_object(
                'uid', b.id, 'source', b.source, 'file_uid', b.resource_uid,
                'file_name', CASE WHEN b.current_version THEN coalesce(i.name, b.file_name) ELSE b.file_name END,
                'original_file_name', b.file_name, 'mime_type', b.mime_type, 'size', b.size,
                'module_uid', b.module_uid, 'record_uid', b.record_uid, 'drive_uid', b.drive_uid
            ) AS file
            FROM mx_workspace.browser_files b
            LEFT JOIN mx_workspace.drive_items i ON i.uid=b.drive_uid
            WHERE b.id=$4 AND b.source=$5 AND b.resource_uid=$6 AND {SCOPE}"#
        ))
        .bind(&claims.uid)
        .bind(claims.access_level)
        .bind(&scope)
        .bind(id)
        .bind(source)
        .bind(resource)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?
        .try_get("file")?;
        tx.commit().await?;
        Ok(result)
    }

    pub(crate) async fn rename_browser_attachment(
        &self,
        claims: &Claims,
        id: &str,
        name: &str,
        base: i64,
    ) -> Result<(Value, i64)> {
        self.require_ready()?;
        if !id.starts_with("record:") {
            return Err(Error::NotFound);
        }
        let mut tx = self.pool.begin().await?;
        let a = access(&mut tx, claims, false).await?;
        let row = selected(&mut tx, claims, &a, id).await?;
        let record: String = row.try_get("record_uid")?;
        let uid: String = row.try_get("resource_uid")?;
        let result = super::files::rename(&mut tx, claims, &record, &uid, name, base).await?;
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn browser_ticket(
        &self,
        claims: &Claims,
        ids: Vec<String>,
        archive: bool,
    ) -> Result<Uuid> {
        self.require_ready()?;
        if ids.is_empty()
            || ids.len() > 100
            || (!archive && ids.len() != 1)
            || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
        {
            return Err(Error::Validation(
                "Choose one file or up to 100 distinct files for an archive.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let a = access(&mut tx, claims, archive).await?;
        let mut total = 0i64;
        for id in &ids {
            total = total
                .checked_add(
                    selected(&mut tx, claims, &a, id)
                        .await?
                        .try_get::<i64, _>("size")?,
                )
                .ok_or(Error::Identity)?;
        }
        if archive && total > 8 * 1024 * 1024 * 1024i64 {
            return Err(Error::Validation("This export exceeds 8 GiB. Select fewer files or download large files individually.".into()));
        }
        let uid = Uuid::new_v4();
        query("DELETE FROM mx_workspace.file_browser_tickets WHERE expires_at<clock_timestamp()")
            .execute(&mut *tx)
            .await?;
        query("INSERT INTO mx_workspace.file_browser_tickets VALUES($1,$2,$3,$4,$5,clock_timestamp()+make_interval(secs=>$6))").bind(uid).bind(&claims.uid).bind(claims.auth_version).bind(sqlx_core::types::Json(ids)).bind(archive).bind(if archive{60.0}else{900.0}).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(uid)
    }
    pub(crate) async fn browser_ticket_identity(
        &self,
        uid: Uuid,
    ) -> Result<(Claims, Vec<String>, bool)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        let r=query("SELECT t.*,u.email,u.access_level FROM mx_workspace.file_browser_tickets t JOIN mx_workspace.users u ON u.uid=t.actor_uid AND u.auth_version=t.auth_version WHERE t.uid=$1 AND t.expires_at>clock_timestamp() FOR UPDATE OF t").bind(uid).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let claims = Claims {
            uid: r.try_get("actor_uid")?,
            email: r.try_get("email")?,
            access_level: r.try_get("access_level")?,
            auth_version: r.try_get("auth_version")?,
            token_kind: "access".into(),
            exp: (chrono::Utc::now().timestamp() + 60) as usize,
        };
        let archive: bool = r.try_get("archive")?;
        access(&mut tx, &claims, archive).await?;
        let ids = r
            .try_get::<sqlx_core::types::Json<Vec<String>>, _>("ids")?
            .0;
        if archive {
            query("DELETE FROM mx_workspace.file_browser_tickets WHERE uid=$1")
                .bind(uid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok((claims, ids, archive))
    }
    pub(crate) async fn recheck_browser_files(
        &self,
        claims: &Claims,
        files: &[PinnedFile],
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let a = access(&mut tx, claims, true).await?;
        for file in files {
            let r = selected(
                &mut tx,
                claims,
                &a,
                file.metadata["id"].as_str().ok_or(Error::Identity)?,
            )
            .await?;
            if r.try_get::<Uuid, _>("object_uid")? != file.object {
                return Err(Error::Conflict(
                    "A selected file changed. Refresh Files before exporting.",
                ));
            }
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn file_browser_access(&self, claims: &Claims) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        read_actor(&mut tx, claims).await?;
        let a = match access(&mut tx, claims, false).await {
            Ok(a) => {
                json!({"can_browse":a.can_browse,"can_export":a.can_export,"scope":a.scope,"revision":a.revision})
            }
            Err(Error::Forbidden) => json!({"can_browse":false,"can_export":false,"scope":"own"}),
            Err(e) => return Err(e),
        };
        tx.commit().await?;
        Ok(a)
    }
    pub(crate) async fn file_browser_policy(
        &self,
        claims: &Claims,
        change: Option<Policy>,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        if let Some(p) = change {
            if p.browse_levels.len() > 3
                || p.export_levels.len() > 3
                || !matches!(p.scope.as_str(), "own" | "accessible")
                || p.browse_levels
                    .iter()
                    .chain(&p.export_levels)
                    .any(|v| !(1..=3).contains(v))
                || p.export_levels.iter().any(|v| !p.browse_levels.contains(v))
            {
                return Err(Error::Validation(
                    "Choose own or accessible scope; export roles must also have browse access."
                        .into(),
                ));
            }
            if query("UPDATE mx_workspace.file_browser_policy SET revision=revision+1,enabled=$2,scope=$3,browse_levels=$4,export_levels=$5 WHERE singleton AND revision=$1 RETURNING revision").bind(p.revision).bind(p.enabled).bind(&p.scope).bind(&p.browse_levels).bind(&p.export_levels).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Conflict("File access settings changed. Reload before saving."))}
            super::modules::event(
                &mut tx,
                claims,
                None,
                "file.browser_policy.changed",
                json!({}),
            )
            .await?;
        }
        let p = policy(&mut tx).await?;
        let grants=query("SELECT g.*,u.name,u.email FROM mx_workspace.file_browser_grants g JOIN mx_workspace.users u ON u.uid=g.user_uid ORDER BY lower(u.name COLLATE \"C\"),u.uid").fetch_all(&mut *tx).await?.iter().map(|r|->Result<Value>{Ok(json!({"user_uid":r.try_get::<String,_>("user_uid")?,"name":r.try_get::<String,_>("name")?,"email":r.try_get::<String,_>("email")?,"can_browse":r.try_get::<bool,_>("can_browse")?,"can_export":r.try_get::<bool,_>("can_export")?,"scope":r.try_get::<String,_>("scope")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"policy":p,"grants":grants}))
    }
    pub(crate) async fn file_browser_grant(
        &self,
        claims: &Claims,
        uid: &str,
        revision: i64,
        grant: Option<Grant>,
    ) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        if query("UPDATE mx_workspace.file_browser_policy SET revision=revision+1 WHERE singleton AND revision=$1 RETURNING revision").bind(revision).fetch_optional(&mut *tx).await?.is_none(){return Err(Error::Conflict("File access settings changed. Reload before saving."))}
        if let Some(g) = grant {
            if !matches!(g.scope.as_str(), "own" | "accessible") || (g.can_export && !g.can_browse)
            {
                return Err(Error::Validation(
                    "Export requires browse access and a valid scope.".into(),
                ));
            }
            let target =
                query("SELECT uid,access_level FROM mx_workspace.users WHERE uid=$1 FOR KEY SHARE")
                    .bind(uid)
                    .fetch_optional(&mut *tx)
                    .await?
                    .ok_or(Error::NotFound)?;
            if target.try_get::<i64, _>("access_level")? == 0 {
                return Err(Error::Validation("Administrator Files access is controlled by the workspace enabled setting, not individual overrides.".into()));
            }
            query("INSERT INTO mx_workspace.file_browser_grants VALUES($1,$2,$3,$4) ON CONFLICT(user_uid) DO UPDATE SET can_browse=excluded.can_browse,can_export=excluded.can_export,scope=excluded.scope").bind(uid).bind(g.can_browse).bind(g.can_export).bind(g.scope).execute(&mut *tx).await?;
        } else {
            query("DELETE FROM mx_workspace.file_browser_grants WHERE user_uid=$1")
                .bind(uid)
                .execute(&mut *tx)
                .await?;
        }
        super::modules::event(
            &mut tx,
            claims,
            Some(uid),
            "file.browser_access.changed",
            json!({}),
        )
        .await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn browse_workspace_files(
        &self,
        claims: &Claims,
        mut q: Listing,
    ) -> Result<Value> {
        self.require_ready()?;
        q.q = q.q.trim().to_owned();
        let limit = validate(&q)?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let a = access(&mut tx, claims, false).await?;
        if q.recent {
            let rows = query(&format!(
                "SELECT b.*, {RENAME_REVISION} AS rename_revision FROM mx_workspace.browser_files b WHERE {SCOPE} AND b.current_version
                 ORDER BY b.created_at DESC, b.id LIMIT 3"
            ))
            .bind(&claims.uid)
            .bind(claims.access_level)
            .bind(&a.scope)
            .fetch_all(&mut *tx)
            .await?;
            let entries = rows
                .iter()
                .map(|row| Ok(json!({"kind": "file", "file": meta(row)?})))
                .collect::<Result<Vec<_>>>()?;
            tx.commit().await?;
            return Ok(
                json!({"entries": entries, "next_cursor": null, "scope": a.scope, "can_export": a.can_export}),
            );
        }
        let flat = q.flat || !q.kind.is_empty();
        let matches_kind = match q.kind.as_str() {
            "document" => {
                r"AND lower(b.file_name) ~ '\.(docx?|docm|odt|rtf|txt|md|pptx?|pptm|odp)$'"
            }
            "spreadsheet" => r"AND lower(b.file_name) ~ '\.(xlsx?|xlsm|ods|csv|tsv)$'",
            "pdf" => r"AND (b.mime_type = 'application/pdf' OR lower(b.file_name) LIKE '%.pdf')",
            "image" => "AND b.mime_type LIKE 'image/%'",
            "media" => "AND (b.mime_type LIKE 'video/%' OR b.mime_type LIKE 'audio/%')",
            _ => "",
        };
        let fingerprint = crate::origin::storage::hex(&sha2::Sha256::digest(
            serde_json::to_vec(&json!([
                claims.uid, a.scope, a.revision, q.prefix, q.q, q.source, q.history, flat, q.kind
            ]))
            .map_err(|_| Error::Identity)?,
        ));
        let cursor = if let Some(c) = q.cursor.as_ref().filter(|c| !c.is_empty()) {
            if c.len() > 24000 {
                return Err(Error::Validation("Invalid file page cursor.".into()));
            }
            let value: Value = URL_SAFE_NO_PAD
                .decode(c)
                .ok()
                .and_then(|v| serde_json::from_slice(&v).ok())
                .ok_or(Error::Validation("Invalid file page cursor.".into()))?;
            if value["query"] != fingerprint {
                return Err(Error::Conflict(
                    "File view or permissions changed. Start from the first page.",
                ));
            }
            value
        } else {
            json!({"type":-1,"name":"","id":""})
        };
        let collation = if q.q.is_empty() {
            None
        } else {
            search_collation(&mut tx).await?
        };
        let fallback_case_map = !q.q.is_empty() && collation.is_none();
        let matches_text = if q.q.is_empty() {
            String::new()
        } else {
            let filename = search_key_sql("b.file_name", collation);
            let folder = search_key_sql("b.folder", collation);
            let needle = search_key_sql("$7", collation);
            format!("AND (strpos({filename}, {needle})>0 OR strpos({folder}, {needle})>0)")
        };
        // A flat listing only consumes the file branch. Folder navigation
        // shares the authorized candidates between file and folder entries.
        let materialization = if flat || !q.q.is_empty() {
            "NOT MATERIALIZED"
        } else {
            "MATERIALIZED"
        };
        let sql = format!(
            r#"WITH allowed AS {materialization} (
  SELECT b AS item FROM mx_workspace.browser_files b WHERE {SCOPE}
    AND ($4='' OR b.source=$4) AND ($5 OR b.current_version) AND starts_with(b.folder,$6)
    {matches_text} {matches_kind}),
  entries AS (
    SELECT DISTINCT 0 AS type,split_part(substr((item).folder,char_length($6)+1),'/',1) AS name,
      $6||split_part(substr((item).folder,char_length($6)+1),'/',1)||'/' AS id,
      NULL::mx_workspace.browser_files AS item
    FROM allowed WHERE NOT {flat} AND $7='' AND (item).folder<>$6
    UNION ALL
    SELECT 1,(item).file_name,(item).id,item
    FROM allowed WHERE {flat} OR $7<>'' OR (item).folder=$6),
  page AS MATERIALIZED (
    SELECT * FROM entries WHERE (type,lower(name COLLATE "C"),id COLLATE "C")>($8,lower($9 COLLATE "C"),$10 COLLATE "C")
    ORDER BY type,lower(name COLLATE "C"),id COLLATE "C" LIMIT $11)
  SELECT p.type,p.name,p.id, CASE WHEN p.type=1 THEN
    jsonb_build_object('id',b.id,'source',b.source,'file_name',b.file_name,'folder',b.folder,
      'mime_type',b.mime_type,'size',b.size,'created_at',b.created_at,'current_version',b.current_version,
      'record_uid',b.record_uid,'module_uid',b.module_uid,'drive_uid',b.drive_uid,'channel_uid',b.channel_uid,
      'rename_revision',{RENAME_REVISION})
    END AS file
  FROM page p CROSS JOIN LATERAL (SELECT (p.item).*) b
  ORDER BY p.type,lower(p.name COLLATE "C"),p.id COLLATE "C""#
        );
        let mut statement = query(&sql)
            .bind(&claims.uid)
            .bind(claims.access_level)
            .bind(&a.scope)
            .bind(&q.source)
            .bind(q.history)
            .bind(&q.prefix)
            .bind(&q.q)
            .bind(
                cursor["type"]
                    .as_i64()
                    .ok_or(Error::Validation("Invalid file page cursor.".into()))?
                    as i32,
            )
            .bind(
                cursor["name"]
                    .as_str()
                    .ok_or(Error::Validation("Invalid file page cursor.".into()))?,
            )
            .bind(
                cursor["id"]
                    .as_str()
                    .ok_or(Error::Validation("Invalid file page cursor.".into()))?,
            )
            .bind((limit + 1) as i64);
        if fallback_case_map {
            statement = statement
                .bind(&SEARCH_LOWERCASE.0)
                .bind(&SEARCH_LOWERCASE.1);
        }
        let rows = statement.fetch_all(&mut *tx).await?;
        let entries=rows.iter().take(limit).map(|r|->Result<Value>{let t:i32=r.try_get("type")?;Ok(if t==0 {json!({"kind":"folder","name":r.try_get::<String,_>("name")?,"prefix":r.try_get::<String,_>("id")?})}else{json!({"kind":"file","file":r.try_get::<sqlx_core::types::Json<Value>,_>("file")?.0})})}).collect::<Result<Vec<_>>>()?;
        // Resolve labels only from authorized entries already on this page.
        // Navigation and cursors continue to use the original stable prefixes.
        let mut records = std::collections::BTreeSet::new();
        let mut owners = std::collections::BTreeSet::new();
        for entry in &entries {
            let path = if entry["kind"] == "folder" {
                &entry["prefix"]
            } else {
                &entry["file"]["folder"]
            };
            let mut parts = path.as_str().unwrap_or_default().split('/');
            match parts.next() {
                Some("Records") => {
                    if let Some(uid) = parts.nth(1).filter(|uid| !uid.is_empty()) {
                        records.insert(uid.to_owned());
                    }
                }
                Some("Drive") => {
                    if let Some(uid) = parts.next().filter(|uid| !uid.is_empty()) {
                        owners.insert(uid.to_owned());
                    }
                }
                _ => {}
            }
        }
        let mut labels = serde_json::Map::new();
        if !records.is_empty() {
            for row in query("SELECT uid,id FROM mx_workspace.records WHERE uid=ANY($1)")
                .bind(records.into_iter().collect::<Vec<_>>())
                .fetch_all(&mut *tx)
                .await?
            {
                labels.insert(
                    row.try_get("uid")?,
                    json!(format!("Record #{}", row.try_get::<i64, _>("id")?)),
                );
            }
        }
        if !owners.is_empty() {
            for row in query("SELECT uid,name FROM mx_workspace.users WHERE uid=ANY($1)")
                .bind(owners.into_iter().collect::<Vec<_>>())
                .fetch_all(&mut *tx)
                .await?
            {
                let uid: String = row.try_get("uid")?;
                let name: String = row.try_get("name")?;
                labels.insert(
                    uid.clone(),
                    if uid == claims.uid {
                        json!("My files")
                    } else {
                        json!(name)
                    },
                );
            }
        }
        let next = if rows.len() > limit {
            let r = &rows[limit - 1];
            Some(URL_SAFE_NO_PAD.encode(serde_json::to_vec(&json!({"query":fingerprint,"type":r.try_get::<i32,_>("type")?,"name":r.try_get::<String,_>("name")?,"id":r.try_get::<String,_>("id")?})).map_err(|_|Error::Identity)?))
        } else {
            None
        };
        tx.commit().await?;
        Ok(
            json!({"entries":entries,"next_cursor":next,"scope":a.scope,"can_export":a.can_export,"prefix":q.prefix,"limit":limit,"labels":labels}),
        )
    }
    pub(crate) async fn pin_browser_files(
        &self,
        claims: &Claims,
        ids: &[String],
        export: bool,
    ) -> Result<Vec<PinnedFile>> {
        self.require_ready()?;
        if ids.is_empty()
            || ids.len() > 100
            || ids.iter().collect::<std::collections::BTreeSet<_>>().len() != ids.len()
        {
            return Err(Error::Validation("Choose 1–100 distinct files.".into()));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, false).await?;
        let a = access(&mut tx, claims, export).await?;
        let mut files = Vec::new();
        let mut total = 0i64;
        for id in ids {
            let r = selected(&mut tx, claims, &a, id).await?;
            total = total
                .checked_add(r.try_get::<i64, _>("size")?)
                .ok_or(Error::Identity)?;
            if export && total > 8 * 1024 * 1024 * 1024i64 {
                return Err(Error::Validation("This export exceeds 8 GiB. Select fewer files or download large files individually.".into()));
            }
            let object = r.try_get("object_uid")?;
            let pin = Uuid::new_v4();
            let mut metadata = meta(&r)?;
            metadata["object_key"] = json!(format!("browser/{id}"));
            files.push(PinnedFile {
                metadata,
                object,
                pin,
            });
        }
        // All export selections acquire object retention in one stable order.
        // Different business IDs may reference the same immutable object.
        files.sort_by_key(|f| f.object);
        for f in &files {
            query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
                .bind(f.pin)
                .bind(f.object)
                .execute(&mut *tx)
                .await?;
        }
        if export {
            super::modules::event(
                &mut tx,
                claims,
                Some(&claims.uid),
                "file.browser_export.requested",
                json!({"files":ids,"total_bytes":total}),
            )
            .await?;
        }
        tx.commit().await?;
        Ok(files)
    }
}
use sha2::Digest;
