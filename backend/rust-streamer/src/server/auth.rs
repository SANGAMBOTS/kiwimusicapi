use axum::{
    extract::Request,
    http::{HeaderMap, StatusCode},
    middleware::Next,
    response::{IntoResponse, Json, Response},
};
use serde_json::json;

pub async fn require_internal_auth(headers: HeaderMap, request: Request, next: Next) -> Response {
    let expected_secret = std::env::var("INTERNAL_API_SECRET").unwrap_or_default();

    let provided_secret = headers
        .get("x-internal-secret")
        .and_then(|v| v.to_str().ok());

    match provided_secret {
        Some(secret) if !expected_secret.is_empty() && secret == expected_secret => {
            next.run(request).await
        }
        _ => (
            StatusCode::FORBIDDEN,
            Json(json!({
                "success": false,
                "error": {
                    "code": "FORBIDDEN",
                    "message": "Invalid or missing internal authorization secret"
                }
            })),
        )
            .into_response(),
    }
}

use mongodb::{
    bson::{doc, Document},
    Client, Collection,
};
use tokio::{
    sync::OnceCell,
    time::{timeout, Duration},
};

static KEYS: OnceCell<Collection<Document>> = OnceCell::const_new();

fn first_env(names: &[&str]) -> Option<String> {
    names
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .map(|v| v.trim().to_owned())
        .find(|v| !v.is_empty())
}

pub fn is_mongo_uri(uri: &str) -> bool {
    uri.starts_with("mongodb://") || uri.starts_with("mongodb+srv://")
}

fn bot_uri() -> Option<String> {
    first_env(&[
        "MONGO_URI",
        "MONGODB_URI",
        "MONGO_URL",
        "MONGODB_URL",
        "MONGO_PUBLIC_URL",
    ])
    .or_else(|| first_env(&["DATABASE_URL"]).filter(|u| is_mongo_uri(u)))
}

pub fn bot_config_status() -> &'static str {
    match bot_uri() {
        None => "missing",
        Some(u) if !is_mongo_uri(&u) => "invalid",
        _ => "configured",
    }
}

async fn bot_keys() -> Result<Collection<Document>, ()> {
    let uri = bot_uri().ok_or(())?;
    let name = first_env(&["MONGO_DB", "MONGODB_DB"]).unwrap_or_else(|| "kiwi_music".into());
    let client = Client::with_uri_str(uri).await.map_err(|_| {
        tracing::error!("Bot database client initialization failed");
    })?;
    Ok(client.database(&name).collection("api_keys"))
}

// Establish DNS, TLS and MongoDB authentication before the first search.
// No user key or authorization result is cached. Retry normally on requests.
pub async fn warm_bot_connection() {
    if bot_config_status() != "configured" {
        return;
    }
    let warm = async {
        let keys = KEYS.get_or_try_init(bot_keys).await?;
        keys.find_one(doc! { "_id": { "$in": [] } })
            .projection(doc! { "_id": 1 })
            .await
            .map_err(|_| ())?;
        Ok::<(), ()>(())
    };
    if !matches!(timeout(Duration::from_secs(4), warm).await, Ok(Ok(()))) {
        tracing::warn!("Bot database warmup unavailable, will retry on request");
    }
}

fn key_format(key: &str) -> bool {
    key.len() == 53 && key.starts_with("kiwi_") && key[5..].bytes().all(|b| b.is_ascii_hexdigit())
}

// Charge one authorized request, including edge hits. Atomic update prevents
// concurrent requests from spending the same remaining quota.
async fn authorize(key: &str, search: bool) -> Result<bool, ()> {
    let keys = KEYS.get_or_try_init(bot_keys).await?;
    if search {
        return keys
            .find_one(doc! {"api_key":key, "active":true, "revoked_at":null})
            .projection(doc! {"_id":1})
            .await
            .map(|item| item.is_some())
            .map_err(|_| ());
    }
    let result = keys
        .update_one(
            doc! {
                "api_key": key, "active": true, "revoked_at": null,
                "quota_limit": {"$type": "number"}, "used": {"$type": "number"},
                "$expr": {"$lt": ["$used", "$quota_limit"]}
            },
            doc! {"$inc": {"used": 1_i64}},
        )
        .await
        .map_err(|_| ())?;
    Ok(result.modified_count == 1)
}

pub async fn require_bot_key(request: Request, next: Next) -> Response {
    let key = request
        .headers()
        .get("x-api-key")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let status = if !key_format(key) {
        StatusCode::FORBIDDEN
    } else {
        match timeout(
            Duration::from_secs(5),
            authorize(key, request.uri().path() == "/v1/search"),
        )
        .await
        {
            Ok(Ok(true)) => return next.run(request).await,
            Ok(Ok(false)) => StatusCode::FORBIDDEN,
            _ => StatusCode::SERVICE_UNAVAILABLE,
        }
    };
    (
        status,
        [("cache-control", "private, no-store")],
        Json(json!({"success":false,"error":"Stream authorization failed"})),
    )
        .into_response()
}

#[test]
fn validates_bot_key_shape() {
    assert!(key_format(&format!("kiwi_{}", "ab".repeat(24))));
    assert!(!key_format("kiwi_"));
    assert!(!key_format(&format!("kiwi_{}", "xz".repeat(24))));
}

#[test]
fn distinguishes_music_storage_from_bot_database() {
    assert!(is_mongo_uri("mongodb+srv://cluster.example"));
    assert!(is_mongo_uri("mongodb://localhost"));
    assert!(!is_mongo_uri("postgres://localhost"));
}
