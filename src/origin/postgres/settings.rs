use super::{
    Database, Error, Result,
    accounts::{actor, read_actor},
    modules::event,
    query,
};
use crate::{
    api::{
        deployment::{DeploymentConfig, normalize_config},
        preferences::{UserPreferences, validate},
    },
    middleware::auth::Claims,
};
use serde_json::json;
use sqlx_core::{row::Row, types::Json};

impl Database {
    pub(crate) async fn save_upload_policy(
        &self,
        claims: &Claims,
        revision: i64,
        settings: crate::api::deployment::UploadSettings,
    ) -> Result<Option<(i64, DeploymentConfig, i64)>> {
        self.require_ready()?;
        crate::api::upload_limits::validate(&settings).map_err(Error::Configuration)?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        let row = query(
            "SELECT revision,config FROM mx_workspace.deployment_config WHERE singleton FOR UPDATE",
        )
        .fetch_one(&mut *tx)
        .await?;
        if row.try_get::<i64, _>("revision")? != revision {
            return Ok(None);
        }
        let mut config = normalize_config(row.try_get::<Json<DeploymentConfig>, _>("config")?.0);
        config.uploads = settings;
        let now = chrono::Utc::now().timestamp_millis();
        let next=query("UPDATE mx_workspace.deployment_config SET config=$1,revision=revision+1,updated_at=$2 WHERE singleton RETURNING revision").bind(Json(&config)).bind(now).fetch_one(&mut *tx).await?.try_get("revision")?;
        event(
            &mut tx,
            claims,
            None,
            "deployment.updated",
            json!({"revision":next}),
        )
        .await?;
        tx.commit().await?;
        Ok(Some((next, config, now)))
    }
    pub(crate) async fn deployment_settings(&self) -> Result<(i64, DeploymentConfig, i64)> {
        self.require_ready()?;
        let row = query(
            "SELECT revision,config,updated_at FROM mx_workspace.deployment_config WHERE singleton",
        )
        .fetch_one(&self.pool)
        .await?;
        Ok((
            row.try_get("revision")?,
            normalize_config(row.try_get::<Json<DeploymentConfig>, _>("config")?.0),
            row.try_get("updated_at")?,
        ))
    }
    pub(crate) async fn save_deployment_settings(
        &self,
        claims: &Claims,
        mut config: DeploymentConfig,
    ) -> Result<(i64, DeploymentConfig, i64)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        let existing =
            query("SELECT config FROM mx_workspace.deployment_config WHERE singleton FOR UPDATE")
                .fetch_one(&mut *tx)
                .await?
                .try_get::<Json<DeploymentConfig>, _>("config")?
                .0;
        // Branding saves must not undo independently edited upload policy.
        config.uploads = existing.uploads;
        let now = chrono::Utc::now().timestamp_millis();
        let revision=query("UPDATE mx_workspace.deployment_config SET config=$1,revision=revision+1,updated_at=$2 WHERE singleton RETURNING revision")
            .bind(Json(&config)).bind(now).fetch_one(&mut *tx).await?.try_get("revision")?;
        event(
            &mut tx,
            claims,
            None,
            "deployment.updated",
            json!({"revision":revision}),
        )
        .await?;
        tx.commit().await?;
        Ok((revision, config, now))
    }
    pub(crate) async fn account_preferences(
        &self,
        claims: &Claims,
    ) -> Result<(i64, UserPreferences, i64)> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        read_actor(&mut tx, claims).await?;
        let row=query("SELECT revision,preferences,updated_at FROM mx_workspace.user_preferences WHERE user_uid=$1").bind(&claims.uid).fetch_optional(&mut *tx).await?;
        let result = match row {
            Some(row) => (
                row.try_get("revision")?,
                row.try_get::<Json<UserPreferences>, _>("preferences")?.0,
                row.try_get("updated_at")?,
            ),
            None => (0, UserPreferences::default(), 0),
        };
        tx.commit().await?;
        Ok(result)
    }
    pub(crate) async fn save_account_preferences(
        &self,
        claims: &Claims,
        preferences: &UserPreferences,
        expected: Option<i64>,
    ) -> Result<Option<(i64, i64)>> {
        self.require_ready()?;
        validate(preferences).map_err(Error::Configuration)?;
        let mut tx = self.pool.begin().await?;
        // Existing account row serializes this account's first INSERT as well
        // as later CAS updates, without a global preference writer queue.
        query("SELECT uid FROM mx_workspace.users WHERE uid=$1 FOR UPDATE")
            .bind(&claims.uid)
            .fetch_optional(&mut *tx)
            .await?;
        actor(&mut tx, claims, false).await?;
        let row = query("SELECT revision FROM mx_workspace.user_preferences WHERE user_uid=$1")
            .bind(&claims.uid)
            .fetch_optional(&mut *tx)
            .await?;
        let current = match row {
            Some(row) => row.try_get::<i64, _>("revision")?,
            None => 0,
        };
        if expected.is_some_and(|expected| expected != current) {
            return Ok(None);
        }
        let now = chrono::Utc::now().timestamp_millis();
        query("INSERT INTO mx_workspace.user_preferences(user_uid,revision,preferences,updated_at) VALUES($1,1,$2,$3) ON CONFLICT(user_uid) DO UPDATE SET revision=mx_workspace.user_preferences.revision+1,preferences=excluded.preferences,updated_at=excluded.updated_at")
            .bind(&claims.uid).bind(Json(preferences)).bind(now).execute(&mut *tx).await?;
        event(
            &mut tx,
            claims,
            Some(&claims.uid),
            "preferences.updated",
            json!({"revision":current+1}),
        )
        .await?;
        tx.commit().await?;
        Ok(Some((current + 1, now)))
    }
}
