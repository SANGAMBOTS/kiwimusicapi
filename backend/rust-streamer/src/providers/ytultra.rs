use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tracing::{debug, info, warn};

use crate::error::ProviderError;
use crate::models::TrackMetadata;
use crate::providers::probe_media_url;
use crate::security::SecurityValidator;

const YTULTRA_RESOLVER_URL: &str = "https://api.ytultra.com/ikool/youtube/download";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct YtUltraProvider {
    resolver_client: Client,
    probe_client: Client,
}

impl YtUltraProvider {
    pub fn new() -> Self {
        let resolver_client = Client::builder()
            .timeout(Duration::from_secs(10))
            .user_agent(BROWSER_UA)
            .build()
            .unwrap_or_else(|_| Client::new());

        let probe_client = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(BROWSER_UA)
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            resolver_client,
            probe_client,
        }
    }

    pub async fn get_track(
        &self,
        track_id: &str,
        security: &SecurityValidator,
    ) -> Result<Option<TrackMetadata>, ProviderError> {
        let video_id = track_id.strip_prefix("yt_").unwrap_or(track_id);
        let watch_url = format!("https://www.youtube.com/watch?v={}", video_id);
        let started = Instant::now();

        let resp = self
            .resolver_client
            .post(YTULTRA_RESOLVER_URL)
            .header("Content-Type", "application/json")
            .header("Origin", "https://www.ytultra.com")
            .header("Referer", "https://www.ytultra.com/en/youtube-video-downloader/")
            .json(&json!({ "url": watch_url }))
            .send()
            .await
            .map_err(|e| ProviderError::Network {
                provider: "ytultra".to_string(),
                message: format!("resolver request failed ({}ms): {}", started.elapsed().as_millis(), e),
            })?;

        let status = resp.status();
        if !status.is_success() {
            warn!(
                "YTUltra resolver returned HTTP {} for '{}' in {}ms",
                status,
                video_id,
                started.elapsed().as_millis()
            );
            return Ok(None);
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::Extraction(format!("ytultra JSON parse error: {}", e)))?;

        let medias = match body
            .get("data")
            .and_then(|d| d.get("medias"))
            .and_then(|m| m.as_array())
        {
            Some(arr) if !arr.is_empty() => arr,
            _ => {
                debug!("YTUltra returned no medias for '{}'", video_id);
                return Ok(None);
            }
        };

        // Select first matching audio candidate
        let mut selected: Option<(String, String)> = None;
        for item in medias {
            if !is_audio_candidate(item) {
                continue;
            }
            let Some(media_url) = item.get("url").and_then(|u| u.as_str()) else {
                continue;
            };
            if media_url.is_empty() {
                continue;
            }
            if let Err(err) = security.validate_url(media_url) {
                warn!("YTUltra candidate rejected by security validator: {}", err);
                continue;
            }

            let ext = item
                .get("extension")
                .and_then(|v| v.as_str())
                .map(|s| s.to_lowercase())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "m4a".to_string());

            if !probe_media_url(&self.probe_client, "ytultra", media_url).await {
                continue;
            }
            selected = Some((media_url.to_string(), ext));
            break;
        }

        let Some((media_url, audio_format)) = selected else {
            debug!("YTUltra found no valid audio candidate for '{}'", video_id);
            return Ok(None);
        };

        let title = body
            .get("data")
            .and_then(|d| d.get("title"))
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Title")
            .to_string();

        let artist = body
            .get("data")
            .and_then(|d| d.get("author"))
            .and_then(|v| v.as_str())
            .unwrap_or("YouTube")
            .to_string();

        let thumbnail = body
            .get("data")
            .and_then(|d| d.get("thumbnail"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        info!(
            "YTUltra resolved & verified '{}' in {}ms",
            video_id,
            started.elapsed().as_millis()
        );

        Ok(Some(TrackMetadata {
            provider: "ytultra".to_string(),
            provider_song_id: video_id.to_string(),
            track_id: format!("yt_{}", video_id),
            title,
            artist,
            album: None,
            duration: 0,
            language: None,
            thumbnail,
            source_url: media_url,
            audio_format,
        }))
    }
}

fn is_audio_candidate(item: &Value) -> bool {
    if item.get("audio").and_then(|v| v.as_bool()) == Some(true) {
        return true;
    }
    if let Some(mime) = item.get("mime").and_then(|v| v.as_str()) {
        if mime.to_ascii_lowercase().starts_with("audio/") {
            return true;
        }
    }
    for key in ["format", "extension"] {
        if let Some(val) = item.get(key).and_then(|v| v.as_str()) {
            let lower = val.to_ascii_lowercase();
            if lower.contains("mp3") || lower.contains("m4a") || lower.contains("audio") {
                return true;
            }
        }
    }
    if let Some(url) = item.get("url").and_then(|v| v.as_str()) {
        let lower = url.to_ascii_lowercase();
        if lower.contains("mime=audio") || lower.contains("mime%3daudio") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    #[test]
    fn selects_audio_and_excludes_video_only() {
        assert!(is_audio_candidate(&json!({"mime":"audio/mp4"})));
        assert!(is_audio_candidate(&json!({"url":"https://example.org/?mime%3Daudio"})));
        assert!(!is_audio_candidate(&json!({"audio":false,"mime":"video/mp4"})));
    }
}
