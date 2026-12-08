//! Talks to the bridge endpoint over raw TCP, the way the bridge does, against a fresh
//! database.

use chrono::FixedOffset;
use phoehnlix::db::Db;
use phoehnlix::protocol::sign;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const MEASUREMENT: &str = "24e4e40906737c9e020200d9c901b8132af24223b40ee3109f0000000000dcc2d83d";
const ACK: &str = "A00000000000000001000000000000000000000000000000bec650a1\n";

struct Server {
    addr: std::net::SocketAddr,
    db: Db,
    _dir: tempfile::TempDir,
}

async fn start() -> Server {
    start_with(false).await
}

/// With `push`, new readings are sent as push notifications.
async fn start_with(push: bool) -> Server {
    let dir = tempfile::tempdir().unwrap();
    let url = format!("sqlite://{}", dir.path().join("test.sqlite").display());
    let db = Db::connect(&url, FixedOffset::east_opt(0).unwrap())
        .await
        .unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let push = if push {
        Some(
            phoehnlix::push::Push::new(db.clone(), "https://phoehnlix.example.org")
                .await
                .unwrap(),
        )
    } else {
        None
    };
    let router = phoehnlix::bridge::router(db.clone(), push);
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    Server {
        addr,
        db,
        _dir: dir,
    }
}

/// Sends `request_head` verbatim and returns (status line, body).
async fn raw(server: &Server, request_head: &str) -> (String, String) {
    let mut stream = TcpStream::connect(server.addr).await.unwrap();
    stream.write_all(request_head.as_bytes()).await.unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).await.unwrap();
    let (head, body) = response.split_once("\r\n\r\n").expect("complete response");
    (head.lines().next().unwrap().to_owned(), body.to_owned())
}

fn absolute_form(data: &str) -> String {
    format!(
        "GET http://bridge1.soehnle.de/devicedataservice/dataservice?data={data} HTTP/1.1\r\n\
         Host: bridge1.soehnle.de\r\nConnection: close\r\n\r\n"
    )
}

#[tokio::test]
async fn absolute_form_request() {
    let server = start().await;
    let (status, body) = raw(&server, &absolute_form(MEASUREMENT)).await;
    assert_eq!(status, "HTTP/1.1 200 OK");
    assert_eq!(body, ACK);
}

#[tokio::test]
async fn origin_form_http10_without_host() {
    let server = start().await;
    let request = format!("GET /devicedataservice/dataservice?data={MEASUREMENT} HTTP/1.0\r\n\r\n");
    let (status, body) = raw(&server, &request).await;
    assert_eq!(status, "HTTP/1.0 200 OK");
    assert_eq!(body, ACK);
}

#[tokio::test]
async fn bad_checksum_is_rejected() {
    let server = start().await;
    let bad = format!("{}00000000", &MEASUREMENT[..60]);
    let (status, _) = raw(&server, &absolute_form(&bad)).await;
    assert_eq!(status, "HTTP/1.1 400 Bad Request");
}

#[tokio::test]
async fn measurement_is_assigned_to_matching_profile() {
    let server = start().await;
    let pool = server.db.pool();
    // A profile on this scale with recent weights around 91 kg, and one around 65 kg.
    sqlx::raw_sql(
        "INSERT INTO Users (id) VALUES (1), (2);
         INSERT INTO Profiles (user_id, name, sex, birthday, height, activity_level)
           VALUES (1, 'A', 0, '1984-09-14', 191, 2), (2, 'B', 1, '1985-06-17', 168, 2);
         INSERT INTO Scales (id, serial) VALUES (1, X'e4e40906737c9e020200d9c9');
         INSERT INTO ProfileScales (profile_id, scale_id) VALUES (1, 1), (2, 1);
         INSERT INTO Measurements (scale_id, \"timestamp\", weight, profile_id)
           VALUES (1, '2020-03-01 08:00:00', 91.0, 1), (1, '2020-03-02 08:00:00', 65.0, 2);",
    )
    .execute(pool)
    .await
    .unwrap();

    let (_, body) = raw(&server, &absolute_form(MEASUREMENT)).await;
    assert_eq!(body, ACK);

    let row: (String, Option<i64>, Option<f64>, Option<f64>) = sqlx::query_as(
        "SELECT \"timestamp\", profile_id, age, body_fat FROM Measurements WHERE weight = 91.4",
    )
    .fetch_one(pool)
    .await
    .unwrap();
    assert_eq!(row.0, "2020-03-11 00:13:54.000");
    assert_eq!(row.1, Some(1));
    assert_eq!(row.2, Some(35.512));
    assert!(row.3.is_some(), "BIA values computed");

    // The bridge re-sending the same reading is acknowledged but not stored twice.
    let (status, body) = raw(&server, &absolute_form(MEASUREMENT)).await;
    assert_eq!((status.as_str(), body.as_str()), ("HTTP/1.1 200 OK", ACK));
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM Measurements")
        .fetch_one(pool)
        .await
        .unwrap();
    assert_eq!(count, 3);
}

#[tokio::test]
async fn registration_is_acknowledged_without_storing() {
    let server = start().await;
    let data = sign("24e4e40906737cba020200ddd9fa072011060741014101ba020200ddd900");
    let (_, body) = raw(&server, &absolute_form(&data)).await;
    assert_eq!(body, ACK);
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM Measurements")
        .fetch_one(server.db.pool())
        .await
        .unwrap();
    assert_eq!(count, 0);
}

/// A push service on localhost: subscription "gone" answers 410, the others 201.
async fn fake_push_service() -> (
    String,
    tokio::sync::mpsc::UnboundedReceiver<(String, axum::http::HeaderMap, Vec<u8>)>,
) {
    use axum::extract::Path;
    use axum::http::{HeaderMap, StatusCode};
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let router = axum::Router::new().route(
        "/push/{name}",
        axum::routing::post(
            move |Path(name): Path<String>, headers: HeaderMap, body: axum::body::Bytes| {
                let tx = tx.clone();
                async move {
                    let status = if name == "gone" {
                        StatusCode::GONE
                    } else {
                        StatusCode::CREATED
                    };
                    tx.send((name, headers, body.to_vec())).unwrap();
                    status
                }
            },
        ),
    );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/push", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    (url, rx)
}

#[tokio::test]
async fn new_reading_is_pushed_to_its_owner() {
    use base64::prelude::{BASE64_URL_SAFE_NO_PAD, Engine};
    use web_push_native::p256::SecretKey;
    use web_push_native::p256::elliptic_curve::Generate;
    use web_push_native::p256::elliptic_curve::sec1::ToSec1Point;

    let server = start_with(true).await;
    let pool = server.db.pool();
    let (push_url, mut received) = fake_push_service().await;
    // The browser's side of the encryption.
    let browser_key = SecretKey::generate();
    let browser_auth = [7u8; 16];
    let p256dh = BASE64_URL_SAFE_NO_PAD.encode(browser_key.public_key().to_sec1_point(false));
    let auth = BASE64_URL_SAFE_NO_PAD.encode(browser_auth);
    sqlx::raw_sql(
        "INSERT INTO Users (id) VALUES (1), (2);
         INSERT INTO Profiles (user_id, name, sex, birthday, height, activity_level)
           VALUES (1, 'A', 0, '1984-09-14', 191, 2), (2, 'B', 1, '1985-06-17', 168, 2);
         INSERT INTO Scales (id, serial) VALUES (1, X'e4e40906737c9e020200d9c9');
         INSERT INTO ProfileScales (profile_id, scale_id) VALUES (1, 1), (2, 1);
         INSERT INTO Measurements (scale_id, \"timestamp\", weight, profile_id)
           VALUES (1, '2020-03-01 08:00:00', 91.0, 1), (1, '2020-03-02 08:00:00', 65.0, 2);",
    )
    .execute(pool)
    .await
    .unwrap();
    for (user, name) in [(1, "phone"), (1, "gone"), (2, "other")] {
        sqlx::query(
            "INSERT INTO PushSubscriptions (user_id, endpoint, p256dh, auth, created_at) \
             VALUES (?, ?, ?, ?, '2026-12-08 00:00:00.000')",
        )
        .bind(user)
        .bind(format!("{push_url}/{name}"))
        .bind(&p256dh)
        .bind(&auth)
        .execute(pool)
        .await
        .unwrap();
    }

    let (_, body) = raw(&server, &absolute_form(MEASUREMENT)).await;
    assert_eq!(body, ACK);

    let mut names = Vec::new();
    for _ in 0..2 {
        let (name, headers, body) =
            tokio::time::timeout(std::time::Duration::from_secs(10), received.recv())
                .await
                .expect("push sent")
                .unwrap();
        assert_eq!(headers["content-encoding"], "aes128gcm");
        assert_eq!(headers["ttl"], "86400");
        assert!(
            headers["authorization"]
                .to_str()
                .unwrap()
                .starts_with("vapid t=")
        );
        let plain = web_push_native::decrypt(body, &browser_key, &browser_auth).unwrap();
        let message: serde_json::Value = serde_json::from_slice(&plain).unwrap();
        assert_eq!(message["kind"], "measurement");
        assert_eq!(message["measurement"]["weight"], 91.4);
        assert_eq!(message["previousWeight"], 91.0);
        assert!(message["measurement"]["bodyFatPercent"].is_number());
        names.push(name);
    }
    names.sort();
    assert_eq!(names, ["gone", "phone"], "only the owner's devices");

    // The push service said the "gone" subscription no longer exists.
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    let endpoints: Vec<String> =
        sqlx::query_scalar("SELECT endpoint FROM PushSubscriptions ORDER BY id")
            .fetch_all(pool)
            .await
            .unwrap();
    assert_eq!(
        endpoints,
        [format!("{push_url}/phone"), format!("{push_url}/other")]
    );
}
