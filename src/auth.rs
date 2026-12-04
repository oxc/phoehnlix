//! Login with passkeys, and the sessions that follow it.
//!
//! There is no sign-up: a user gets an invite link from `phoehnlix invite`, registers a
//! passkey with it, and is logged in. Logged-in users can add more passkeys (e.g. for a
//! second device). Login is usernameless: the browser offers the passkeys it has for this
//! site, and the passkey's user handle tells us who it is.
//!
//! Sessions are random tokens in an HttpOnly cookie. Only their SHA-256 is stored.

use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use axum::extract::{FromRequestParts, Path, State};
use axum::http::request::Parts;
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use chrono::{TimeDelta, Utc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use sqlx::{Row, SqlitePool};
use webauthn_rs::prelude::{
    CreationChallengeResponse, DiscoverableAuthentication, DiscoverableKey, Passkey,
    PasskeyRegistration, PublicKeyCredential, RegisterPublicKeyCredential,
    RequestChallengeResponse, Url, Uuid, Webauthn, WebauthnBuilder,
};
use webauthn_rs_proto::ResidentKeyRequirement;

use crate::app::AppState;
use crate::db::format_timestamp;
use crate::error::{ApiError, ApiResult};

pub const SESSION_COOKIE: &str = "phoehnlix_session";
/// Sessions are extended on every page load (`GET /api/auth/session`), so this is how long
/// someone can stay away before having to log in again.
const SESSION_LIFETIME_DAYS: i64 = 180;
const INVITE_LIFETIME_DAYS: i64 = 7;
/// How long a started registration or login may take to finish.
const CEREMONY_TIMEOUT: Duration = Duration::from_secs(5 * 60);

pub struct Auth {
    webauthn: Webauthn,
    /// `public_url` as a browser sends it in the `Origin` header.
    origin: String,
    secure_cookies: bool,
    registrations: Pending<Registration>,
    logins: Pending<DiscoverableAuthentication>,
}

struct Registration {
    state: PasskeyRegistration,
    user_id: i64,
    /// Consumed when the registration finishes.
    invite_hash: Option<Vec<u8>>,
}

impl Auth {
    /// `public_url` is where users open the app; passkeys are bound to its host name.
    pub fn new(public_url: &Url) -> Result<Self> {
        let rp_id = public_url.host_str().context("public_url has no host")?;
        let webauthn = WebauthnBuilder::new(rp_id, public_url)
            .context("invalid public_url for passkeys")?
            .rp_name("Phoehnlix")
            .build()
            .context("invalid passkey configuration")?;
        Ok(Auth {
            webauthn,
            origin: public_url.origin().ascii_serialization(),
            secure_cookies: public_url.scheme() == "https",
            registrations: Pending::default(),
            logins: Pending::default(),
        })
    }

    /// Whether a request with this `Origin` header may change anything. `SameSite=Lax`
    /// cookies are still sent from other subdomains of the same site, e.g. another service
    /// on the same domain, so state-changing requests from other origins are refused.
    /// Requests without `Origin` (not from a browser) cannot carry a browser's cookie.
    pub fn allows_origin(&self, origin: Option<&str>) -> bool {
        origin.is_none_or(|origin| origin == self.origin)
    }

    fn session_cookie(&self, token: String) -> Cookie<'static> {
        Cookie::build((SESSION_COOKIE, token))
            .path("/")
            .http_only(true)
            .secure(self.secure_cookies)
            .same_site(SameSite::Lax)
            .max_age(cookie::time::Duration::days(SESSION_LIFETIME_DAYS))
            .build()
    }
}

/// Started ceremonies, by random id, until finished or timed out. Kept in memory: a restart
/// only means starting the login again.
struct Pending<T>(Mutex<HashMap<String, (Instant, T)>>);

impl<T> Default for Pending<T> {
    fn default() -> Self {
        Pending(Mutex::new(HashMap::new()))
    }
}

impl<T> Pending<T> {
    fn insert(&self, value: T) -> String {
        let id = random_token();
        let mut map = self.0.lock().expect("not poisoned");
        map.retain(|_, (started, _)| started.elapsed() < CEREMONY_TIMEOUT);
        map.insert(id.clone(), (Instant::now(), value));
        id
    }

    fn take(&self, id: &str) -> Option<T> {
        let mut map = self.0.lock().expect("not poisoned");
        let (started, value) = map.remove(id)?;
        (started.elapsed() < CEREMONY_TIMEOUT).then_some(value)
    }
}

/// 256 random bits, base64url encoded.
pub fn random_token() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("system random number generator");
    BASE64_URL_SAFE_NO_PAD.encode(bytes)
}

pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// The logged-in user. Rejects the request with 401 without a valid session.
pub struct CurrentUser {
    pub user_id: i64,
}

impl FromRequestParts<AppState> for CurrentUser {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar.get(SESSION_COOKIE).ok_or(ApiError::Unauthorized)?;
        let user_id: Option<i64> = sqlx::query_scalar(
            "SELECT user_id FROM Sessions WHERE token_hash = ? AND expires_at > ?",
        )
        .bind(hash_token(token.value()))
        .bind(format_timestamp(Utc::now()))
        .fetch_optional(state.db.pool())
        .await?;
        user_id
            .map(|user_id| CurrentUser { user_id })
            .ok_or(ApiError::Unauthorized)
    }
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/auth/session", get(session))
        .route("/auth/logout", post(logout))
        .route("/auth/login/start", post(login_start))
        .route("/auth/login/finish", post(login_finish))
        .route("/auth/register/start", post(register_start))
        .route("/auth/register/finish", post(register_finish))
        .route("/auth/passkeys", get(list_passkeys))
        .route("/auth/passkeys/{id}", delete(delete_passkey))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SessionInfo {
    pub user_id: i64,
}

/// Who is logged in. Also extends the session, so regular use keeps you logged in.
async fn session(
    State(state): State<AppState>,
    user: CurrentUser,
    jar: CookieJar,
) -> ApiResult<(CookieJar, Json<SessionInfo>)> {
    let token = jar
        .get(SESSION_COOKIE)
        .expect("checked by CurrentUser")
        .value()
        .to_owned();
    sqlx::query("UPDATE Sessions SET expires_at = ? WHERE token_hash = ?")
        .bind(format_timestamp(
            Utc::now() + TimeDelta::days(SESSION_LIFETIME_DAYS),
        ))
        .bind(hash_token(&token))
        .execute(state.db.pool())
        .await?;
    let jar = jar.add(state.auth.session_cookie(token));
    Ok((
        jar,
        Json(SessionInfo {
            user_id: user.user_id,
        }),
    ))
}

async fn logout(State(state): State<AppState>, jar: CookieJar) -> ApiResult<CookieJar> {
    if let Some(token) = jar.get(SESSION_COOKIE) {
        sqlx::query("DELETE FROM Sessions WHERE token_hash = ?")
            .bind(hash_token(token.value()))
            .execute(state.db.pool())
            .await?;
    }
    Ok(jar.remove(Cookie::build(SESSION_COOKIE).path("/")))
}

async fn create_session(state: &AppState, jar: CookieJar, user_id: i64) -> ApiResult<CookieJar> {
    let token = random_token();
    let now = Utc::now();
    sqlx::query(
        "INSERT INTO Sessions (token_hash, user_id, created_at, expires_at) VALUES (?, ?, ?, ?)",
    )
    .bind(hash_token(&token))
    .bind(user_id)
    .bind(format_timestamp(now))
    .bind(format_timestamp(
        now + TimeDelta::days(SESSION_LIFETIME_DAYS),
    ))
    .execute(state.db.pool())
    .await?;
    Ok(jar.add(state.auth.session_cookie(token)))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct CeremonyStart<T> {
    ceremony_id: String,
    /// Pass `options.publicKey` to `navigator.credentials.create()` / `.get()`.
    options: T,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CeremonyFinish<T> {
    ceremony_id: String,
    credential: T,
}

async fn login_start(
    State(state): State<AppState>,
) -> ApiResult<Json<CeremonyStart<RequestChallengeResponse>>> {
    let (options, login) = state
        .auth
        .webauthn
        .start_discoverable_authentication()
        .context("cannot start login")?;
    let ceremony_id = state.auth.logins.insert(login);
    Ok(Json(CeremonyStart {
        ceremony_id,
        options,
    }))
}

async fn login_finish(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(finish): Json<CeremonyFinish<PublicKeyCredential>>,
) -> ApiResult<(CookieJar, Json<SessionInfo>)> {
    let login = state
        .auth
        .logins
        .take(&finish.ceremony_id)
        .ok_or_else(|| ApiError::BadRequest("login expired, please try again".into()))?;
    let failed = || ApiError::BadRequest("unknown passkey".into());

    let webauthn = &state.auth.webauthn;
    let (handle, credential_id) = webauthn
        .identify_discoverable_authentication(&finish.credential)
        .map_err(|e| {
            tracing::warn!(error = ?e, "cannot identify passkey");
            failed()
        })?;
    let row = sqlx::query(
        "SELECT p.id, p.user_id, p.passkey, w.handle FROM Passkeys p \
         JOIN WebauthnUsers w ON w.user_id = p.user_id WHERE p.credential_id = ?",
    )
    .bind(credential_id)
    .fetch_optional(state.db.pool())
    .await?
    .ok_or_else(failed)?;
    let stored_handle: Vec<u8> = row.try_get("handle")?;
    if stored_handle != handle.as_bytes() {
        tracing::warn!("passkey user handle does not match its user");
        return Err(failed());
    }
    let passkey_id: i64 = row.try_get("id")?;
    let user_id: i64 = row.try_get("user_id")?;
    let mut passkey: Passkey =
        serde_json::from_str(row.try_get("passkey")?).context("stored passkey is invalid")?;

    // The `_v2` variant needs the `danger-credential-internals` feature for `Credential`.
    #[allow(deprecated)]
    let result = webauthn
        .finish_discoverable_authentication(
            &finish.credential,
            login,
            &[DiscoverableKey::from(&passkey)],
        )
        .map_err(|e| {
            tracing::warn!(error = ?e, user_id, "passkey login failed");
            ApiError::BadRequest("passkey login failed".into())
        })?;
    if passkey.update_credential(&result) == Some(true) {
        sqlx::query("UPDATE Passkeys SET passkey = ? WHERE id = ?")
            .bind(serde_json::to_string(&passkey).context("cannot serialise passkey")?)
            .bind(passkey_id)
            .execute(state.db.pool())
            .await?;
    }
    sqlx::query("UPDATE Passkeys SET last_used_at = ? WHERE id = ?")
        .bind(format_timestamp(Utc::now()))
        .bind(passkey_id)
        .execute(state.db.pool())
        .await?;

    tracing::info!(user_id, "logged in");
    let jar = create_session(&state, jar, user_id).await?;
    Ok((jar, Json(SessionInfo { user_id })))
}

#[derive(Deserialize)]
struct RegisterStart {
    /// The token from an invite link. Without it, the passkey is added to the logged-in user.
    invite: Option<String>,
}

async fn register_start(
    State(state): State<AppState>,
    user: Result<CurrentUser, ApiError>,
    Json(start): Json<RegisterStart>,
) -> ApiResult<Json<CeremonyStart<CreationChallengeResponse>>> {
    let pool = state.db.pool();
    let (user_id, invite_hash) = match (start.invite, user) {
        (Some(invite), _) => {
            let hash = hash_token(&invite);
            let user_id: Option<i64> = sqlx::query_scalar(
                "SELECT user_id FROM Invites WHERE token_hash = ? AND expires_at > ?",
            )
            .bind(&hash)
            .bind(format_timestamp(Utc::now()))
            .fetch_optional(pool)
            .await?;
            let user_id = user_id.ok_or_else(|| {
                ApiError::BadRequest("this invite link is invalid or has expired".into())
            })?;
            (user_id, Some(hash))
        }
        (None, Ok(user)) => (user.user_id, None),
        (None, Err(e)) => return Err(e),
    };

    let handle = user_handle(pool, user_id).await?;
    let existing = user_passkeys(pool, user_id).await?;
    let name = state
        .db
        .load_profile(user_id)
        .await?
        .map(|p| p.name)
        .unwrap_or_else(|| format!("user {user_id}"));
    let (mut options, registration) = state
        .auth
        .webauthn
        .start_passkey_registration(
            handle,
            &name,
            &name,
            Some(existing.iter().map(|p| p.cred_id().clone()).collect()),
        )
        .context("cannot start passkey registration")?;
    // Login is usernameless, so it only finds discoverable credentials. webauthn-rs asks for
    // "discouraged": phones and password managers create discoverable passkeys anyway, but
    // security keys do not, and their passkey could never be used to log in.
    if let Some(selection) = options.public_key.authenticator_selection.as_mut() {
        selection.resident_key = Some(ResidentKeyRequirement::Required);
        selection.require_resident_key = true;
    }
    let ceremony_id = state.auth.registrations.insert(Registration {
        state: registration,
        user_id,
        invite_hash,
    });
    Ok(Json(CeremonyStart {
        ceremony_id,
        options,
    }))
}

#[derive(Deserialize)]
struct RegisterFinish {
    #[serde(flatten)]
    finish: CeremonyFinish<RegisterPublicKeyCredential>,
    /// Shown in the list of passkeys, e.g. "iPhone".
    name: String,
}

async fn register_finish(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(RegisterFinish { finish, name }): Json<RegisterFinish>,
) -> ApiResult<(CookieJar, Json<SessionInfo>)> {
    let registration = state
        .auth
        .registrations
        .take(&finish.ceremony_id)
        .ok_or_else(|| ApiError::BadRequest("registration expired, please try again".into()))?;
    let passkey = state
        .auth
        .webauthn
        .finish_passkey_registration(&finish.credential, &registration.state)
        .map_err(|e| {
            tracing::warn!(error = ?e, "passkey registration failed");
            ApiError::BadRequest("passkey registration failed".into())
        })?;

    let user_id = registration.user_id;
    let mut tx = state.db.pool().begin().await?;
    if let Some(hash) = &registration.invite_hash {
        let used = sqlx::query("DELETE FROM Invites WHERE token_hash = ?")
            .bind(hash)
            .execute(&mut *tx)
            .await?;
        if used.rows_affected() == 0 {
            return Err(ApiError::BadRequest(
                "this invite link was already used".into(),
            ));
        }
    }
    let name = match name.trim() {
        "" => "Passkey",
        name => name,
    };
    let credential_id: &[u8] = passkey.cred_id().as_ref();
    let inserted = sqlx::query(
        "INSERT INTO Passkeys (user_id, credential_id, passkey, name, created_at) \
         VALUES (?, ?, ?, ?, ?)",
    )
    .bind(user_id)
    .bind(credential_id)
    .bind(serde_json::to_string(&passkey).context("cannot serialise passkey")?)
    .bind(name)
    .bind(format_timestamp(Utc::now()))
    .execute(&mut *tx)
    .await;
    match inserted {
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(ApiError::Conflict(
                "this passkey is already registered".into(),
            ));
        }
        Err(e) => return Err(e.into()),
    }
    tx.commit().await?;

    tracing::info!(user_id, name, "registered passkey");
    let jar = create_session(&state, jar, user_id).await?;
    Ok((jar, Json(SessionInfo { user_id })))
}

/// The user's WebAuthn user handle, created on first use.
async fn user_handle(pool: &SqlitePool, user_id: i64) -> Result<Uuid> {
    let existing: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT handle FROM WebauthnUsers WHERE user_id = ?")
            .bind(user_id)
            .fetch_optional(pool)
            .await?;
    if let Some(handle) = existing {
        return Uuid::from_slice(&handle).context("invalid stored user handle");
    }
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("system random number generator");
    let handle = Uuid::from_bytes(bytes);
    sqlx::query("INSERT INTO WebauthnUsers (user_id, handle) VALUES (?, ?)")
        .bind(user_id)
        .bind(handle.as_bytes().as_slice())
        .execute(pool)
        .await?;
    Ok(handle)
}

async fn user_passkeys(pool: &SqlitePool, user_id: i64) -> Result<Vec<Passkey>> {
    let stored: Vec<String> = sqlx::query_scalar("SELECT passkey FROM Passkeys WHERE user_id = ?")
        .bind(user_id)
        .fetch_all(pool)
        .await?;
    stored
        .iter()
        .map(|json| serde_json::from_str(json).context("stored passkey is invalid"))
        .collect()
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct PasskeyInfo {
    id: i64,
    name: String,
    created_at: String,
    last_used_at: Option<String>,
}

async fn list_passkeys(
    State(state): State<AppState>,
    user: CurrentUser,
) -> ApiResult<Json<Vec<PasskeyInfo>>> {
    let rows = sqlx::query(
        "SELECT id, name, created_at, last_used_at FROM Passkeys WHERE user_id = ? ORDER BY id",
    )
    .bind(user.user_id)
    .fetch_all(state.db.pool())
    .await?;
    let to_rfc3339 = |s: String| -> Result<String> {
        Ok(crate::db::parse_timestamp(&s)?.to_rfc3339_opts(chrono::SecondsFormat::Secs, true))
    };
    let passkeys = rows
        .into_iter()
        .map(|row| -> Result<PasskeyInfo> {
            Ok(PasskeyInfo {
                id: row.try_get("id")?,
                name: row.try_get("name")?,
                created_at: to_rfc3339(row.try_get("created_at")?)?,
                last_used_at: row
                    .try_get::<Option<String>, _>("last_used_at")?
                    .map(to_rfc3339)
                    .transpose()?,
            })
        })
        .collect::<Result<_>>()?;
    Ok(Json(passkeys))
}

/// Refuses to delete the last passkey, which would lock the user out.
async fn delete_passkey(
    State(state): State<AppState>,
    user: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<()> {
    let mut tx = state.db.pool().begin().await?;
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM Passkeys WHERE user_id = ?")
        .bind(user.user_id)
        .fetch_one(&mut *tx)
        .await?;
    let deleted = sqlx::query("DELETE FROM Passkeys WHERE id = ? AND user_id = ?")
        .bind(id)
        .bind(user.user_id)
        .execute(&mut *tx)
        .await?;
    if deleted.rows_affected() == 0 {
        return Err(ApiError::NotFound);
    }
    if count <= 1 {
        return Err(ApiError::Conflict(
            "you cannot delete your only passkey".into(),
        ));
    }
    tx.commit().await?;
    Ok(())
}

/// Creates an invite for `user_id` and returns its token. Used by `phoehnlix invite`.
pub async fn create_invite(pool: &SqlitePool, user_id: i64) -> Result<String> {
    let token = random_token();
    sqlx::query("INSERT INTO Invites (token_hash, user_id, expires_at) VALUES (?, ?, ?)")
        .bind(hash_token(&token))
        .bind(user_id)
        .bind(format_timestamp(
            Utc::now() + TimeDelta::days(INVITE_LIFETIME_DAYS),
        ))
        .execute(pool)
        .await?;
    Ok(token)
}

/// Shared by the app; cheap to clone.
pub type SharedAuth = Arc<Auth>;
