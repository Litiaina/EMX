//! Revision-bound small assets. Network transfers never hold a transaction.
use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::event,
    query,
};
use crate::{
    api::deployment::{DeploymentConfig, normalize_config},
    middleware::auth::Claims,
};
use serde_json::{Value, json};
use sqlx_core::{row::Row, transaction::Transaction, types::Json};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Photo,
    Sound,
    Logo,
}
impl Kind {
    pub(crate) fn key(self) -> &'static str {
        match self {
            Self::Photo => "profile_photo",
            Self::Sound => "notification_sound",
            Self::Logo => "deployment_logo",
        }
    }
    pub(crate) fn owner<'a>(self, claims: &'a Claims) -> &'a str {
        if self == Self::Logo {
            "deployment"
        } else {
            &claims.uid
        }
    }
}
pub(crate) struct AssetUpload {
    pub operation: Uuid,
    pub kind: Kind,
    pub name: String,
    pub mime: String,
    pub size: i64,
    pub sha256: String,
}
impl AssetUpload {
    pub(crate) fn logical(&self, claims: &Claims) -> String {
        format!(
            "__origin/assets/{}/{}/{}",
            self.kind.key(),
            self.kind.owner(claims),
            self.operation
        )
    }
}
async fn authorize(tx: &mut Transaction<'_, Postgres>, claims: &Claims, kind: Kind) -> Result<()> {
    actor(tx, claims, kind == Kind::Logo).await
}
fn metadata(kind: Kind, owner: &str, row: &PgRow) -> Result<Value> {
    let updated: i64 = row.try_get("updated_at")?;
    let url = match kind {
        Kind::Photo => format!("/mx/v1/account/profile-photo/{owner}?v={updated}"),
        Kind::Sound => format!("/mx/v1/account/notification-sound?v={updated}"),
        Kind::Logo => format!("/mx/v1/deployment/logo?v={updated}"),
    };
    Ok(
        json!({"exists":true,"file_name":row.try_get::<String,_>("file_name")?,"mime_type":row.try_get::<String,_>("mime_type")?,"size":row.try_get::<i64,_>("total_bytes")?,"updated_at":updated,"url":url}),
    )
}
async fn changed(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    kind: Kind,
    stamp: i64,
    exists: bool,
) -> Result<()> {
    match kind {
        Kind::Photo => event(
            tx,
            claims,
            None,
            "profile.updated",
            json!({"uid":claims.uid,"profile_photo_updated_at":if exists{Some(stamp)}else{None}}),
        )
        .await?,
        Kind::Sound => {
            event(
                tx,
                claims,
                Some(&claims.uid),
                "preferences.updated",
                json!({"notification_sound":exists,"updated_at":stamp}),
            )
            .await?
        }
        Kind::Logo => {
            let row=query("SELECT revision,config FROM mx_workspace.deployment_config WHERE singleton FOR UPDATE").fetch_one(&mut **tx).await?;
            let revision: i64 = row.try_get("revision")?;
            let mut config =
                normalize_config(row.try_get::<Json<DeploymentConfig>, _>("config")?.0);
            config.branding.logo_url = format!("/mx/v1/deployment/logo?v={}", revision + 1);
            query("UPDATE mx_workspace.deployment_config SET revision=revision+1,config=$1,updated_at=$2 WHERE singleton").bind(Json(config)).bind(stamp).execute(&mut **tx).await?;
            event(
                tx,
                claims,
                None,
                "deployment.updated",
                json!({"revision":revision+1,"branding":"logo"}),
            )
            .await?;
        }
    }
    Ok(())
}
impl Database {
    pub(crate) async fn authorize_asset_upload(&self, claims: &Claims, kind: Kind) -> Result<()> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        authorize(&mut tx, claims, kind).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn begin_asset(&self, claims: &Claims, upload: &AssetUpload) -> Result<()> {
        self.require_ready()?;
        if !(1..=5 * 1024 * 1024).contains(&upload.size)
            || upload.name.is_empty()
            || upload.name.len() > 255
            || upload.name.chars().any(char::is_control)
        {
            return Err(Error::Validation(
                "Select a file between 1 byte and 5 MiB with a valid file name.".into(),
            ));
        }
        let mut tx = self.pool.begin().await?;
        authorize(&mut tx, claims, upload.kind).await?;
        let owner = upload.kind.owner(claims);
        query("INSERT INTO mx_workspace.asset_slots(kind,owner_uid,account_uid) VALUES($1,$2,$3) ON CONFLICT DO NOTHING")
            .bind(upload.kind.key()).bind(owner).bind(if upload.kind==Kind::Logo{None}else{Some(owner)}).execute(&mut *tx).await?;
        let revision:i64=query("SELECT revision FROM mx_workspace.asset_slots WHERE kind=$1 AND owner_uid=$2 FOR UPDATE")
            .bind(upload.kind.key()).bind(owner).fetch_one(&mut *tx).await?.try_get("revision")?;
        query("INSERT INTO mx_workspace.asset_uploads(operation_uid,kind,owner_uid,actor_uid,auth_version,base_revision,file_name,mime_type,total_bytes,sha256,created_at) VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11) ON CONFLICT DO NOTHING")
            .bind(upload.operation).bind(upload.kind.key()).bind(owner).bind(&claims.uid).bind(claims.auth_version).bind(revision).bind(&upload.name).bind(&upload.mime).bind(upload.size).bind(&upload.sha256).bind(chrono::Utc::now().timestamp_millis()).execute(&mut *tx).await?;
        let matched:bool=query("SELECT kind=$2 AND owner_uid=$3 AND actor_uid=$4 AND auth_version=$5 AND file_name=$6 AND mime_type=$7 AND total_bytes=$8 AND sha256=$9 AS matched FROM mx_workspace.asset_uploads WHERE operation_uid=$1")
            .bind(upload.operation).bind(upload.kind.key()).bind(owner).bind(&claims.uid).bind(claims.auth_version).bind(&upload.name).bind(&upload.mime).bind(upload.size).bind(&upload.sha256).fetch_one(&mut *tx).await?.try_get("matched")?;
        if !matched {
            return Err(Error::Conflict(
                "This upload operation belongs to another asset or different content.",
            ));
        }
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn publish_asset(
        &self,
        claims: &Claims,
        upload: &AssetUpload,
        object: Uuid,
    ) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        authorize(&mut tx, claims, upload.kind).await?;
        let owner = upload.kind.owner(claims);
        let slot = query(
            "SELECT * FROM mx_workspace.asset_slots WHERE kind=$1 AND owner_uid=$2 FOR UPDATE",
        )
        .bind(upload.kind.key())
        .bind(owner)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(Error::NotFound)?;
        let intent =
            query("SELECT * FROM mx_workspace.asset_uploads WHERE operation_uid=$1 FOR UPDATE")
                .bind(upload.operation)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Error::NotFound)?;
        if intent.try_get::<String, _>("kind")? != upload.kind.key()
            || intent.try_get::<String, _>("owner_uid")? != owner
            || intent.try_get::<String, _>("actor_uid")? != claims.uid
            || intent.try_get::<i64, _>("auth_version")? != claims.auth_version
            || intent.try_get::<String, _>("sha256")? != upload.sha256
            || intent.try_get::<String, _>("file_name")? != upload.name
            || intent.try_get::<String, _>("mime_type")? != upload.mime
            || intent.try_get::<i64, _>("total_bytes")? != upload.size
        {
            return Err(Error::Conflict(
                "This upload operation belongs to another asset or different content.",
            ));
        }
        let revision: i64 = slot.try_get("revision")?;
        if let Some(published) = intent.try_get::<Option<i64>, _>("published_revision")? {
            if revision == published
                && slot.try_get::<Option<Uuid>, _>("object_uid")? == Some(object)
            {
                tx.commit().await?;
                return metadata(upload.kind, owner, &slot);
            }
            return Err(Error::Conflict(
                "A newer asset choice has replaced this upload. Nothing was overwritten.",
            ));
        }
        if revision != intent.try_get::<i64, _>("base_revision")? {
            return Err(Error::Conflict(
                "The asset changed while this upload was being saved. Nothing was overwritten.",
            ));
        }
        let valid:bool=query("SELECT EXISTS(SELECT FROM mx_origin.objects o JOIN mx_origin.object_payloads p ON p.object_uid=o.uid WHERE o.uid=$1 AND o.operation_uid=$2 AND o.logical_key=$3 AND o.state='ready' AND o.total_bytes=$4 AND o.content_type=$5 AND p.sha256=$6) AS valid")
            .bind(object).bind(upload.operation).bind(upload.logical(claims)).bind(upload.size).bind(&upload.mime).bind(&upload.sha256).fetch_one(&mut *tx).await?.try_get("valid")?;
        if !valid {
            return Err(Error::Conflict(
                "Native storage has not confirmed this asset's original payload.",
            ));
        }
        let now = chrono::Utc::now()
            .timestamp_millis()
            .max(slot.try_get::<i64, _>("updated_at")? + 1);
        let row=query("UPDATE mx_workspace.asset_slots SET revision=revision+1,object_uid=$3,file_name=$4,mime_type=$5,total_bytes=$6,updated_at=$7 WHERE kind=$1 AND owner_uid=$2 RETURNING *")
            .bind(upload.kind.key()).bind(owner).bind(object).bind(&upload.name).bind(&upload.mime).bind(upload.size).bind(now).fetch_one(&mut *tx).await?;
        query("UPDATE mx_workspace.asset_uploads SET published_revision=$2 WHERE operation_uid=$1")
            .bind(upload.operation)
            .bind(revision + 1)
            .execute(&mut *tx)
            .await?;
        query("DELETE FROM mx_origin.object_references WHERE object_uid=$1 AND owner_kind='workspace_upload' AND owner_uid=$2")
            .bind(object).bind(upload.operation.to_string()).execute(&mut *tx).await?;
        changed(&mut tx, claims, upload.kind, now, true).await?;
        tx.commit().await?;
        metadata(upload.kind, owner, &row)
    }
    pub(crate) async fn delete_asset(&self, claims: &Claims, kind: Kind) -> Result<()> {
        self.require_ready()?;
        if kind == Kind::Logo {
            return Err(Error::Forbidden);
        }
        let mut tx = self.pool.begin().await?;
        authorize(&mut tx, claims, kind).await?;
        // Create a tombstone even if no asset was published yet: this delete
        // must invalidate any upload admitted before it.
        query("INSERT INTO mx_workspace.asset_slots(kind,owner_uid,account_uid) VALUES($1,$2,$2) ON CONFLICT DO NOTHING")
            .bind(kind.key()).bind(&claims.uid).execute(&mut *tx).await?;
        let stamp:i64=query("UPDATE mx_workspace.asset_slots SET revision=revision+1,object_uid=NULL,file_name=NULL,mime_type=NULL,total_bytes=NULL,updated_at=GREATEST(updated_at+1,$3) WHERE kind=$1 AND owner_uid=$2 RETURNING updated_at")
            .bind(kind.key()).bind(&claims.uid).bind(chrono::Utc::now().timestamp_millis()).fetch_one(&mut *tx).await?.try_get("updated_at")?;
        changed(&mut tx, claims, kind, stamp, false).await?;
        tx.commit().await?;
        Ok(())
    }
    pub(crate) async fn asset_info(&self, claims: &Claims, kind: Kind) -> Result<Value> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let row=query("SELECT * FROM mx_workspace.asset_slots WHERE kind=$1 AND owner_uid=$2 AND object_uid IS NOT NULL")
            .bind(kind.key()).bind(kind.owner(claims)).fetch_optional(&mut *tx).await?;
        let value = match row {
            Some(row) => metadata(kind, kind.owner(claims), &row)?,
            None => json!({"exists":false}),
        };
        tx.commit().await?;
        Ok(value)
    }
    pub(crate) async fn pin_asset(
        &self,
        claims: Option<&Claims>,
        kind: Kind,
        owner: &str,
    ) -> Result<(Value, Uuid, Uuid, Option<String>)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        if kind != Kind::Logo {
            let claims = claims.ok_or(Error::Forbidden)?;
            read_actor(&mut tx, claims).await?;
            if kind == Kind::Sound && owner != claims.uid {
                return Err(Error::NotFound);
            }
        } else if owner != "deployment" {
            return Err(Error::NotFound);
        }
        let row=query("SELECT a.*,p.sha256 FROM mx_workspace.asset_slots a LEFT JOIN mx_origin.object_payloads p ON p.object_uid=a.object_uid WHERE a.kind=$1 AND a.owner_uid=$2 AND a.object_uid IS NOT NULL FOR SHARE OF a")
            .bind(kind.key()).bind(owner).fetch_optional(&mut *tx).await?.ok_or(Error::NotFound)?;
        let object: Uuid = row.try_get("object_uid")?;
        let pin = Uuid::new_v4();
        query("INSERT INTO mx_origin.retention_pins VALUES($1,$2,'reader')")
            .bind(pin)
            .bind(object)
            .execute(&mut *tx)
            .await?;
        let result = (
            metadata(kind, owner, &row)?,
            object,
            pin,
            row.try_get("sha256")?,
        );
        tx.commit().await?;
        Ok(result)
    }
}
