//! Native async PostgreSQL account operations. Password work never holds a
//! database connection/row lock. Recovery consumption and mutations commit together.
use super::{Database, Error, Result, query};
use crate::{
    api::admin::model::UserSummary,
    middleware::{
        auth::{Claims, SessionBody, access_level_name, valid_access_level},
        totp::verify_totp,
    },
    util::{
        authentication::CredentialStatus,
        credential_worker,
        password::{MAX_PASSWORD_LENGTH, verify_password},
        recovery::recovery_code_digest,
    },
};
use sqlx_core::{row::Row, transaction::Transaction};
use sqlx_postgres::{PgRow, Postgres};
use uuid::Uuid;

// Deliberately no Debug/Serialize: these contain credential material.
pub(crate) struct Credentials {
    pub password: String,
    pub otp: Option<String>,
    pub recovery_code: Option<String>,
}
pub(crate) struct Account {
    pub uid: String,
    pub email: String,
    pub access_level: i64,
    pub auth_version: i64,
    hash: String,
    totp: Option<String>,
}
impl Account {
    fn row(row: PgRow) -> Result<Self> {
        Ok(Self {
            uid: row.try_get("uid")?,
            email: row.try_get("email")?,
            access_level: row.try_get("access_level")?,
            auth_version: row.try_get("auth_version")?,
            hash: row.try_get("password_hash")?,
            totp: row.try_get("totp_secret")?,
        })
    }
    pub(crate) fn matches_claims(&self, claims: &Claims) -> bool {
        self.uid == claims.uid
            && self.email == claims.email
            && self.access_level == claims.access_level
            && self.auth_version == claims.auth_version
    }
}
enum Proof {
    Invalid,
    Valid,
    Recovery(String),
    MissingFactor,
}

pub(crate) struct NewAccount {
    pub email: String,
    pub hash: String,
    pub name: String,
    pub access_level: i64,
}
pub(crate) struct AccountChanges {
    pub email: Option<String>,
    pub name: Option<String>,
    pub hash: Option<String>,
    pub access_level: Option<i64>,
}
pub(crate) enum SecurityAction {
    Begin {
        secret: String,
        now: i64,
    },
    Cancel,
    Confirm {
        otp: String,
        digests: Vec<String>,
        now: i64,
    },
    Disable,
    Regenerate {
        digests: Vec<String>,
        now: i64,
    },
}
pub(crate) enum SecurityOutcome {
    Updated { invalidated: bool },
    AlreadyDisabled,
    AlreadyEnabled,
    NotEnabled,
    NoPending,
    Expired,
    WrongOtp,
    Credentials(CredentialStatus),
}

async fn proof(account: &Account, credentials: Credentials) -> Result<Proof> {
    if credentials.password.is_empty() || credentials.password.len() > MAX_PASSWORD_LENGTH {
        return Ok(Proof::Invalid);
    }
    let hash = account.hash.clone();
    let valid = credential_worker::run(move || verify_password(&credentials.password, &hash))
        .await
        .map_err(|_| Error::Configuration("credential workers are unavailable"))?;
    if !valid {
        return Ok(Proof::Invalid);
    }
    let Some(secret) = &account.totp else {
        return Ok(Proof::Valid);
    };
    if credentials
        .otp
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .is_some_and(|otp| verify_totp(secret, otp, 1))
    {
        return Ok(Proof::Valid);
    }
    if let Some(digest) = credentials
        .recovery_code
        .as_deref()
        .and_then(recovery_code_digest)
    {
        return Ok(Proof::Recovery(digest));
    }
    if credentials.otp.as_deref().unwrap_or("").trim().is_empty()
        && credentials
            .recovery_code
            .as_deref()
            .unwrap_or("")
            .trim()
            .is_empty()
    {
        Ok(Proof::MissingFactor)
    } else {
        Ok(Proof::Invalid)
    }
}

async fn checked(
    tx: &mut Transaction<'_, Postgres>,
    snapshot: &Account,
    proof: Proof,
) -> Result<CredentialStatus> {
    let row=query("SELECT uid,email,access_level,auth_version,password_hash,totp_secret FROM mx_workspace.users WHERE uid=$1 FOR UPDATE")
        .bind(&snapshot.uid).fetch_optional(&mut **tx).await?;
    let Some(row) = row else {
        return Ok(CredentialStatus::Invalid);
    };
    let current = Account::row(row)?;
    if current.auth_version != snapshot.auth_version
        || current.hash != snapshot.hash
        || current.totp != snapshot.totp
        || current.email != snapshot.email
        || current.access_level != snapshot.access_level
    {
        return Ok(CredentialStatus::Invalid);
    }
    Ok(match proof {
        Proof::Valid => CredentialStatus::Valid,
        Proof::Invalid => CredentialStatus::Invalid,
        Proof::MissingFactor => CredentialStatus::SecondFactorRequired,
        Proof::Recovery(digest) => {
            if query("DELETE FROM mx_workspace.user_recovery_codes WHERE user_uid=$1 AND code_digest=$2 RETURNING user_uid")
                .bind(&snapshot.uid).bind(digest).fetch_optional(&mut **tx).await?.is_some() { CredentialStatus::Valid } else { CredentialStatus::Invalid }
        }
    })
}

fn validate_changes(changes: &AccountChanges) -> Result<()> {
    if changes.access_level.is_some_and(|a| !valid_access_level(a))
        || changes
            .hash
            .as_ref()
            .is_some_and(|h| !h.starts_with("$argon2id$"))
    {
        return Err(Error::Configuration(
            "invalid account role or password encoding",
        ));
    }
    Ok(())
}
async fn change(tx: &mut Transaction<'_, Postgres>, uid: &str, c: &AccountChanges) -> Result<bool> {
    validate_changes(c)?;
    let revoke = c.email.is_some() || c.hash.is_some() || c.access_level.is_some();
    Ok(query("UPDATE mx_workspace.users SET email=coalesce($1,email),name=coalesce($2,name),password_hash=coalesce($3,password_hash),access_level=coalesce($4,access_level),auth_version=auth_version+CASE WHEN $5 THEN 1 ELSE 0 END WHERE uid=$6")
        .bind(&c.email).bind(&c.name).bind(&c.hash).bind(c.access_level).bind(revoke).bind(uid).execute(&mut **tx).await?.rows_affected()==1)
}
pub(super) async fn actor(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    administrator: bool,
) -> Result<()> {
    check_actor(tx, claims, administrator, true).await
}
/// Read authorization is a snapshot, not a writer guard. Avoid WAL-producing
/// row locks on every live/read page; mutation admission still uses actor().
pub(super) async fn read_actor(tx: &mut Transaction<'_, Postgres>, claims: &Claims) -> Result<()> {
    check_actor(tx, claims, false, false).await
}
async fn check_actor(
    tx: &mut Transaction<'_, Postgres>,
    claims: &Claims,
    administrator: bool,
    lock: bool,
) -> Result<()> {
    let suffix = if lock { " FOR SHARE" } else { "" };
    let row = query(&format!(
        "SELECT uid,email,access_level,auth_version FROM mx_workspace.users WHERE uid=$1{suffix}"
    ))
    .bind(&claims.uid)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(r) = row else {
        return Err(Error::Conflict("account authority changed"));
    };
    if r.try_get::<String, _>("uid")? != claims.uid
        || r.try_get::<String, _>("email")? != claims.email
        || r.try_get::<i64, _>("access_level")? != claims.access_level
        || r.try_get::<i64, _>("auth_version")? != claims.auth_version
    {
        return Err(Error::Conflict("account authority changed"));
    }
    if administrator && claims.access_level != 0 {
        return Err(Error::Forbidden);
    }
    Ok(())
}

impl Database {
    pub(crate) async fn account_security(
        &self,
        claims: &Claims,
        credentials: Credentials,
        action: SecurityAction,
    ) -> Result<SecurityOutcome> {
        self.require_ready()?;
        let Some(account) = self.account("uid", &claims.uid).await? else {
            return Ok(SecurityOutcome::Credentials(CredentialStatus::Invalid));
        };
        if !account.matches_claims(claims) {
            return Ok(SecurityOutcome::Credentials(CredentialStatus::Invalid));
        }
        if account.totp.is_some()
            && matches!(
                action,
                SecurityAction::Begin { .. } | SecurityAction::Cancel
            )
        {
            return Ok(SecurityOutcome::AlreadyEnabled);
        }
        if account.totp.is_none() && matches!(action, SecurityAction::Regenerate { .. }) {
            return Ok(SecurityOutcome::NotEnabled);
        }
        let already_disabled = account.totp.is_none() && matches!(action, SecurityAction::Disable);
        let proof = if already_disabled {
            Proof::Valid
        } else {
            proof(&account, credentials).await?
        };
        let mut tx = self.pool.begin().await?;
        let status = checked(&mut tx, &account, proof).await?;
        if status != CredentialStatus::Valid {
            return Ok(SecurityOutcome::Credentials(status));
        }
        let mut invalidated = false;
        let mut replacement_codes = None;
        match action {
            SecurityAction::Begin { secret, now } => {
                query("UPDATE mx_workspace.users SET totp_pending_secret=$1,totp_pending_created_at=$2 WHERE uid=$3")
                    .bind(secret).bind(now).bind(&claims.uid).execute(&mut *tx).await?;
            }
            SecurityAction::Cancel => {
                query("UPDATE mx_workspace.users SET totp_pending_secret=NULL,totp_pending_created_at=NULL WHERE uid=$1").bind(&claims.uid).execute(&mut *tx).await?;
            }
            SecurityAction::Confirm { otp, digests, now } => {
                let row=query("SELECT totp_pending_secret,totp_pending_created_at FROM mx_workspace.users WHERE uid=$1")
                    .bind(&claims.uid).fetch_one(&mut *tx).await?;
                let (secret, created): (Option<String>, Option<i64>) = (
                    row.try_get("totp_pending_secret")?,
                    row.try_get("totp_pending_created_at")?,
                );
                let (Some(secret), Some(created)) = (secret, created) else {
                    return Ok(SecurityOutcome::NoPending);
                };
                if now.saturating_sub(created) > 600 {
                    query("UPDATE mx_workspace.users SET totp_pending_secret=NULL,totp_pending_created_at=NULL WHERE uid=$1").bind(&claims.uid).execute(&mut *tx).await?;
                    tx.commit().await?;
                    return Ok(SecurityOutcome::Expired);
                }
                if !verify_totp(&secret, otp.trim(), 1) {
                    return Ok(SecurityOutcome::WrongOtp);
                }
                query("UPDATE mx_workspace.users SET totp_secret=$1,totp_pending_secret=NULL,totp_pending_created_at=NULL,auth_version=auth_version+1 WHERE uid=$2")
                    .bind(secret).bind(&claims.uid).execute(&mut *tx).await?;
                replacement_codes = Some((digests, now));
                invalidated = true;
            }
            SecurityAction::Disable => {
                query("UPDATE mx_workspace.users SET totp_secret=NULL,totp_pending_secret=NULL,totp_pending_created_at=NULL,auth_version=auth_version+$1 WHERE uid=$2")
                    .bind(if already_disabled {0i64}else{1}).bind(&claims.uid).execute(&mut *tx).await?;
                query("DELETE FROM mx_workspace.user_recovery_codes WHERE user_uid=$1")
                    .bind(&claims.uid)
                    .execute(&mut *tx)
                    .await?;
                invalidated = !already_disabled;
            }
            SecurityAction::Regenerate { digests, now } => {
                query("UPDATE mx_workspace.users SET auth_version=auth_version+1 WHERE uid=$1")
                    .bind(&claims.uid)
                    .execute(&mut *tx)
                    .await?;
                replacement_codes = Some((digests, now));
                invalidated = true;
            }
        }
        if let Some((digests, now)) = replacement_codes {
            query("DELETE FROM mx_workspace.user_recovery_codes WHERE user_uid=$1")
                .bind(&claims.uid)
                .execute(&mut *tx)
                .await?;
            for digest in digests {
                query("INSERT INTO mx_workspace.user_recovery_codes(user_uid,code_digest,created_at) VALUES($1,$2,$3)")
                    .bind(&claims.uid).bind(digest).bind(now).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        Ok(if already_disabled {
            SecurityOutcome::AlreadyDisabled
        } else {
            SecurityOutcome::Updated { invalidated }
        })
    }
    pub(crate) async fn account_count(&self) -> Result<i64> {
        self.require_ready()?;
        Ok(query("SELECT count(*) AS n FROM mx_workspace.users")
            .fetch_one(&self.pool)
            .await?
            .try_get("n")?)
    }
    pub(crate) async fn account(&self, filter: &str, value: &str) -> Result<Option<Account>> {
        self.require_ready()?;
        if !matches!(filter, "uid" | "email") {
            return Err(Error::Configuration("invalid account filter"));
        }
        query("SELECT uid,email,access_level,auth_version,password_hash,totp_secret FROM mx_workspace.users WHERE ($1='uid' AND uid=$2) OR ($1='email' AND email=$2)")
            .bind(filter).bind(value).fetch_optional(&self.pool).await?.map(Account::row).transpose()
    }
    pub(crate) async fn authenticate_account(
        &self,
        email: &str,
        credentials: Credentials,
    ) -> Result<(Option<Account>, CredentialStatus)> {
        self.require_ready()?;
        let Some(account) = self.account("email", email).await? else {
            return Ok((None, CredentialStatus::Invalid));
        };
        let proof = proof(&account, credentials).await?;
        let mut tx = self.pool.begin().await?;
        let status = checked(&mut tx, &account, proof).await?;
        if status == CredentialStatus::Valid {
            tx.commit().await?;
        }
        Ok((Some(account), status))
    }
    pub(crate) async fn insert_account(
        &self,
        new: NewAccount,
        administrator: Option<&Claims>,
    ) -> Result<Option<String>> {
        self.require_ready()?;
        validate_changes(&AccountChanges {
            email: None,
            name: None,
            hash: Some(new.hash.clone()),
            access_level: Some(new.access_level),
        })?;
        let mut tx = self.pool.begin().await?;
        if let Some(claims) = administrator {
            actor(&mut tx, claims, true).await?;
        } else {
            // Only first-account creation is serialized across instances.
            query("SELECT pg_advisory_xact_lock(72020353187002)")
                .execute(&mut *tx)
                .await?;
            if new.access_level != 0 {
                return Err(Error::Configuration(
                    "bootstrap account must be administrator",
                ));
            }
            let count: i64 = query("SELECT count(*) AS n FROM mx_workspace.users")
                .fetch_one(&mut *tx)
                .await?
                .try_get("n")?;
            if count != 0 {
                return Ok(None);
            }
        }
        let uid = Uuid::new_v4().to_string();
        query("INSERT INTO mx_workspace.users(uid,email,password_hash,name,created_at,access_level) VALUES($1,$2,$3,$4,$5,$6)")
            .bind(&uid).bind(new.email).bind(new.hash).bind(new.name).bind(chrono::Utc::now().timestamp()).bind(new.access_level).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(Some(uid))
    }
    pub(crate) async fn account_session(&self, claims: &Claims) -> Result<Option<SessionBody>> {
        self.require_ready()?;
        let row=query("SELECT u.uid,u.email,u.name,u.access_level,u.totp_secret IS NOT NULL AS totp_enabled,u.totp_pending_secret IS NOT NULL AS totp_pending,(SELECT count(*) FROM mx_workspace.user_recovery_codes r WHERE r.user_uid=u.uid) AS codes,(SELECT updated_at FROM mx_workspace.asset_slots p WHERE p.kind='profile_photo' AND p.owner_uid=u.uid AND p.object_uid IS NOT NULL) AS photo FROM mx_workspace.users u WHERE uid=$1 AND auth_version=$2 AND access_level=$3 AND email=$4")
            .bind(&claims.uid).bind(claims.auth_version).bind(claims.access_level).bind(&claims.email).fetch_optional(&self.pool).await?;
        row.map(|r| -> Result<_> {
            Ok(SessionBody {
                uid: r.try_get("uid")?,
                email: r.try_get("email")?,
                name: r.try_get("name")?,
                access_level: r.try_get("access_level")?,
                access_name: access_level_name(r.try_get("access_level")?).into(),
                totp_enabled: r.try_get("totp_enabled")?,
                totp_enrollment_pending: r.try_get("totp_pending")?,
                recovery_codes_remaining: r.try_get("codes")?,
                profile_photo_updated_at: r.try_get("photo")?,
            })
        })
        .transpose()
    }
    pub(crate) async fn list_accounts(
        &self,
        claims: &Claims,
        filter: &str,
        value: &str,
    ) -> Result<Vec<UserSummary>> {
        self.require_ready()?;
        if !matches!(filter, "uid" | "email" | "all") {
            return Err(Error::Configuration("invalid account filter"));
        }
        let mut tx = self.pool.begin().await?;
        actor(&mut tx, claims, true).await?;
        let rows=query("SELECT u.uid,u.email,u.name,u.access_level,u.totp_secret IS NOT NULL AS totp_enabled,(SELECT updated_at FROM mx_workspace.asset_slots p WHERE p.kind='profile_photo' AND p.owner_uid=u.uid AND p.object_uid IS NOT NULL) AS photo FROM mx_workspace.users u WHERE $1='all' OR ($1='uid' AND uid=$2) OR ($1='email' AND email=$2) ORDER BY email")
            .bind(filter).bind(value).fetch_all(&mut *tx).await?;
        let values = rows
            .into_iter()
            .map(|r| -> Result<_> {
                Ok(UserSummary {
                    uid: r.try_get("uid")?,
                    email: r.try_get("email")?,
                    name: r.try_get("name")?,
                    access_level: r.try_get("access_level")?,
                    access_name: access_level_name(r.try_get("access_level")?).into(),
                    totp_enabled: r.try_get("totp_enabled")?,
                    profile_photo_updated_at: r.try_get("photo")?,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        tx.commit().await?;
        Ok(values)
    }
    /// Lock actor and target in stable order, not opposite order for two admins.
    pub(super) async fn lock_account_pair(
        tx: &mut Transaction<'_, Postgres>,
        claims: &Claims,
        target: &str,
    ) -> Result<()> {
        query("SELECT uid FROM mx_workspace.users WHERE uid=$1 OR uid=$2 ORDER BY uid FOR UPDATE")
            .bind(&claims.uid)
            .bind(target)
            .fetch_all(&mut **tx)
            .await?;
        actor(tx, claims, true).await
    }
    pub(crate) async fn admin_change_account(
        &self,
        claims: &Claims,
        target: &str,
        filter: &str,
        value: &str,
        changes: Option<AccountChanges>,
    ) -> Result<bool> {
        self.require_ready()?;
        let mut tx = self.pool.begin().await?;
        Self::lock_account_pair(&mut tx, claims, target).await?;
        let still_matches:bool=query("SELECT EXISTS(SELECT 1 FROM mx_workspace.users WHERE uid=$1 AND (($2='uid' AND uid=$3) OR ($2='email' AND email=$3))) AS matches")
            .bind(target).bind(filter).bind(value).fetch_one(&mut *tx).await?.try_get("matches")?;
        if !still_matches {
            return Ok(false);
        }
        if target == claims.uid
            && (changes.as_ref().is_none()
                || changes
                    .as_ref()
                    .is_some_and(|c| c.access_level.is_some_and(|a| a != claims.access_level)))
        {
            return Err(Error::Conflict(
                "self-management operation is not permitted here",
            ));
        }
        let changed = if let Some(changes) = changes {
            change(&mut tx, target, &changes).await?
        } else {
            query("DELETE FROM mx_workspace.users WHERE uid=$1")
                .bind(target)
                .execute(&mut *tx)
                .await?
                .rows_affected()
                == 1
        };
        tx.commit().await?;
        Ok(changed)
    }
    pub(crate) async fn self_change_account(
        &self,
        claims: &Claims,
        credentials: Credentials,
        expected_email: Option<&str>,
        changes: Option<AccountChanges>,
    ) -> Result<CredentialStatus> {
        self.require_ready()?;
        let Some(account) = self.account("uid", &claims.uid).await? else {
            return Ok(CredentialStatus::Invalid);
        };
        if !account.matches_claims(claims) || expected_email.is_some_and(|e| e != account.email) {
            return Ok(CredentialStatus::Invalid);
        }
        if changes.as_ref().is_some_and(|c| c.access_level.is_some()) {
            return Err(Error::Configuration(
                "self-service cannot change account role",
            ));
        }
        let proof = proof(&account, credentials).await?;
        let mut tx = self.pool.begin().await?;
        let status = checked(&mut tx, &account, proof).await?;
        if status != CredentialStatus::Valid {
            return Ok(status);
        }
        if let Some(changes) = changes {
            change(&mut tx, &claims.uid, &changes).await?;
        } else {
            query("DELETE FROM mx_workspace.users WHERE uid=$1")
                .bind(&claims.uid)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(status)
    }
    pub(crate) async fn admin_reset_account(
        &self,
        claims: &Claims,
        target: &str,
        credentials: Credentials,
        new_hash: Option<String>,
    ) -> Result<(bool, CredentialStatus)> {
        self.require_ready()?;
        let Some(account) = self.account("uid", &claims.uid).await? else {
            return Ok((false, CredentialStatus::Invalid));
        };
        if !account.matches_claims(claims) || account.access_level != 0 {
            return Ok((false, CredentialStatus::Invalid));
        }
        let proof = proof(&account, credentials).await?;
        let mut tx = self.pool.begin().await?;
        Self::lock_account_pair(&mut tx, claims, target).await?;
        let status = checked(&mut tx, &account, proof).await?;
        if status != CredentialStatus::Valid {
            return Ok((false, status));
        }
        let changed = if let Some(hash) = new_hash {
            change(
                &mut tx,
                target,
                &AccountChanges {
                    email: None,
                    name: None,
                    hash: Some(hash),
                    access_level: None,
                },
            )
            .await?
        } else {
            query("DELETE FROM mx_workspace.user_recovery_codes WHERE user_uid=$1")
                .bind(target)
                .execute(&mut *tx)
                .await?;
            query("UPDATE mx_workspace.users SET totp_secret=NULL,totp_pending_secret=NULL,totp_pending_created_at=NULL,auth_version=auth_version+1 WHERE uid=$1")
                .bind(target).execute(&mut *tx).await?.rows_affected()==1
        };
        tx.commit().await?;
        Ok((changed, status))
    }
}
