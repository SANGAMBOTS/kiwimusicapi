use reqwest::Client;
use serde_json::Value;
use std::time::Duration;
use tracing::debug;

use crate::error::ProviderError;
use crate::models::TrackMetadata;

/// Pure-Rust Spotify metadata reverse-engineered provider.
/// Uses Spotify's public oEmbed / embed endpoints to resolve track metadata
/// without requiring user OAuth, then hands off to audio providers (JioSaavn/YouTube).
#[derive(Clone)]
pub struct SpotifyProvider {
    client: Client,
}

impl SpotifyProvider {
    pub fn new(timeout_secs: u64) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_else(|_| Client::new());

        Self { client }
    }

    /// Resolve a Spotify track ID (`sp_<id>` or `spotify:track:<id>` or URL) to metadata.
    pub async fn get_track(&self, track_id: &str) -> Result<Option<TrackMetadata>, ProviderError> {
        let clean_id = track_id
            .strip_prefix("sp_")
            .or_else(|| track_id.strip_prefix("spotify:track:"))
            .unwrap_or(track_id);

        let spotify_url = format!("https://open.spotify.com/track/{}", clean_id);
        let oembed_url = format!(
            "https://open.spotify.com/oembed?url={}",
            url::form_urlencoded::byte_serialize(spotify_url.as_bytes()).collect::<String>()
        );

        let resp = self
            .client
            .get(&oembed_url)
            .send()
            .await
            .map_err(|e| ProviderError::NetworkError(format!("Spotify oEmbed failed: {}", e)))?;

        if !resp.status().is_success() {
            return Ok(None);
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::ParseError(format!("Spotify oEmbed JSON error: {}", e)))?;

        let raw_title = body
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Track");

        // Spotify oEmbed title is often "Song Name" or "Song Name - Artist"
        let (title, artist) = if let Some((t, a)) = raw_title.split_once(" - ") {
            (t.trim().to_string(), a.trim().to_string())
        } else {
            (raw_title.trim().to_string(), "Spotify".to_string())
        };

        let thumbnail = body
            .get("thumbnail_url")
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        debug!("Resolved Spotify track {} -> '{}' by '{}'", clean_id, title, artist);

        Ok(Some(TrackMetadata {
            track_id: format!("sp_{}", clean_id),
            title,
            artist,
            album: None,
            duration: 0,
            thumbnail,
            audio_url: None, // Audio is resolved via fallback provider (JioSaavn / YouTube)
            provider: "spotify".to_string(),
        }))
    }
}
