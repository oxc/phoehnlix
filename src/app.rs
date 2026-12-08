//! The web app: the JSON API under `/api` and the frontend. Published through the reverse proxy, unlike the
//! bridge endpoint.

use axum::Router;
use axum::extract::{Request, State};
use axum::http::{Method, StatusCode, header};
use axum::middleware::{self, Next};
use axum::response::{IntoResponse, Response};

use crate::auth::SharedAuth;
use crate::db::Db;
use crate::push::SharedPush;

#[derive(Clone)]
pub struct AppState {
    pub db: Db,
    pub auth: SharedAuth,
    pub push: SharedPush,
}

pub fn router(state: AppState) -> Router {
    let api = crate::api::routes()
        .merge(crate::auth::routes())
        .merge(crate::push::routes());
    Router::new()
        .nest("/api", api)
        .fallback(crate::web::serve)
        .layer(middleware::from_fn_with_state(state.clone(), same_origin))
        .with_state(state)
}

/// Refuses state-changing requests from other origins, see [`crate::auth::Auth::allows_origin`].
async fn same_origin(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let safe = matches!(
        *request.method(),
        Method::GET | Method::HEAD | Method::OPTIONS
    );
    let origin = request
        .headers()
        .get(header::ORIGIN)
        .and_then(|v| v.to_str().ok());
    if !safe && !state.auth.allows_origin(origin) {
        tracing::warn!(?origin, uri = %request.uri(), "refused cross-origin request");
        return StatusCode::FORBIDDEN.into_response();
    }
    next.run(request).await
}
