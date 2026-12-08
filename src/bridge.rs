//! The HTTP endpoint the Soehnle bridge talks to, in place of `bridge1.soehnle.de`.
//!
//! Serve this only on the LAN: the bridge cannot authenticate, and it reaches us through a
//! local DNS entry for `bridge1.soehnle.de`. Some bridges send the absolute URL
//! (`GET http://bridge1.soehnle.de/devicedataservice/dataservice?...`) as if talking to a
//! proxy; hyper parses that and routing only sees the path, so one route covers both.

use std::collections::HashMap;

use axum::Router;
use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use chrono::Utc;

use crate::db::{Db, InsertOutcome};
use crate::protocol::{self, Request};
use crate::push::SharedPush;

#[derive(Clone)]
struct BridgeState {
    db: Db,
    /// None in tests that do not care about notifications.
    push: Option<SharedPush>,
}

pub fn router(db: Db, push: Option<SharedPush>) -> Router {
    Router::new()
        .route("/devicedataservice/dataservice", get(dataservice))
        .with_state(BridgeState { db, push })
}

async fn dataservice(
    State(BridgeState { db, push }): State<BridgeState>,
    Query(query): Query<HashMap<String, String>>,
) -> Response {
    let Some(data) = query.get("data") else {
        return (StatusCode::BAD_REQUEST, "missing data parameter").into_response();
    };

    let request = match protocol::parse_request(data) {
        Ok(request) => request,
        Err(e) => {
            tracing::warn!(data, error = %e, "rejected bridge request");
            return (StatusCode::BAD_REQUEST, e.to_string()).into_response();
        }
    };

    match &request {
        Request::Measurement(measurement) => match db.insert_measurement(measurement).await {
            Ok(InsertOutcome::Inserted { id, profile_id }) => {
                tracing::info!(
                    id,
                    ?profile_id,
                    weight = measurement.weight,
                    "stored measurement"
                );
                if let Some(push) = &push {
                    push.spawn_notify(id);
                }
            }
            Ok(InsertOutcome::Duplicate) => {
                tracing::warn!(?measurement, "ignoring duplicate measurement");
            }
            Err(e) => {
                // No acknowledgement: the scale keeps the reading and sends it again later.
                tracing::error!(data, error = ?e, "cannot store measurement");
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        },
        Request::Registration { sender } => {
            tracing::warn!(%sender, "scale registration request; pairing is not supported");
        }
        Request::Other(_) => {}
    }

    let body = protocol::response(&request, Utc::now());
    tracing::info!(
        request = data.as_str(),
        response = body.as_deref().map(str::trim_end).unwrap_or(""),
        "handled bridge request"
    );
    (
        [(header::CONTENT_TYPE, "text/plain; charset=UTF-8")],
        body.unwrap_or_default(),
    )
        .into_response()
}
