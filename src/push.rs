//! Web Push notifications about new readings (RFC 8030, encrypted per RFC 8291, signed with
//! VAPID per RFC 8292).
//!
//! A browser that opts in (settings page) subscribes with our public VAPID key and gives us
//! an endpoint URL at its push service (Google, Mozilla, Apple, Microsoft). We POST the
//! encrypted message there; the push service cannot read it. No account at any push service
//! is needed: the VAPID key pair is generated on first start and kept in the database.
//!
//! The message is JSON (see [`Message`]); the service worker (`frontend/public/sw.js`) turns
//! it into German text, in the browser's time zone.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use axum::extract::State;
use axum::http::StatusCode;
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use sqlx::Row;
use web_push_native::WebPushBuilder;
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::p256::PublicKey;

use crate::api::{MEASUREMENT_COLUMNS, MeasurementJson};
use crate::app::AppState;
use crate::auth::CurrentUser;
use crate::db::{Db, format_timestamp};
use crate::error::{ApiError, ApiResult};

/// Push services of the browsers we know. Subscriptions elsewhere are refused, so the server
/// cannot be made to send requests into the LAN.
const PUSH_SERVICES: &[&str] = &[
    "fcm.googleapis.com",        // Chrome, Edge on Android, most Chromium browsers
    "push.services.mozilla.com", // Firefox
    "push.apple.com",            // Safari, and home screen apps on iOS
    "notify.windows.com",        // Edge on Windows
];

/// How long a push service keeps a message for a device that is offline.
const TIME_TO_LIVE: Duration = Duration::from_secs(24 * 60 * 60);

pub type SharedPush = Arc<Push>;

pub struct Push {
    db: Db,
    key: ES256KeyPair,
    /// The public key, base64url, for `pushManager.subscribe`.
    public_key: String,
    /// Where push services can reach the operator: `public_url`.
    contact: String,
    client: reqwest::Client,
}

/// What the service worker gets.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct Message {
    kind: Kind,
    measurement: MeasurementJson,
    /// The weight of the user's reading before this one, for the change.
    previous_weight: Option<f64>,
}

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
enum Kind {
    /// A reading assigned to the recipient.
    Measurement,
    /// A reading on one of the recipient's scales that no profile could be assigned to.
    Unassigned,
}

struct Subscription {
    id: i64,
    endpoint: String,
    p256dh: String,
    auth: String,
}

impl Push {
    /// Loads the VAPID key pair, creating it on first start.
    pub async fn new(db: Db, public_url: &str) -> Result<SharedPush> {
        // reqwest is built without a default TLS provider. ring builds for static musl
        // without extra tools; its lack of post-quantum key exchange (hence the deprecation)
        // does not matter here: the payload is end-to-end encrypted anyway.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();

        let stored: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT private_key FROM PushKey WHERE id = 1")
                .fetch_optional(db.pool())
                .await?;
        let key = match stored {
            Some(bytes) => {
                ES256KeyPair::from_bytes(&bytes).context("invalid VAPID key in PushKey")?
            }
            None => {
                let key = ES256KeyPair::generate();
                sqlx::query("INSERT INTO PushKey (id, private_key) VALUES (1, ?)")
                    .bind(key.to_bytes())
                    .execute(db.pool())
                    .await?;
                tracing::info!("created the VAPID key for push notifications");
                key
            }
        };
        let public_key =
            BASE64_URL_SAFE_NO_PAD.encode(key.public_key().public_key().to_bytes_uncompressed());
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .context("cannot create the HTTP client for push notifications")?;
        Ok(Arc::new(Push {
            db,
            key,
            public_key,
            contact: public_url.trim_end_matches('/').to_owned(),
            client,
        }))
    }

    /// Notifies about a new reading in the background, so the bridge gets its reply at once.
    pub fn spawn_notify(self: &Arc<Self>, measurement_id: i64) {
        let push = Arc::clone(self);
        tokio::spawn(async move {
            if let Err(e) = push.notify(measurement_id).await {
                tracing::warn!(measurement_id, error = ?e, "cannot send push notifications");
            }
        });
    }

    /// Notifies the owner of the reading, or, if it is unassigned, everyone with a profile
    /// on its scale.
    async fn notify(&self, measurement_id: i64) -> Result<()> {
        let Some((message, recipients)) = self.message(measurement_id).await? else {
            return Ok(());
        };
        let subscriptions = self.subscriptions(&recipients).await?;
        let payload = serde_json::to_vec(&message)?;
        for subscription in subscriptions {
            if let Err(e) = self.send(&subscription, &payload).await {
                tracing::warn!(endpoint = subscription.endpoint, error = ?e, "push failed");
            }
        }
        Ok(())
    }

    async fn message(&self, measurement_id: i64) -> Result<Option<(Message, Vec<i64>)>> {
        let row = sqlx::query(sqlx::AssertSqlSafe(format!(
            "SELECT {MEASUREMENT_COLUMNS}, profile_id, scale_id FROM Measurements \
             WHERE id = ? AND deleted_at IS NULL"
        )))
        .bind(measurement_id)
        .fetch_optional(self.db.pool())
        .await?;
        let Some(row) = row else { return Ok(None) };
        let measurement = MeasurementJson::from_row(&row)?;
        let profile_id: Option<i64> = row.try_get("profile_id")?;
        let scale_id: Option<i64> = row.try_get("scale_id")?;

        if let Some(profile_id) = profile_id {
            let previous_weight = sqlx::query_scalar(
                "SELECT weight FROM Measurements WHERE profile_id = ? AND deleted_at IS NULL \
                 AND \"timestamp\" < ? ORDER BY \"timestamp\" DESC LIMIT 1",
            )
            .bind(profile_id)
            .bind(format_timestamp(measurement.timestamp))
            .fetch_optional(self.db.pool())
            .await?;
            let message = Message {
                kind: Kind::Measurement,
                measurement,
                previous_weight,
            };
            return Ok(Some((message, vec![profile_id])));
        }
        let owners: Vec<i64> =
            sqlx::query_scalar("SELECT profile_id FROM ProfileScales WHERE scale_id = ?")
                .bind(scale_id)
                .fetch_all(self.db.pool())
                .await?;
        let message = Message {
            kind: Kind::Unassigned,
            measurement,
            previous_weight: None,
        };
        Ok(Some((message, owners)))
    }

    async fn subscriptions(&self, user_ids: &[i64]) -> Result<Vec<Subscription>> {
        let mut subscriptions = Vec::new();
        for &user_id in user_ids {
            let rows = sqlx::query(
                "SELECT id, endpoint, p256dh, auth FROM PushSubscriptions WHERE user_id = ?",
            )
            .bind(user_id)
            .fetch_all(self.db.pool())
            .await?;
            for row in rows {
                subscriptions.push(Subscription {
                    id: row.try_get("id")?,
                    endpoint: row.try_get("endpoint")?,
                    p256dh: row.try_get("p256dh")?,
                    auth: row.try_get("auth")?,
                });
            }
        }
        Ok(subscriptions)
    }

    /// Sends one message. A subscription the push service no longer knows is deleted.
    async fn send(&self, subscription: &Subscription, payload: &[u8]) -> Result<()> {
        let ua_public =
            PublicKey::from_sec1_bytes(&decode(&subscription.p256dh)?).context("invalid p256dh")?;
        let ua_auth = decode(&subscription.auth)?
            .try_into()
            .map_err(|_| anyhow::anyhow!("auth must be 16 bytes"))?;
        let request = WebPushBuilder::new(subscription.endpoint.parse()?, ua_public, ua_auth)
            .with_valid_duration(TIME_TO_LIVE)
            .with_vapid(&self.key, &self.contact)
            .build(payload)
            .map_err(|e| anyhow::anyhow!("cannot build push request: {e}"))?;
        let response = self
            .client
            .execute(reqwest::Request::try_from(request)?)
            .await?;
        let status = response.status();
        if status.is_success() {
            tracing::info!(subscription = subscription.id, "sent push notification");
            return Ok(());
        }
        if status == StatusCode::NOT_FOUND || status == StatusCode::GONE {
            tracing::info!(
                subscription = subscription.id,
                "push subscription expired, deleting it"
            );
            sqlx::query("DELETE FROM PushSubscriptions WHERE id = ?")
                .bind(subscription.id)
                .execute(self.db.pool())
                .await?;
            return Ok(());
        }
        let body = response.text().await.unwrap_or_default();
        bail!("push service answered {status}: {body}");
    }
}

fn decode(value: &str) -> Result<Vec<u8>> {
    BASE64_URL_SAFE_NO_PAD
        .decode(value.trim_end_matches('='))
        .context("invalid base64url")
}

fn allowed_endpoint(endpoint: &str) -> bool {
    let Ok(url) = reqwest::Url::parse(endpoint) else {
        return false;
    };
    let Some(host) = url.host_str() else {
        return false;
    };
    url.scheme() == "https"
        && PUSH_SERVICES
            .iter()
            .any(|s| host == *s || host.ends_with(&format!(".{s}")))
}

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/push/key", get(public_key))
        .route("/push/subscriptions", post(subscribe).delete(unsubscribe))
        .route("/push/test", post(test))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct KeyJson {
    public_key: String,
}

async fn public_key(State(state): State<AppState>, _user: CurrentUser) -> Json<KeyJson> {
    Json(KeyJson {
        public_key: state.push.public_key.clone(),
    })
}

/// `PushSubscription.toJSON()` from the browser.
#[derive(Deserialize)]
struct SubscriptionJson {
    endpoint: String,
    keys: KeysJson,
}

#[derive(Deserialize)]
struct KeysJson {
    p256dh: String,
    auth: String,
}

/// Registers this device for the logged-in user. Sending it again is fine; a device that
/// was registered for another user (logged out, someone else logged in) changes owner.
async fn subscribe(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(input): Json<SubscriptionJson>,
) -> ApiResult<StatusCode> {
    if !allowed_endpoint(&input.endpoint) {
        return Err(ApiError::BadRequest("unknown push service".into()));
    }
    let valid_key = decode(&input.keys.p256dh)
        .ok()
        .is_some_and(|k| PublicKey::from_sec1_bytes(&k).is_ok());
    let valid_auth = decode(&input.keys.auth).ok().is_some_and(|a| a.len() == 16);
    if !valid_key || !valid_auth {
        return Err(ApiError::BadRequest("invalid subscription keys".into()));
    }
    sqlx::query(
        "INSERT INTO PushSubscriptions (user_id, endpoint, p256dh, auth, created_at) \
         VALUES (?, ?, ?, ?, ?) ON CONFLICT (endpoint) DO UPDATE SET \
         user_id = excluded.user_id, p256dh = excluded.p256dh, auth = excluded.auth",
    )
    .bind(user.user_id)
    .bind(&input.endpoint)
    .bind(&input.keys.p256dh)
    .bind(&input.keys.auth)
    .bind(format_timestamp(Utc::now()))
    .execute(state.db.pool())
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct EndpointJson {
    endpoint: String,
}

async fn unsubscribe(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(input): Json<EndpointJson>,
) -> ApiResult<StatusCode> {
    sqlx::query("DELETE FROM PushSubscriptions WHERE endpoint = ? AND user_id = ?")
        .bind(&input.endpoint)
        .bind(user.user_id)
        .execute(state.db.pool())
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends the user's latest reading to this device, waiting for the push service's answer.
async fn test(
    State(state): State<AppState>,
    user: CurrentUser,
    Json(input): Json<EndpointJson>,
) -> ApiResult<StatusCode> {
    let row = sqlx::query(
        "SELECT id, endpoint, p256dh, auth FROM PushSubscriptions WHERE endpoint = ? AND user_id = ?",
    )
    .bind(&input.endpoint)
    .bind(user.user_id)
    .fetch_optional(state.db.pool())
    .await?
    .ok_or(ApiError::NotFound)?;
    let subscription = Subscription {
        id: row.try_get("id")?,
        endpoint: row.try_get("endpoint")?,
        p256dh: row.try_get("p256dh")?,
        auth: row.try_get("auth")?,
    };
    let latest: Option<i64> = sqlx::query_scalar(
        "SELECT id FROM Measurements WHERE profile_id = ? AND deleted_at IS NULL \
         ORDER BY \"timestamp\" DESC LIMIT 1",
    )
    .bind(user.user_id)
    .fetch_optional(state.db.pool())
    .await?;
    let message = match latest {
        Some(id) => state.push.message(id).await?.map(|(message, _)| message),
        None => None,
    }
    .ok_or_else(|| ApiError::Conflict("there is no reading to send yet".into()))?;
    let payload = serde_json::to_vec(&message).map_err(anyhow::Error::from)?;
    state
        .push
        .send(&subscription, &payload)
        .await
        .map_err(|e| {
            tracing::warn!(error = ?e, "test push failed");
            ApiError::Conflict(format!("the push service refused: {e:#}"))
        })?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn endpoints() {
        assert!(allowed_endpoint("https://fcm.googleapis.com/fcm/send/abc"));
        assert!(allowed_endpoint(
            "https://updates.push.services.mozilla.com/wpush/v2/abc"
        ));
        assert!(allowed_endpoint("https://web.push.apple.com/abc"));
        assert!(allowed_endpoint(
            "https://wns2-db5p.notify.windows.com/w/?token=abc"
        ));
        assert!(!allowed_endpoint("http://fcm.googleapis.com/fcm/send/abc"));
        assert!(!allowed_endpoint("https://evilpush.apple.com.example.org/"));
        assert!(!allowed_endpoint("https://192.168.10.213/"));
        assert!(!allowed_endpoint("https://notpush.apple.com/"));
    }
}
