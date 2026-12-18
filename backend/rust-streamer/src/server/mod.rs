pub mod auth;
pub mod stream;

use axum::{
    middleware,
    routing::{get, post},
    Router,
};
use std::net::SocketAddr;
use tracing::info;

pub use auth::require_internal_auth;
pub use stream::{health_handler, internal_acquire_handler, stream_handler, AppState};

pub fn build_router(state: AppState) -> Router {
    let streams = Router::new()
        .route("/stream/{track_id}", get(stream_handler))
        .route("/v1/stream/{track_id}", get(stream_handler))
        .route("/v1/search", get(search))
        .route(
            "/internal/verify-stream",
            post(|| async { axum::http::StatusCode::NO_CONTENT }),
        )
        .layer(middleware::from_fn(auth::require_bot_key));

    let internal_routes = Router::new()
        .route("/internal/acquire", post(internal_acquire_handler))
        .layer(middleware::from_fn(require_internal_auth));

    Router::new()
        .route("/", get(health_handler))
        .route("/health", get(health_handler))
        .route("/v1/health", get(health_handler))
        .merge(streams)
        .merge(internal_routes)
        .with_state(state)
}

pub async fn start_server(
    state: AppState,
    port: u16,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    auth::warm_bot_connection().await;
    let router = build_router(state);
    let addr = SocketAddr::from(([0, 0, 0, 0], port));
    info!("Starting Kiwi Rust Streaming Engine on http://{}", addr);

    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router).await?;
    Ok(())
}

#[derive(serde::Deserialize)]
struct Search {
    q: String,
    limit: Option<usize>,
}

async fn search(
    axum::extract::State(state): axum::extract::State<AppState>,
    axum::extract::Query(params): axum::extract::Query<Search>,
) -> Result<axum::Json<serde_json::Value>, axum::http::StatusCode> {
    let query = params.q.trim();
    if query.is_empty() || query.len() > 256 {
        return Err(axum::http::StatusCode::BAD_REQUEST);
    }
    let limit = params.limit.unwrap_or(10).clamp(1, 30);
    let tracks = state
        .provider_manager
        .search(query, limit)
        .await
        .map_err(|_| axum::http::StatusCode::BAD_GATEWAY)?;
    let results: Vec<_> = tracks
        .into_iter()
        .take(limit)
        .map(|track| {
            serde_json::json!({
                "track_id":track.track_id, "title":track.title, "artist":track.artist,
                "album":track.album, "duration":track.duration, "thumbnail":track.thumbnail,
                "provider":track.provider
            })
        })
        .collect();
    Ok(axum::Json(
        serde_json::json!({"success":true,"results":results}),
    ))
}
