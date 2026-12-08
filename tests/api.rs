//! The JSON API against a fresh database. Sessions are created directly in the database;
//! the passkey ceremonies themselves need a browser and are only tested up to their start.

use std::sync::Arc;

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use chrono::FixedOffset;
use http_body_util::BodyExt;
use phoehnlix::app::AppState;
use phoehnlix::auth::{Auth, create_invite, hash_token};
use phoehnlix::db::Db;
use serde_json::{Value, json};
use tower::ServiceExt;
use webauthn_rs::prelude::Url;

struct TestApp {
    router: Router,
    db: Db,
    _dir: tempfile::TempDir,
}

async fn app() -> TestApp {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("test.sqlite").display());
    let db = Db::connect(&url, FixedOffset::east_opt(0).unwrap())
        .await
        .unwrap();
    let auth = Auth::new(&Url::parse("https://phoehnlix.example.org").unwrap()).unwrap();
    let push = phoehnlix::push::Push::new(db.clone(), "https://phoehnlix.example.org")
        .await
        .unwrap();
    let router = phoehnlix::app::router(AppState {
        db: db.clone(),
        auth: Arc::new(auth),
        push,
    });
    TestApp {
        router,
        db,
        _dir: dir,
    }
}

impl TestApp {
    /// Creates a user with a session, returns (user id, cookie header value).
    async fn login(&self) -> (i64, String) {
        let user_id: i64 = sqlx::query_scalar("INSERT INTO Users DEFAULT VALUES RETURNING id")
            .fetch_one(self.db.pool())
            .await
            .unwrap();
        let token = format!("token-{user_id}");
        sqlx::query(
            "INSERT INTO Sessions (token_hash, user_id, created_at, expires_at) \
             VALUES (?, ?, '2026-01-01 00:00:00.000', '9999-01-01 00:00:00.000')",
        )
        .bind(hash_token(&token))
        .bind(user_id)
        .execute(self.db.pool())
        .await
        .unwrap();
        (user_id, format!("phoehnlix_session={token}"))
    }

    async fn call(
        &self,
        method: &str,
        uri: &str,
        cookie: Option<&str>,
        body: Option<Value>,
    ) -> (StatusCode, Option<String>, Value) {
        let mut request = Request::builder().method(method).uri(uri);
        if let Some(cookie) = cookie {
            request = request.header(header::COOKIE, cookie);
        }
        let request = match body {
            Some(body) => request
                .header(header::CONTENT_TYPE, "application/json")
                .body(Body::from(body.to_string())),
            None => request.body(Body::empty()),
        }
        .unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let set_cookie = response
            .headers()
            .get(header::SET_COOKIE)
            .map(|v| v.to_str().unwrap().to_owned());
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        let json = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes).unwrap()
        };
        (status, set_cookie, json)
    }

    async fn sql(&self, sql: &'static str) {
        sqlx::raw_sql(sql).execute(self.db.pool()).await.unwrap();
    }
}

fn profile() -> Value {
    json!({
        "name": "Corinna",
        "sex": "female",
        "birthday": "1985-06-17",
        "height": 168,
        "activityLevel": "normal",
        "targetWeight": 60.0
    })
}

#[tokio::test]
async fn requires_session() {
    let app = app().await;
    let (status, _, body) = app.call("GET", "/api/profile", None, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(body, json!({ "error": "not logged in" }));
    let bogus = Some("phoehnlix_session=nonsense");
    let (status, _, _) = app.call("GET", "/api/measurements", bogus, None).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn expired_session_is_rejected() {
    let app = app().await;
    let (_, cookie) = app.login().await;
    app.sql("UPDATE Sessions SET expires_at = '2020-01-01 00:00:00.000'")
        .await;
    let (status, _, _) = app
        .call("GET", "/api/auth/session", Some(&cookie), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn session_is_extended_and_logout_ends_it() {
    let app = app().await;
    let (user_id, cookie) = app.login().await;
    let (status, set_cookie, body) = app
        .call("GET", "/api/auth/session", Some(&cookie), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body, json!({ "userId": user_id }));
    let set_cookie = set_cookie.expect("session cookie renewed");
    for attribute in ["HttpOnly", "Secure", "SameSite=Lax", "Path=/", "Max-Age="] {
        assert!(
            set_cookie.contains(attribute),
            "{set_cookie} lacks {attribute}"
        );
    }

    let (status, _, _) = app
        .call("POST", "/api/auth/logout", Some(&cookie), None)
        .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = app
        .call("GET", "/api/auth/session", Some(&cookie), None)
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn profile_roundtrip_and_validation() {
    let app = app().await;
    let (_, cookie) = app.login().await;
    let cookie = Some(cookie.as_str());

    let (status, _, _) = app.call("GET", "/api/profile", cookie, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "no profile yet");

    let mut invalid = profile();
    invalid["height"] = json!(20);
    let (status, _, body) = app.call("PUT", "/api/profile", cookie, Some(invalid)).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{body}");

    let (status, _, body) = app
        .call("PUT", "/api/profile", cookie, Some(profile()))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body, profile());
    let (_, _, body) = app.call("GET", "/api/profile", cookie, None).await;
    assert_eq!(body, profile());
}

#[tokio::test]
async fn measurements_and_manual_assignment() {
    let app = app().await;
    let (user_id, cookie) = app.login().await;
    let (_, other_cookie) = app.login().await;
    let cookie = Some(cookie.as_str());
    app.call("PUT", "/api/profile", cookie, Some(profile()))
        .await;
    assert_eq!(user_id, 1);
    app.sql(
        "INSERT INTO Scales (id, serial) VALUES (1, X'e4e4090ad6cb59020200e32f');
         INSERT INTO ProfileScales (profile_id, scale_id) VALUES (1, 1);
         INSERT INTO Measurements (id, scale_id, \"timestamp\", weight, profile_id)
           VALUES (1, 1, '2022-09-20 07:00:00', 65.0, 1),
                  (2, 1, '2022-09-21 07:00:00.000', 65.2, 1);
         INSERT INTO Measurements (id, scale_id, \"timestamp\", weight, imp50, imp5)
           VALUES (3, 1, '2022-09-23 07:50:40.000', 65.4, 594.3, 674.5);",
    )
    .await;

    let (status, _, body) = app.call("GET", "/api/measurements", cookie, None).await;
    assert_eq!(status, StatusCode::OK);
    let ids: Vec<i64> = body
        .as_array()
        .unwrap()
        .iter()
        .map(|m| m["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, [1, 2]);
    assert_eq!(body[0]["timestamp"], "2022-09-20T07:00:00Z");

    let uri = "/api/measurements?from=2022-09-21T00:00:00Z&to=2022-09-22T00:00:00Z";
    let (_, _, body) = app.call("GET", uri, cookie, None).await;
    assert_eq!(body.as_array().unwrap().len(), 1);

    let (_, _, body) = app
        .call("GET", "/api/measurements/unassigned", cookie, None)
        .await;
    assert_eq!(body[0]["id"], 3);
    assert_eq!(body[0]["bodyFatPercent"], Value::Null);

    // Someone without access to the scale cannot claim the reading.
    app.call("PUT", "/api/profile", Some(&other_cookie), Some(profile()))
        .await;
    let (status, _, _) = app
        .call(
            "POST",
            "/api/measurements/3/assign",
            Some(&other_cookie),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _, _) = app
        .call("POST", "/api/measurements/3/assign", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = app.call("GET", "/api/measurements", cookie, None).await;
    let claimed = &body[2];
    assert_eq!(claimed["id"], 3);
    // Same values as Measurements row 3087 of the real database
    assert_eq!(claimed["bodyFatPercent"], 32.5);
    assert_eq!(claimed["metabolicRate"], 1921.5);
    assert_eq!(claimed["implausible"], false);

    let (status, _, _) = app
        .call("POST", "/api/measurements/3/assign", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "already assigned");
    let (status, _, _) = app
        .call(
            "POST",
            "/api/measurements/3/unassign",
            Some(&other_cookie),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not theirs");
    let (status, _, _) = app
        .call("POST", "/api/measurements/3/unassign", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = app
        .call("GET", "/api/measurements/unassigned", cookie, None)
        .await;
    assert_eq!(body[0]["id"], 3);

    // Unassigned readings on one's own scales can be deleted, other people's cannot.
    let (status, _, _) = app
        .call("DELETE", "/api/measurements/3", Some(&other_cookie), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not on their scale");
    let (status, _, _) = app
        .call("DELETE", "/api/measurements/3", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = app
        .call("GET", "/api/measurements/unassigned", cookie, None)
        .await;
    assert_eq!(body, json!([]));
    let (_, _, body) = app.call("GET", "/api/measurements", cookie, None).await;
    assert_eq!(body.as_array().unwrap().len(), 2, "assigned ones are kept");

    // One's own readings can be deleted directly, without unassigning them first.
    let (status, _, _) = app
        .call("DELETE", "/api/measurements/1", Some(&other_cookie), None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not theirs");
    let (status, _, _) = app
        .call("DELETE", "/api/measurements/1", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = app.call("GET", "/api/measurements", cookie, None).await;
    assert_eq!(body.as_array().unwrap().len(), 1);
    assert_ne!(body[0]["id"], 1);
    let (_, _, body) = app
        .call("GET", "/api/measurements/unassigned", cookie, None)
        .await;
    assert_eq!(body, json!([]), "deleted, not unassigned");
    let (status, _, _) = app
        .call("POST", "/api/measurements/1/unassign", cookie, None)
        .await;
    assert_eq!(
        status,
        StatusCode::NOT_FOUND,
        "deleted readings cannot be unassigned"
    );

    // Deleting only marks the reading; it can be restored.
    let (status, _, _) = app
        .call(
            "POST",
            "/api/measurements/1/restore",
            Some(&other_cookie),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not theirs");
    let (status, _, _) = app
        .call("POST", "/api/measurements/1/restore", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = app
        .call("POST", "/api/measurements/1/restore", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND, "not deleted");
    let (_, _, body) = app.call("GET", "/api/measurements", cookie, None).await;
    assert_eq!(body.as_array().unwrap().len(), 2);
    assert_eq!(body[0]["id"], 1, "back, with its values");
    assert_eq!(body[0]["weight"], 65.0);

    // The deleted unassigned reading can be restored too, but not claimed while deleted.
    let (status, _, _) = app
        .call("POST", "/api/measurements/3/assign", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _, _) = app
        .call("POST", "/api/measurements/3/restore", cookie, None)
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (_, _, body) = app
        .call("GET", "/api/measurements/unassigned", cookie, None)
        .await;
    assert_eq!(body[0]["id"], 3);
}

#[tokio::test]
async fn passkey_ceremonies_start() {
    let app = app().await;
    let (status, _, body) = app.call("POST", "/api/auth/login/start", None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(body["ceremonyId"].is_string());
    assert!(
        body["options"]["publicKey"]["challenge"].is_string(),
        "{body}"
    );

    let (status, _, _) = app
        .call(
            "POST",
            "/api/auth/register/start",
            None,
            Some(json!({ "invite": "nope" })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, _, _) = app
        .call("POST", "/api/auth/register/start", None, Some(json!({})))
        .await;
    assert_eq!(
        status,
        StatusCode::UNAUTHORIZED,
        "no invite and not logged in"
    );

    let user_id: i64 = sqlx::query_scalar("INSERT INTO Users DEFAULT VALUES RETURNING id")
        .fetch_one(app.db.pool())
        .await
        .unwrap();
    let invite = create_invite(app.db.pool(), user_id).await.unwrap();
    let (status, _, body) = app
        .call(
            "POST",
            "/api/auth/register/start",
            None,
            Some(json!({ "invite": invite })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let rp = &body["options"]["publicKey"]["rp"];
    assert_eq!(rp["id"], "phoehnlix.example.org");
    // Login is usernameless, so the passkey must be discoverable.
    let selection = &body["options"]["publicKey"]["authenticatorSelection"];
    assert_eq!(selection["residentKey"], "required", "{body}");
    assert_eq!(selection["requireResidentKey"], true);
}

#[tokio::test]
async fn cross_origin_changes_are_refused() {
    let app = app().await;
    let (_, cookie) = app.login().await;
    let request = |origin: &str| {
        Request::post("/api/auth/logout")
            .header(header::COOKIE, &cookie)
            .header(header::ORIGIN, origin)
            .body(Body::empty())
            .unwrap()
    };
    let other = app
        .router
        .clone()
        .oneshot(request("https://ha.example.org"))
        .await
        .unwrap();
    assert_eq!(other.status(), StatusCode::FORBIDDEN);
    let own = app
        .router
        .clone()
        .oneshot(request("https://phoehnlix.example.org"))
        .await
        .unwrap();
    assert_eq!(own.status(), StatusCode::OK);
}

#[tokio::test]
async fn last_passkey_cannot_be_deleted() {
    let app = app().await;
    let (_, cookie) = app.login().await;
    app.sql(
        "INSERT INTO Passkeys (id, user_id, credential_id, passkey, name, created_at)
           VALUES (7, 1, X'01', '{}', 'Phone', '2026-01-01 00:00:00.000');",
    )
    .await;
    let (_, _, body) = app
        .call("GET", "/api/auth/passkeys", Some(&cookie), None)
        .await;
    assert_eq!(
        body,
        json!([{ "id": 7, "name": "Phone", "createdAt": "2026-01-01T00:00:00Z", "lastUsedAt": null }])
    );
    let (status, _, _) = app
        .call("DELETE", "/api/auth/passkeys/7", Some(&cookie), None)
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
}

/// Needs `npm run build` in frontend/ (debug builds read frontend/dist at runtime).
#[tokio::test]
async fn serves_frontend_with_spa_fallback() {
    let app = app().await;
    let get = |uri: &'static str| {
        let router = app.router.clone();
        async move {
            let request = Request::builder().uri(uri).body(Body::empty()).unwrap();
            router.oneshot(request).await.unwrap()
        }
    };

    for uri in ["/", "/profile", "/register"] {
        let response = get(uri).await;
        assert_eq!(response.status(), StatusCode::OK, "{uri}");
        let headers = response.headers();
        assert!(
            headers[header::CONTENT_TYPE]
                .to_str()
                .unwrap()
                .starts_with("text/html")
        );
        assert_eq!(headers[header::CACHE_CONTROL], "no-cache");
        assert!(headers.contains_key(header::CONTENT_SECURITY_POLICY));
    }

    assert_eq!(
        get("/assets/missing.js").await.status(),
        StatusCode::NOT_FOUND
    );
    let response = get("/api/nothing-here").await;
    assert_eq!(response.status(), StatusCode::NOT_FOUND);
    assert_eq!(response.headers()[header::CONTENT_TYPE], "application/json");
}

#[tokio::test]
async fn push_subscriptions() {
    use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
    let app = app().await;
    let (user_id, cookie) = app.login().await;
    let cookie = Some(cookie.as_str());

    let (status, _, body) = app.call("GET", "/api/push/key", cookie, None).await;
    assert_eq!(status, StatusCode::OK);
    let key = BASE64_URL_SAFE_NO_PAD
        .decode(body["publicKey"].as_str().unwrap())
        .unwrap();
    assert_eq!((key.len(), key[0]), (65, 4), "uncompressed P-256 point");

    // A real browser key (from web-push-native's tests) and a 16-byte secret.
    let keys = json!({
        "p256dh": "BLn9b-VR0ca83knDNZ32dCHGyjJp-1riX9ZTN40MqV8K_LpQmLqxC_DoHvqvFXO_nGdAB4W9dogZb_sM-uV4JbY",
        "auth": "_ordMnz7uTCmrpBTeUV4Bw"
    });
    let endpoint = "https://fcm.googleapis.com/fcm/send/abc";
    let subscription = json!({ "endpoint": endpoint, "expirationTime": null, "keys": keys });
    for _ in 0..2 {
        let (status, _, _) = app
            .call(
                "POST",
                "/api/push/subscriptions",
                cookie,
                Some(subscription.clone()),
            )
            .await;
        assert_eq!(status, StatusCode::NO_CONTENT, "subscribing again is fine");
    }
    let owner: i64 = sqlx::query_scalar("SELECT user_id FROM PushSubscriptions")
        .fetch_one(app.db.pool())
        .await
        .unwrap();
    assert_eq!(owner, user_id);

    // Only known push services, so the server cannot be pointed into the LAN.
    let lan = json!({ "endpoint": "https://192.168.10.1/", "keys": keys });
    let (status, _, _) = app
        .call("POST", "/api/push/subscriptions", cookie, Some(lan))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let bad_keys = json!({ "endpoint": endpoint, "keys": { "p256dh": "AAAA", "auth": "AAAA" } });
    let (status, _, _) = app
        .call("POST", "/api/push/subscriptions", cookie, Some(bad_keys))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // No reading yet to send as a test.
    let (status, _, _) = app
        .call(
            "POST",
            "/api/push/test",
            cookie,
            Some(json!({ "endpoint": endpoint })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);

    // Someone else cannot remove it.
    let (_, other) = app.login().await;
    let (status, _, _) = app
        .call(
            "DELETE",
            "/api/push/subscriptions",
            Some(other.as_str()),
            Some(json!({ "endpoint": endpoint })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let (status, _, _) = app
        .call(
            "DELETE",
            "/api/push/subscriptions",
            cookie,
            Some(json!({ "endpoint": endpoint })),
        )
        .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM PushSubscriptions")
        .fetch_one(app.db.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}
