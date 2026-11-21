use super::{Database, Error, Result, accounts::read_actor, modules::can, query, schema};
use crate::{api::mx::privacy, middleware::auth::Claims};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::Postgres;
async fn admission(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    module: &str,
    uid: &str,
) -> Result<String> {
    read_actor(tx, claims).await?;
    if !can(tx, claims, module, "read").await? {
        return Err(Error::Forbidden);
    }
    let row=query("SELECT r.creator_uid,m.config FROM mx_workspace.records r JOIN mx_workspace.modules m ON m.uid=r.module_uid WHERE r.uid=$1 AND r.module_uid=$2")
        .bind(uid).bind(module).fetch_optional(&mut **tx).await?.ok_or(Error::NotFound)?;
    let creator: String = row.try_get("creator_uid")?;
    if claims.access_level != 0
        && row.try_get::<Json<Value>, _>("config")?.0["record_visibility"] == "creator"
        && creator != claims.uid
    {
        return Err(Error::NotFound);
    }
    Ok(creator)
}
impl Database {
    pub(crate) async fn workspace_record_versions(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        admission(&mut tx, claims, module, uid).await?;
        let rows=query("SELECT v.uid,v.version_no,v.event,v.actor_uid,coalesce(u.name,v.actor_uid) AS actor_name,v.created_at FROM mx_workspace.record_versions v LEFT JOIN mx_workspace.users u ON u.uid=v.actor_uid WHERE v.record_uid=$1 ORDER BY version_no DESC")
            .bind(uid).fetch_all(&mut *tx).await?;
        let versions=rows.into_iter().map(|r|->Result<_>{Ok(json!({"uid":r.try_get::<String,_>("uid")?,"version":r.try_get::<i64,_>("version_no")?,"event":r.try_get::<String,_>("event")?,"actor_uid":r.try_get::<String,_>("actor_uid")?,"actor_name":r.try_get::<String,_>("actor_name")?,"created_at":r.try_get::<i64,_>("created_at")?}))}).collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(json!({"versions":versions}))
    }
    pub(crate) async fn workspace_record_version(
        &self,
        claims: &Claims,
        module: &str,
        uid: &str,
        version: &str,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let creator = admission(&mut tx, claims, module, uid).await?;
        let r=query("SELECT v.*,coalesce(u.name,v.actor_uid) AS actor_name FROM mx_workspace.record_versions v LEFT JOIN mx_workspace.users u ON u.uid=v.actor_uid WHERE v.record_uid=$1 AND v.uid=$2")
            .bind(uid).bind(version).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let mut snapshot = r.try_get::<Json<Value>, _>("snapshot")?.0;
        let hidden = privacy::restricted(
            &schema::fields(&mut tx, module, true).await?,
            creator == claims.uid,
            claims.access_level,
        );
        if let Some(v) = snapshot["values"].as_object_mut() {
            v.retain(|key, _| !hidden.contains(key));
        }
        let fields = schema::fields(&mut tx, module, true).await?;
        let attachments_allowed = can(&mut tx, claims, module, "attachments").await?;
        if let Some(files) = snapshot["attachments"].as_array_mut() {
            files.retain(|v| {
                attachments_allowed
                    && fields.iter().any(|f| {
                        v["attachment_field_uid"] == f.uid
                            && privacy::field_allowed(f, creator == claims.uid, claims.access_level)
                    })
            });
        }
        let value = json!({"uid":version,"record_uid":uid,"module_uid":module,"version":r.try_get::<i64,_>("version_no")?,"event":r.try_get::<String,_>("event")?,"actor_uid":r.try_get::<String,_>("actor_uid")?,"actor_name":r.try_get::<String,_>("actor_name")?,"created_at":r.try_get::<i64,_>("created_at")?,"values":snapshot["values"],"attachments":snapshot["attachments"],"restricted_fields":hidden,"creator_uid":creator});
        tx.commit().await?;
        Ok(value)
    }
}
