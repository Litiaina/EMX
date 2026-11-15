//! Module definitions and default-denied account grants on native PostgreSQL.
use super::{Database, Error, Result, accounts::actor, query};
use crate::{
    api::modules::{
        AccountModuleGrant, AccountModuleGrantView, CreateModuleRequest, DEFAULT_MODULE_UID,
        ModuleDefinition, ModulePermission, SaveAccountModuleGrantsRequest, UpdateModuleRequest,
        clean, slug, valid_color,
    },
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use std::collections::HashMap;
use uuid::Uuid;

pub(crate) enum SaveGrants {
    Saved(i64),
    RevisionConflict(i64),
    Missing,
    Administrator,
}
pub(crate) struct GrantsView {
    pub name: String,
    pub access_level: i64,
    pub revision: i64,
    pub modules: Vec<AccountModuleGrantView>,
}
fn all(level: i64, value: bool) -> ModulePermission {
    ModulePermission {
        access_level: level,
        can_read: value,
        can_create: value,
        can_update: value,
        can_delete: value,
        can_configure: value,
        can_report: value,
        can_attachments: value,
    }
}
fn role(row: &PgRow) -> Result<ModulePermission> {
    Ok(ModulePermission {
        access_level: row.try_get("access_level")?,
        can_read: row.try_get("can_read")?,
        can_create: row.try_get("can_create")?,
        can_update: row.try_get("can_update")?,
        can_delete: row.try_get("can_delete")?,
        can_configure: row.try_get("can_configure")?,
        can_report: row.try_get("can_report")?,
        can_attachments: row.try_get("can_attachments")?,
    })
}
fn grant(row: PgRow) -> Result<AccountModuleGrant> {
    Ok(AccountModuleGrant {
        module_uid: row.try_get("module_uid")?,
        can_read: row.try_get("can_read")?,
        can_create: row.try_get("can_create")?,
        can_update: row.try_get("can_update")?,
        can_delete: row.try_get("can_delete")?,
        can_configure: row.try_get("can_configure")?,
        can_report: row.try_get("can_report")?,
        can_attachments: row.try_get("can_attachments")?,
    })
}
fn denied(uid: &str) -> AccountModuleGrant {
    AccountModuleGrant {
        module_uid: uid.into(),
        can_read: false,
        can_create: false,
        can_update: false,
        can_delete: false,
        can_configure: false,
        can_report: false,
        can_attachments: false,
    }
}
fn intersect(r: &ModulePermission, g: &AccountModuleGrant) -> ModulePermission {
    ModulePermission {
        access_level: r.access_level,
        can_read: r.can_read && g.can_read,
        can_create: r.can_create && g.can_create,
        can_update: r.can_update && g.can_update,
        can_delete: r.can_delete && g.can_delete,
        can_configure: r.can_configure && g.can_configure,
        can_report: r.can_report && g.can_report,
        can_attachments: r.can_attachments && g.can_attachments,
    }
}
/// Query current grants inside the caller's transaction. Never trust a cached
/// module list or user-supplied role when authorizing records/schema.
pub(super) async fn can(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    capability: &str,
) -> Result<bool> {
    let column = match capability {
        "read" => "can_read",
        "create" => "can_create",
        "update" => "can_update",
        "delete" => "can_delete",
        "configure" => "can_configure",
        "report" => "can_report",
        "attachments" => "can_attachments",
        _ => return Err(Error::Configuration("invalid module capability")),
    };
    if claims.access_level == 0 {
        return Ok(query(
            "SELECT EXISTS(SELECT 1 FROM mx_workspace.modules WHERE uid=$1 AND active) AS allowed",
        )
        .bind(module)
        .fetch_one(&mut **tx)
        .await?
        .try_get("allowed")?);
    }
    let read = if capability == "configure" {
        ""
    } else {
        " AND r.can_read AND g.can_read"
    };
    Ok(query(&format!("SELECT EXISTS(SELECT 1 FROM mx_workspace.modules m JOIN mx_workspace.module_permissions r ON r.module_uid=m.uid AND r.access_level=$2 JOIN mx_workspace.module_account_permissions g ON g.module_uid=m.uid AND g.user_uid=$3 WHERE m.uid=$1 AND m.active AND r.{column} AND g.{column}{read}) AS allowed"))
        .bind(module).bind(claims.access_level).bind(&claims.uid).fetch_one(&mut **tx).await?.try_get("allowed")?)
}
async fn definitions(
    tx: &mut Transaction<'_, Postgres>,
    uid: Option<&str>,
) -> Result<Vec<ModuleDefinition>> {
    let rows=query("SELECT * FROM mx_workspace.modules WHERE $1::text IS NULL OR uid=$1 ORDER BY active DESC,position,lower(name COLLATE \"C\"),uid").bind(uid).fetch_all(&mut **tx).await?;
    let permissions=query("SELECT * FROM mx_workspace.module_permissions WHERE $1::text IS NULL OR module_uid=$1 ORDER BY access_level").bind(uid).fetch_all(&mut **tx).await?;
    let mut map: HashMap<String, Vec<ModulePermission>> = HashMap::new();
    for row in permissions {
        map.entry(row.try_get("module_uid")?)
            .or_default()
            .push(role(&row)?);
    }
    rows.into_iter()
        .map(|r| -> Result<_> {
            let uid: String = r.try_get("uid")?;
            Ok(ModuleDefinition {
                permissions: map.remove(&uid).unwrap_or_default(),
                effective_permission: None,
                uid,
                slug: r.try_get("slug")?,
                name: r.try_get("name")?,
                singular_name: r.try_get("singular_name")?,
                description: r.try_get("description")?,
                icon: r.try_get("icon")?,
                color: r.try_get("color")?,
                position: r.try_get("position")?,
                active: r.try_get("active")?,
                config: r.try_get::<Json<Value>, _>("config")?.0,
            })
        })
        .collect()
}
async fn account_grants(
    tx: &mut Transaction<'_, Postgres>,
    user: &str,
) -> Result<HashMap<String, AccountModuleGrant>> {
    query("SELECT * FROM mx_workspace.module_account_permissions WHERE user_uid=$1")
        .bind(user)
        .fetch_all(&mut **tx)
        .await?
        .into_iter()
        .map(|r| {
            let g = grant(r)?;
            Ok((g.module_uid.clone(), g))
        })
        .collect()
}
pub(super) async fn event(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    recipient: Option<&str>,
    kind: &str,
    payload: Value,
) -> Result<()> {
    query("INSERT INTO mx_workspace.events(event_uid,recipient_uid,actor_uid,kind,payload,created_at) VALUES($1,$2,$3,$4,$5,$6)")
        .bind(Uuid::new_v4()).bind(recipient).bind(&claims.uid).bind(kind).bind(Json(payload)).bind(chrono::Utc::now().timestamp_millis()).execute(&mut **tx).await?;
    Ok(())
}
impl Database {
    pub(crate) async fn update_workspace_module(
        &self,
        claims: &Claims,
        uid: &str,
        request: UpdateModuleRequest,
    ) -> Result<ModuleDefinition> {
        self.require_ready()?;
        if uid == DEFAULT_MODULE_UID && request.active == Some(false) {
            return Err(Error::Validation(
                "the default migrated module cannot be archived".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        query("SELECT pg_advisory_xact_lock($1)")
            .bind(super::schema::STRUCTURE_LOCK)
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let existing = definitions(&mut tx, Some(uid))
            .await?
            .pop()
            .ok_or(Error::NotFound)?;
        let name = request
            .name
            .as_deref()
            .map(|s| clean(s, 80))
            .filter(|s| !s.is_empty())
            .unwrap_or(existing.name);
        let singular = request
            .singular_name
            .as_deref()
            .map(|s| clean(s, 80))
            .filter(|s| !s.is_empty())
            .unwrap_or(existing.singular_name);
        let description = request
            .description
            .as_deref()
            .map(|s| clean(s, 500))
            .unwrap_or(existing.description);
        let icon = request
            .icon
            .as_deref()
            .map(|s| clean(s, 12))
            .filter(|s| !s.is_empty())
            .unwrap_or(existing.icon);
        let color = request
            .color
            .filter(|s| valid_color(s))
            .unwrap_or(existing.color);
        let config = request
            .config
            .filter(Value::is_object)
            .unwrap_or(existing.config);
        if !matches!(
            config["record_visibility"].as_str().unwrap_or("module"),
            "module" | "creator"
        ) {
            return Err(Error::Validation(
                "Choose record visibility: module members or record creators.".into(),
            ));
        }
        query("UPDATE mx_workspace.modules SET name=$2,singular_name=$3,description=$4,icon=$5,color=$6,position=$7,active=$8,config=$9,updated_at=$10 WHERE uid=$1")
            .bind(uid).bind(name).bind(singular).bind(description).bind(icon).bind(color).bind(request.position.unwrap_or(existing.position)).bind(request.active.unwrap_or(existing.active)).bind(Json(config)).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        if let Some(permissions) = request.permissions {
            for p in permissions
                .into_iter()
                .filter(|p| (0..=3).contains(&p.access_level))
            {
                let admin = p.access_level == 0;
                query("INSERT INTO mx_workspace.module_permissions(module_uid,access_level,can_read,can_create,can_update,can_delete,can_configure,can_report,can_attachments) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9) ON CONFLICT(module_uid,access_level) DO UPDATE SET can_read=excluded.can_read,can_create=excluded.can_create,can_update=excluded.can_update,can_delete=excluded.can_delete,can_configure=excluded.can_configure,can_report=excluded.can_report,can_attachments=excluded.can_attachments")
                .bind(uid).bind(p.access_level).bind(admin||p.can_read).bind(admin||p.can_create).bind(admin||p.can_update).bind(admin||p.can_delete).bind(admin||p.can_configure).bind(admin||p.can_report).bind(admin||p.can_attachments).execute(&mut *tx).await?;
            }
        }
        super::schema::validate_dependents(&mut tx, uid).await?;
        event(
            &mut tx,
            claims,
            None,
            "module.updated",
            json!({"module_uid":uid}),
        )
        .await?;
        let module = definitions(&mut tx, Some(uid))
            .await?
            .pop()
            .ok_or(Error::Identity)?;
        tx.commit().await?;
        Ok(module)
    }
    pub(crate) async fn workspace_modules(&self, claims: &Claims) -> Result<Vec<ModuleDefinition>> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, false).await?;
        let definitions = definitions(&mut tx, None).await?;
        let grants = account_grants(&mut tx, &claims.uid).await?;
        let mut visible = Vec::new();
        for mut module in definitions {
            if claims.access_level == 0 {
                module.effective_permission = Some(all(0, true));
                visible.push(module);
                continue;
            }
            if !module.active {
                continue;
            }
            let Some(r) = module
                .permissions
                .iter()
                .find(|r| r.access_level == claims.access_level)
            else {
                continue;
            };
            let Some(g) = grants.get(&module.uid) else {
                continue;
            };
            let permission = intersect(r, g);
            if permission.can_read || permission.can_configure {
                module.effective_permission = Some(permission);
                visible.push(module);
            }
        }
        tx.commit().await?;
        Ok(visible)
    }
    pub(crate) async fn create_workspace_module(
        &self,
        claims: &Claims,
        request: CreateModuleRequest,
    ) -> Result<ModuleDefinition> {
        self.require_ready()?;
        let name = clean(&request.name, 80);
        if name.is_empty() {
            return Err(Error::Configuration("module name is required"));
        }
        let singular = request
            .singular_name
            .as_deref()
            .map(|s| clean(s, 80))
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| name.trim_end_matches('s').to_owned());
        let description = clean(&request.description, 500);
        let icon = clean(&request.icon, 12);
        let icon = if icon.is_empty() {
            "file-text".to_owned()
        } else {
            icon
        };
        let color = if valid_color(&request.color) {
            request.color.to_ascii_lowercase()
        } else {
            "#1d4ed8".into()
        };
        let config = if request.config.is_object() {
            request.config
        } else {
            json!({})
        };
        if !matches!(
            config
                .get("record_visibility")
                .and_then(Value::as_str)
                .unwrap_or("module"),
            "module" | "creator"
        ) {
            return Err(Error::Configuration(
                "Choose record visibility: module members or record creators.",
            ));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        // Only definition creation uses this lock, for inherited sequential slug
        // suffix/default-position semantics. Never a record/data writer lock.
        query("SELECT pg_advisory_xact_lock(72020353187003)")
            .execute(&mut *tx)
            .await?;
        let base = slug(&name);
        let mut candidate = base.clone();
        let mut suffix = 2;
        while query("SELECT EXISTS(SELECT 1 FROM mx_workspace.modules WHERE lower(slug COLLATE \"C\")=$1) AS present").bind(&candidate).fetch_one(&mut *tx).await?.try_get::<bool,_>("present")? { candidate=format!("{base}-{suffix}");suffix+=1; }
        let position = match request.position {
            Some(p) => p,
            None => query("SELECT coalesce(max(position),-10)+10 AS p FROM mx_workspace.modules")
                .fetch_one(&mut *tx)
                .await?
                .try_get("p")?,
        };
        let uid = Uuid::new_v4().to_string();
        let now = chrono::Utc::now().timestamp_millis();
        query("INSERT INTO mx_workspace.modules(uid,slug,name,singular_name,description,icon,color,position,config,created_at,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$10)")
            .bind(&uid).bind(candidate).bind(name).bind(singular).bind(description).bind(icon).bind(color).bind(position).bind(Json(config)).bind(now).execute(&mut *tx).await?;
        for level in 0..=3i64 {
            query("INSERT INTO mx_workspace.module_permissions(module_uid,access_level,can_read,can_create,can_update,can_delete,can_configure,can_report,can_attachments) VALUES($1,$2,true,$3,$3,$4,$5,true,true)")
                .bind(&uid).bind(level).bind(level<=2).bind(level<=1).bind(level==0).execute(&mut *tx).await?;
        }
        event(
            &mut tx,
            claims,
            None,
            "module.created",
            json!({"module_uid":uid}),
        )
        .await?;
        let module = definitions(&mut tx, Some(&uid))
            .await?
            .pop()
            .ok_or(Error::Identity)?;
        tx.commit().await?;
        Ok(module)
    }
    pub(crate) async fn workspace_grants(
        &self,
        claims: &Claims,
        user: &str,
    ) -> Result<Option<GrantsView>> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .execute(&mut *tx)
            .await?;
        actor(&mut tx, claims, true).await?;
        let Some(row) = query("SELECT name,access_level FROM mx_workspace.users WHERE uid=$1")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(None);
        };
        let level: i64 = row.try_get("access_level")?;
        let revision=query("SELECT coalesce((SELECT revision FROM mx_workspace.module_access_revisions WHERE user_uid=$1),0) AS revision").bind(user).fetch_one(&mut *tx).await?.try_get("revision")?;
        let definitions = definitions(&mut tx, None).await?;
        let mut grants = account_grants(&mut tx, user).await?;
        let modules = definitions
            .into_iter()
            .map(|m| AccountModuleGrantView {
                module_uid: m.uid.clone(),
                module_name: m.name,
                module_icon: m.icon,
                module_color: m.color,
                module_active: m.active,
                role_permission: m
                    .permissions
                    .into_iter()
                    .find(|p| p.access_level == level)
                    .unwrap_or_else(|| all(level, false)),
                grant: grants.remove(&m.uid).unwrap_or_else(|| denied(&m.uid)),
            })
            .collect();
        tx.commit().await?;
        Ok(Some(GrantsView {
            name: row.try_get("name")?,
            access_level: level,
            revision,
            modules,
        }))
    }
    pub(crate) async fn save_workspace_grants(
        &self,
        claims: &Claims,
        user: &str,
        request: SaveAccountModuleGrantsRequest,
    ) -> Result<SaveGrants> {
        self.require_ready()?;
        if request.revision < 0 || request.grants.len() > 512 {
            return Err(Error::Configuration("the module access request is invalid"));
        }
        let unique: std::collections::HashSet<_> =
            request.grants.iter().map(|g| g.module_uid.trim()).collect();
        if unique.len() != request.grants.len() || unique.iter().any(|s| s.is_empty()) {
            return Err(Error::Configuration("each module may appear only once"));
        }
        let mut tx = self.pool.begin().await?;
        Self::lock_account_pair(&mut tx, claims, user).await?;
        let Some(target) = query("SELECT access_level FROM mx_workspace.users WHERE uid=$1")
            .bind(user)
            .fetch_optional(&mut *tx)
            .await?
        else {
            return Ok(SaveGrants::Missing);
        };
        let level: i64 = target.try_get("access_level")?;
        if level == 0 {
            return Ok(SaveGrants::Administrator);
        }
        query("INSERT INTO mx_workspace.module_access_revisions(user_uid,revision) VALUES($1,0) ON CONFLICT DO NOTHING").bind(user).execute(&mut *tx).await?;
        let row=query("UPDATE mx_workspace.module_access_revisions SET revision=revision+1 WHERE user_uid=$1 AND revision=$2 RETURNING revision").bind(user).bind(request.revision).fetch_optional(&mut *tx).await?;
        let Some(row) = row else {
            let current = query(
                "SELECT revision FROM mx_workspace.module_access_revisions WHERE user_uid=$1",
            )
            .bind(user)
            .fetch_one(&mut *tx)
            .await?
            .try_get("revision")?;
            return Ok(SaveGrants::RevisionConflict(current));
        };
        let revision: i64 = row.try_get("revision")?;
        query("DELETE FROM mx_workspace.module_account_permissions WHERE user_uid=$1")
            .bind(user)
            .execute(&mut *tx)
            .await?;
        for requested in request.grants {
            let uid = requested.module_uid.trim();
            let Some(row)=query("SELECT * FROM mx_workspace.module_permissions WHERE module_uid=$1 AND access_level=$2").bind(uid).bind(level).fetch_optional(&mut *tx).await? else {continue;};
            let permission = intersect(&role(&row)?, &requested);
            if !permission.can_read && !permission.can_configure {
                continue;
            }
            query("INSERT INTO mx_workspace.module_account_permissions(module_uid,user_uid,can_read,can_create,can_update,can_delete,can_configure,can_report,can_attachments,updated_by,updated_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11)")
                .bind(uid).bind(user).bind(permission.can_read).bind(permission.can_create).bind(permission.can_update).bind(permission.can_delete).bind(permission.can_configure).bind(permission.can_report).bind(permission.can_attachments).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        }
        event(
            &mut tx,
            claims,
            Some(user),
            "module.access.changed",
            json!({"user_uid":user,"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok(SaveGrants::Saved(revision))
    }
}
