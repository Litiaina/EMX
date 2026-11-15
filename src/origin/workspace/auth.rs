use super::WorkspaceDatabase;
use crate::{
    middleware::auth::{
        AuthBody, AuthError, AuthenticateRequest, BootstrapStatus, Claims, RefreshTokenRequest,
        SessionBody, issue_auth_body, refresh_claims,
    },
    origin::{postgres::Database, postgres::accounts::Credentials},
    util::authentication::CredentialStatus,
};
use axum::{
    Json,
    extract::{FromRequestParts, Request},
    middleware::Next,
    response::Response,
};

pub async fn auth(request: Request, next: Next) -> Result<Response, AuthError> {
    let (mut parts, body) = request.into_parts();
    let claims = Claims::from_request_parts(&mut parts, &()).await?;
    let db = parts
        .extensions
        .get::<Database>()
        .ok_or(AuthError::InternalError)?;
    let account = db
        .account("uid", &claims.uid)
        .await
        .map_err(|_| AuthError::InternalError)?
        .ok_or(AuthError::InvalidToken)?;
    if !account.matches_claims(&claims) {
        return Err(AuthError::InvalidToken);
    }
    Ok(next.run(Request::from_parts(parts, body)).await)
}
pub async fn bootstrap_status(
    WorkspaceDatabase(db): WorkspaceDatabase,
) -> Result<Json<BootstrapStatus>, AuthError> {
    Ok(Json(BootstrapStatus {
        setup_required: db
            .account_count()
            .await
            .map_err(|_| AuthError::InternalError)?
            == 0,
    }))
}
pub async fn authorize(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Json(payload): Json<AuthenticateRequest>,
) -> Result<Json<AuthBody>, AuthError> {
    if payload.email.trim().is_empty() || payload.password.is_empty() {
        return Err(AuthError::MissingCredentials);
    }
    if payload.password.len() > crate::util::password::MAX_PASSWORD_LENGTH {
        return Err(AuthError::WrongCredentials);
    }
    let (account, status) = db
        .authenticate_account(
            payload.email.trim(),
            Credentials {
                password: payload.password,
                otp: payload.otp,
                recovery_code: payload.recovery_code,
            },
        )
        .await
        .map_err(|_| AuthError::InternalError)?;
    match status {
        CredentialStatus::Valid => {
            let account = account.ok_or(AuthError::WrongCredentials)?;
            issue_auth_body(
                account.uid,
                account.email,
                account.access_level,
                account.auth_version,
            )
        }
        CredentialStatus::Invalid => Err(AuthError::WrongCredentials),
        CredentialStatus::SecondFactorRequired => Err(AuthError::SecondFactorRequired),
    }
}
pub async fn refresh_access_token(
    WorkspaceDatabase(db): WorkspaceDatabase,
    Json(payload): Json<RefreshTokenRequest>,
) -> Result<Json<AuthBody>, AuthError> {
    if payload.refresh_token.is_empty() {
        return Err(AuthError::MissingCredentials);
    }
    let claims = refresh_claims(&payload.refresh_token)?;
    let account = db
        .account("uid", &claims.uid)
        .await
        .map_err(|_| AuthError::InternalError)?
        .ok_or(AuthError::InvalidToken)?;
    // Role/email changes increment auth_version; no stale refresh can restore it.
    if account.auth_version != claims.auth_version {
        return Err(AuthError::InvalidToken);
    }
    issue_auth_body(
        account.uid,
        account.email,
        account.access_level,
        account.auth_version,
    )
}
pub async fn session_info(
    WorkspaceDatabase(db): WorkspaceDatabase,
    claims: Claims,
) -> Result<Json<SessionBody>, AuthError> {
    db.account_session(&claims)
        .await
        .map_err(|_| AuthError::InternalError)?
        .map(Json)
        .ok_or(AuthError::InvalidToken)
}
