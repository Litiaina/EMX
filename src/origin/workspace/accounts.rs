//! Existing account HTTP contracts, backed exclusively by PostgreSQL.
use super::WorkspaceDatabase;
use crate::{
    api::{
        account::model::{PasswordChangeRequest, ProfileUpdateRequest},
        admin::model::{
            AdminPasswordResetRequest, AdminSecurityResetRequest, CreateUserRequest, FilterRequest,
            ModifySuperUserRequest,
        },
        user::model::{AuthModifyUserRequest, DeleteUserRequest},
    },
    middleware::auth::{ACCESS_EDITOR, Claims, valid_access_level},
    origin::postgres::{
        Error,
        accounts::{AccountChanges, Credentials, NewAccount},
    },
    util::{
        authentication::CredentialStatus,
        credential_worker,
        password::{hash_password, validate_new_password},
    },
};
use axum::{Json, extract::Path, http::StatusCode};
use serde_json::{Value, json};
type ApiError = (StatusCode, Json<Value>);
type Reply = Result<(StatusCode, Json<Value>), ApiError>;
use crate::api::account::model::{
    RecoveryCodesResponse, SecurityReauthRequest, TotpConfirmRequest, TotpEnrollmentRequest,
    TotpEnrollmentResponse,
};
use crate::origin::postgres::accounts::{SecurityAction, SecurityOutcome};
use crate::util::{
    qr::generate_qr_image,
    randomizer::generate_random_base32,
    recovery::{generate_recovery_codes, recovery_code_digest},
};
use base64::{Engine, engine::general_purpose::STANDARD};

fn security_result(outcome: SecurityOutcome, message: &str) -> Reply {
    match outcome {
        SecurityOutcome::Updated { invalidated } => Ok((
            StatusCode::OK,
            Json(json!({"response":message,"session_invalidated":invalidated})),
        )),
        SecurityOutcome::AlreadyDisabled => Ok((
            StatusCode::OK,
            Json(
                json!({"response":"two-factor authentication is already disabled","session_invalidated":false}),
            ),
        )),
        SecurityOutcome::AlreadyEnabled => Err(response(
            StatusCode::CONFLICT,
            "two-factor authentication is already enabled",
        )),
        SecurityOutcome::NotEnabled => Err(invalid("enable two-factor authentication first")),
        SecurityOutcome::NoPending => Err(invalid("start a new authenticator enrollment first")),
        SecurityOutcome::Expired => Err(invalid("authenticator enrollment expired; start again")),
        SecurityOutcome::WrongOtp => Err(response(
            StatusCode::UNAUTHORIZED,
            "invalid authenticator code",
        )),
        SecurityOutcome::Credentials(status) => {
            credentials(status)?;
            Err(response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "internal server error",
            ))
        }
    }
}
fn password_only(password: String) -> Credentials {
    Credentials {
        password,
        otp: None,
        recovery_code: None,
    }
}
fn digests(codes: &[String]) -> Result<Vec<String>, ApiError> {
    codes
        .iter()
        .map(|c| {
            recovery_code_digest(c)
                .ok_or_else(|| response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error"))
        })
        .collect()
}
fn url_part(value: &str) -> String {
    value
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
pub async fn begin_totp_enrollment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<TotpEnrollmentRequest>,
) -> Result<Json<TotpEnrollmentResponse>, ApiError> {
    if request.password.is_empty() {
        return Err(invalid("current password is required"));
    }
    let secret = generate_random_base32(20);
    let outcome = db
        .account_security(
            &claims,
            password_only(request.password),
            SecurityAction::Begin {
                secret: secret.clone(),
                now: chrono::Utc::now().timestamp(),
            },
        )
        .await
        .map_err(failure)?;
    let _ = security_result(outcome, "enrollment started")?;
    let issuer = crate::origin::DISPLAY_NAME;
    let uri = format!(
        "otpauth://totp/{}?secret={secret}&issuer={issuer}",
        url_part(&format!("{issuer}:{}", claims.email))
    );
    let image = generate_qr_image(uri.clone())
        .await
        .map_err(|_| response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error"))?;
    let mut buffer = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|_| response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error"))?;
    Ok(Json(TotpEnrollmentResponse {
        secret,
        otpauth_uri: uri,
        qr_code_data_url: format!(
            "data:image/png;base64,{}",
            STANDARD.encode(buffer.into_inner())
        ),
        expires_in: 600,
    }))
}
pub async fn cancel_totp_enrollment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<TotpEnrollmentRequest>,
) -> Reply {
    if request.password.is_empty() {
        return Err(invalid("current password is required"));
    }
    security_result(
        db.account_security(
            &claims,
            password_only(request.password),
            SecurityAction::Cancel,
        )
        .await
        .map_err(failure)?,
        "pending authenticator enrollment cancelled",
    )
}
pub async fn confirm_totp_enrollment(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<TotpConfirmRequest>,
) -> Result<Json<RecoveryCodesResponse>, ApiError> {
    if request.password.is_empty() || request.otp.trim().is_empty() {
        return Err(invalid(
            "current password and authenticator code are required",
        ));
    }
    let codes = generate_recovery_codes();
    let outcome = db
        .account_security(
            &claims,
            password_only(request.password),
            SecurityAction::Confirm {
                otp: request.otp,
                digests: digests(&codes)?,
                now: chrono::Utc::now().timestamp(),
            },
        )
        .await
        .map_err(failure)?;
    let _ = security_result(outcome, "two-factor authentication enabled")?;
    Ok(Json(RecoveryCodesResponse {
        response: "two-factor authentication enabled",
        recovery_codes: codes,
        session_invalidated: true,
    }))
}
pub async fn disable_totp(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<SecurityReauthRequest>,
) -> Reply {
    security_result(
        db.account_security(
            &claims,
            Credentials {
                password: request.password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            SecurityAction::Disable,
        )
        .await
        .map_err(failure)?,
        "two-factor authentication disabled",
    )
}
pub async fn regenerate_recovery_codes(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<SecurityReauthRequest>,
) -> Result<Json<RecoveryCodesResponse>, ApiError> {
    let codes = generate_recovery_codes();
    let outcome = db
        .account_security(
            &claims,
            Credentials {
                password: request.password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            SecurityAction::Regenerate {
                digests: digests(&codes)?,
                now: chrono::Utc::now().timestamp(),
            },
        )
        .await
        .map_err(failure)?;
    let _ = security_result(outcome, "recovery codes regenerated")?;
    Ok(Json(RecoveryCodesResponse {
        response: "recovery codes regenerated",
        recovery_codes: codes,
        session_invalidated: true,
    }))
}
fn response(code: StatusCode, message: impl Into<String>) -> ApiError {
    (code, Json(json!({"response":message.into()})))
}
fn invalid(message: impl Into<String>) -> ApiError {
    response(StatusCode::BAD_REQUEST, message)
}
fn failure(error: Error) -> ApiError {
    match error {
        Error::Database(ref code) if code == "23505" => {
            response(StatusCode::CONFLICT, "that email address is already in use")
        }
        Error::Conflict("account authority changed") => {
            response(StatusCode::UNAUTHORIZED, "invalid or expired token")
        }
        _ => response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error"),
    }
}
fn admin(claims: &Claims) -> Result<(), ApiError> {
    if claims.can_manage_accounts() {
        Ok(())
    } else {
        Err(response(StatusCode::FORBIDDEN, "access denied"))
    }
}
fn credentials(status: CredentialStatus) -> Result<(), ApiError> {
    match status {
        CredentialStatus::Valid => Ok(()),
        CredentialStatus::Invalid => Err(response(StatusCode::UNAUTHORIZED, "invalid credentials")),
        CredentialStatus::SecondFactorRequired => {
            Err(invalid("an authenticator or recovery code is required"))
        }
    }
}
async fn encoded(password: String) -> Result<String, ApiError> {
    validate_new_password(&password).map_err(invalid)?;
    credential_worker::run(move || hash_password(&password))
        .await
        .map_err(|_| {
            response(
                StatusCode::INTERNAL_SERVER_ERROR,
                "password worker unavailable",
            )
        })?
        .map_err(|_| response(StatusCode::INTERNAL_SERVER_ERROR, "internal server error"))
}
async fn new(request: CreateUserRequest, role: i64) -> Result<NewAccount, ApiError> {
    if request.email.trim().is_empty()
        || request.name.trim().is_empty()
        || request.password.is_empty()
    {
        return Err(invalid("name, email, and password are required"));
    }
    if !valid_access_level(role) {
        return Err(invalid(
            "invalid access level; allowed values are 0, 1, 2, and 3",
        ));
    }
    Ok(NewAccount {
        email: request.email.trim().into(),
        name: request.name.trim().into(),
        hash: encoded(request.password).await?,
        access_level: role,
    })
}
pub async fn create_super_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Json(request): Json<CreateUserRequest>,
) -> Reply {
    if db
        .insert_account(new(request, 0).await?, None)
        .await
        .map_err(failure)?
        .is_some()
    {
        Ok(response(
            StatusCode::CREATED,
            "administrator created successfully",
        ))
    } else {
        Err(response(
            StatusCode::CONFLICT,
            "MX is already initialized; create additional accounts from the Administrator Accounts panel",
        ))
    }
}
pub async fn create_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<CreateUserRequest>,
) -> Reply {
    admin(&claims)?;
    let role = request.access_level.unwrap_or(ACCESS_EDITOR);
    db.insert_account(new(request, role).await?, Some(&claims))
        .await
        .map_err(failure)?;
    Ok(response(StatusCode::CREATED, "user created"))
}
pub async fn get_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<FilterRequest>,
) -> Reply {
    admin(&claims)?;
    if !matches!(request.filter.as_str(), "uid" | "email" | "all") {
        return Err(invalid("invalid filter. Use 'uid', 'email', or 'all'"));
    }
    let users = db
        .list_accounts(&claims, &request.filter, &request.value)
        .await
        .map_err(failure)?;
    Ok((StatusCode::OK, Json(json!({"users":users}))))
}
pub async fn modify_super_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<ModifySuperUserRequest>,
) -> Reply {
    admin(&claims)?;
    if request.new_password.is_some() {
        return Err(invalid(
            "use the dedicated administrator password-reset workflow",
        ));
    }
    if request.access_level.is_some_and(|r| !valid_access_level(r)) {
        return Err(invalid(
            "invalid access level; allowed values are 0, 1, 2, and 3",
        ));
    }
    if !matches!(request.filter.as_str(), "uid" | "email") {
        return Err(invalid("invalid filter; use 'uid' or 'email'"));
    }
    let target = db
        .account(&request.filter, &request.value)
        .await
        .map_err(failure)?
        .ok_or_else(|| response(StatusCode::NOT_FOUND, "user not found"))?;
    if target.uid == claims.uid
        && request
            .access_level
            .is_some_and(|r| r != claims.access_level)
    {
        return Err(invalid(
            "an administrator cannot change their own access level from the account-management route",
        ));
    }
    let changes = AccountChanges {
        email: request.new_email,
        name: request.new_name,
        hash: None,
        access_level: request.access_level,
    };
    let updated = db
        .admin_change_account(
            &claims,
            &target.uid,
            &request.filter,
            &request.value,
            Some(changes),
        )
        .await
        .map_err(failure)?;
    if !updated {
        return Err(response(StatusCode::NOT_FOUND, "user not found"));
    }
    Ok(response(StatusCode::OK, "user modified successfully"))
}
pub async fn delete_super_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<FilterRequest>,
) -> Reply {
    admin(&claims)?;
    if !matches!(request.filter.as_str(), "uid" | "email") {
        return Err(invalid("invalid filter; use 'uid' or 'email'"));
    }
    let target = db
        .account(&request.filter, &request.value)
        .await
        .map_err(failure)?
        .ok_or_else(|| response(StatusCode::NOT_FOUND, "user not found"))?;
    if target.uid == claims.uid {
        return Err(invalid(
            "use the self-service account delete route to delete your own account",
        ));
    }
    if !db
        .admin_change_account(&claims, &target.uid, &request.filter, &request.value, None)
        .await
        .map_err(failure)?
    {
        return Err(response(StatusCode::NOT_FOUND, "user not found"));
    }
    Ok(response(StatusCode::OK, "user deleted successfully"))
}
pub async fn admin_reset_user_password(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(target): Path<String>,
    Json(request): Json<AdminPasswordResetRequest>,
) -> Reply {
    admin(&claims)?;
    let hash = encoded(request.new_password).await?;
    let (updated, status) = db
        .admin_reset_account(
            &claims,
            &target,
            Credentials {
                password: request.admin_password,
                otp: request.admin_otp,
                recovery_code: request.admin_recovery_code,
            },
            Some(hash),
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    if !updated {
        return Err(response(StatusCode::NOT_FOUND, "user not found"));
    }
    Ok(response(
        StatusCode::OK,
        "password reset; all existing sessions were revoked",
    ))
}
pub async fn admin_reset_user_security(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Path(target): Path<String>,
    Json(request): Json<AdminSecurityResetRequest>,
) -> Reply {
    admin(&claims)?;
    let (updated, status) = db
        .admin_reset_account(
            &claims,
            &target,
            Credentials {
                password: request.admin_password,
                otp: request.admin_otp,
                recovery_code: request.admin_recovery_code,
            },
            None,
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    if !updated {
        return Err(response(StatusCode::NOT_FOUND, "user not found"));
    }
    Ok(response(
        StatusCode::OK,
        "two-factor authentication reset; all existing sessions were revoked",
    ))
}
pub async fn update_profile(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<ProfileUpdateRequest>,
) -> Reply {
    let name = request.name.map(|s| s.trim().to_owned());
    let email = request.email.map(|s| s.trim().to_owned());
    if name.as_deref().is_some_and(str::is_empty) || email.as_deref().is_some_and(str::is_empty) {
        return Err(invalid("name and email cannot be empty"));
    }
    if name.is_none() && email.is_none() {
        return Err(invalid("provide a name or email to update"));
    }
    if request.current_password.is_empty() {
        return Err(invalid("current password is required"));
    }
    let invalidated = email.is_some();
    let status = db
        .self_change_account(
            &claims,
            Credentials {
                password: request.current_password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            None,
            Some(AccountChanges {
                email,
                name,
                hash: None,
                access_level: None,
            }),
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    Ok((
        StatusCode::OK,
        Json(json!({"response":"profile updated","session_invalidated":invalidated})),
    ))
}
pub async fn change_password(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<PasswordChangeRequest>,
) -> Reply {
    if request.current_password == request.new_password {
        return Err(invalid(
            "new password must be different from the current password",
        ));
    }
    let hash = encoded(request.new_password).await?;
    let status = db
        .self_change_account(
            &claims,
            Credentials {
                password: request.current_password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            None,
            Some(AccountChanges {
                email: None,
                name: None,
                hash: Some(hash),
                access_level: None,
            }),
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    Ok((
        StatusCode::OK,
        Json(json!({"response":"password changed","session_invalidated":true})),
    ))
}
pub async fn modify_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<AuthModifyUserRequest>,
) -> Reply {
    let hash = if let Some(password) = request.new_password {
        Some(encoded(password).await?)
    } else {
        None
    };
    // The compatibility field access_level is intentionally ignored, as in MX.
    let status = db
        .self_change_account(
            &claims,
            Credentials {
                password: request.password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            Some(&request.email),
            Some(AccountChanges {
                email: request.new_email,
                name: request.new_name,
                hash,
                access_level: None,
            }),
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    Ok(response(StatusCode::OK, "user updated"))
}
pub async fn delete_user(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
    Json(request): Json<DeleteUserRequest>,
) -> Result<StatusCode, ApiError> {
    let status = db
        .self_change_account(
            &claims,
            Credentials {
                password: request.password,
                otp: request.otp,
                recovery_code: request.recovery_code,
            },
            Some(&request.email),
            None,
        )
        .await
        .map_err(failure)?;
    credentials(status)?;
    Ok(StatusCode::NO_CONTENT)
}
