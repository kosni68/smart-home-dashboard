use std::sync::LazyLock;

use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    auth::{
        self, Admin, AuthUser, Authenticated, ClientIp, MaybeUser, NewUser, UpdateUser, UserRow, Viewer, clear_cookie,
        cookie_secure, create_session, hash_password, session_cookie, validate_password, verify_password,
    },
    error::{ApiJson, ApiPath, AppError, AppResult},
    events::Category,
    state::AppState,
};

/// Hachage factice : la vérification prend le même temps que l'utilisateur
/// existe ou non (pas d'énumération des comptes par mesure de durée).
static DUMMY_HASH: LazyLock<String> =
    LazyLock::new(|| hash_password("mot-de-passe-factice-pour-le-timing").unwrap_or_default());

#[derive(Debug, Deserialize)]
pub struct LoginBody {
    pub username: String,
    pub password: String,
}

#[derive(Debug, Serialize)]
pub struct MeResponse {
    pub user: Option<AuthUser>,
    pub anonymous_read: bool,
    pub setup_required: bool,
    pub version: &'static str,
}

pub async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    ApiJson(body): ApiJson<LoginBody>,
) -> AppResult<Response> {
    let username = body.username.trim().to_string();
    if username.is_empty() || username.len() > 64 || body.password.len() > 256 {
        return Err(AppError::InvalidCredentials);
    }
    let key = format!("{ip}|{}", username.to_lowercase());
    if let Err(wait) = state.login_limiter.check(&key) {
        return Err(AppError::TooManyRequests(format!(
            "trop de tentatives de connexion, réessayez dans {} minute(s)",
            wait.as_secs() / 60 + 1
        )));
    }
    let row: Option<(Uuid, String, String, bool)> =
        sqlx::query_as("SELECT id, password_hash, role, enabled FROM users WHERE username = $1")
            .bind(&username)
            .fetch_optional(&state.db)
            .await?;
    let user = match &row {
        Some((id, hash, role, enabled)) if verify_password(&body.password, hash) && *enabled => Some(AuthUser {
            id: *id,
            username: username.clone(),
            role: auth::Role::parse(role).unwrap_or(auth::Role::Viewer),
            session_id: None,
        }),
        Some(_) => None,
        None => {
            let _ = verify_password(&body.password, &DUMMY_HASH);
            None
        }
    };
    let Some(user) = user else {
        state.login_limiter.record_failure(&key);
        let shown: String = username.chars().take(32).collect();
        state.events.warn(
            Category::Security,
            "auth",
            format!("Échec de connexion pour « {shown} » depuis {ip}"),
        );
        return Err(AppError::InvalidCredentials);
    };
    state.login_limiter.reset(&key);
    let user_agent = headers.get(header::USER_AGENT).and_then(|v| v.to_str().ok());
    let (token, _) = create_session(&state.db, user.id, state.config.session_ttl, user_agent, Some(&ip)).await?;
    state.events.info(
        Category::Security,
        "auth",
        format!("Connexion de « {} » depuis {ip}", user.username),
    );
    let cookie = session_cookie(&token, state.config.session_ttl, cookie_secure(&headers, &state.config));
    let body = MeResponse {
        user: Some(user),
        anonymous_read: state.settings.get().security.anonymous_read,
        setup_required: false,
        version: crate::VERSION,
    };
    Ok(([(header::SET_COOKIE, cookie)], Json(body)).into_response())
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Authenticated(user): Authenticated,
) -> AppResult<Response> {
    if let Some(session_id) = user.session_id {
        auth::revoke_session(&state.db, session_id).await?;
    }
    Ok((
        [(header::SET_COOKIE, clear_cookie(cookie_secure(&headers, &state.config)))],
        StatusCode::NO_CONTENT,
    )
        .into_response())
}

pub async fn me(State(state): State<AppState>, MaybeUser(user): MaybeUser) -> AppResult<Json<MeResponse>> {
    let users: i64 = sqlx::query_scalar("SELECT count(*) FROM users")
        .fetch_one(&state.db)
        .await?;
    Ok(Json(MeResponse {
        user,
        anonymous_read: state.settings.get().security.anonymous_read,
        setup_required: users == 0,
        version: crate::VERSION,
    }))
}

/// Vérification de session pour le reverse proxy (accès aux flux vidéo).
pub async fn media_check(Viewer(_): Viewer) -> StatusCode {
    StatusCode::NO_CONTENT
}

#[derive(Debug, Deserialize)]
pub struct PasswordChange {
    pub current_password: String,
    pub new_password: String,
}

pub async fn change_password(
    State(state): State<AppState>,
    Authenticated(user): Authenticated,
    ApiJson(body): ApiJson<PasswordChange>,
) -> AppResult<StatusCode> {
    let hash: String = sqlx::query_scalar("SELECT password_hash FROM users WHERE id = $1")
        .bind(user.id)
        .fetch_one(&state.db)
        .await?;
    if !verify_password(&body.current_password, &hash) {
        return Err(AppError::field("current_password", "mot de passe actuel incorrect"));
    }
    validate_password(&body.new_password).map_err(|e| AppError::field("new_password", e))?;
    let new_hash = hash_password(&body.new_password)?;
    sqlx::query("UPDATE users SET password_hash = $2, updated_at = now() WHERE id = $1")
        .bind(user.id)
        .bind(new_hash)
        .execute(&state.db)
        .await?;
    auth::revoke_user_sessions(&state.db, user.id, user.session_id).await?;
    state.events.info(
        Category::Security,
        "auth",
        format!(
            "Mot de passe modifié pour « {} » (autres sessions révoquées)",
            user.username
        ),
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn list_users(State(state): State<AppState>, Admin(_): Admin) -> AppResult<Json<Vec<UserRow>>> {
    Ok(Json(auth::list_users(&state.db).await?))
}

pub async fn create_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    ApiJson(body): ApiJson<NewUser>,
) -> AppResult<(StatusCode, Json<UserRow>)> {
    let row = auth::create_user(&state.db, body).await?;
    state.events.info(
        Category::Security,
        "auth",
        format!("Compte « {} » ({}) créé par {}", row.username, row.role, admin.username),
    );
    Ok((StatusCode::CREATED, Json(row)))
}

pub async fn update_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    ApiPath(id): ApiPath<Uuid>,
    ApiJson(body): ApiJson<UpdateUser>,
) -> AppResult<Json<UserRow>> {
    let row = auth::update_user(&state.db, id, body).await?;
    state.events.info(
        Category::Security,
        "auth",
        format!("Compte « {} » modifié par {}", row.username, admin.username),
    );
    Ok(Json(row))
}

pub async fn delete_user(
    State(state): State<AppState>,
    Admin(admin): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<StatusCode> {
    auth::delete_user(&state.db, id, &admin).await?;
    state.events.info(
        Category::Security,
        "auth",
        format!("Compte supprimé par {}", admin.username),
    );
    Ok(StatusCode::NO_CONTENT)
}

pub async fn revoke_sessions(
    State(state): State<AppState>,
    Admin(admin): Admin,
    ApiPath(id): ApiPath<Uuid>,
) -> AppResult<Json<serde_json::Value>> {
    let except = (id == admin.id).then_some(admin.session_id).flatten();
    let revoked = auth::revoke_user_sessions(&state.db, id, except).await?;
    Ok(Json(serde_json::json!({ "revoked": revoked })))
}
