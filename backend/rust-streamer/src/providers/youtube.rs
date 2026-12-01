use reqwest::Client;
use serde_json::{json, Value};
use std::time::Duration;
use tracing::{debug, warn};

use crate::error::ProviderError;
use crate::models::TrackMetadata;

/// Pure-Rust YouTube / YouTube Music InnerTube reverse-engineered provider.
#[derive(Clone)]
pub struct YouTubeProvider {
    client: Client,
    api_key: String,
}

impl YouTubeProvider {
    pub fn new(timeout_secs: u64) -> Self {
        let client = Client::builder()
            .timeout(Duration::from_secs(timeout_secs))
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36")
            .build()
            .unwrap_or_else(|_| Client::new());

        let api_key = std::env::var("YOUTUBE_INNERTUBE_KEY")
            .unwrap_or_else(|_| "AIzaSyC9XL3ZjWddXya6X74dJoCTL-WEYFDNX30".to_string());

        Self { client, api_key }
    }

    /// Search tracks via YouTube InnerTube `/youtubei/v1/search`.
    pub async fn search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<TrackMetadata>, ProviderError> {
        let url = format!(
            "https://www.youtube.com/youtubei/v1/search?key={}",
            self.api_key
        );

        let payload = json!({
            "context": {
                "client": {
                    "clientName": "WEB",
                    "clientVersion": "2.20240726.00.00",
                    "hl": "en",
                    "gl": "US"
                }
            },
            "query": format!("{} audio", query)
        });

        let resp = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| ProviderError::Network {
                provider: "youtube".to_string(),
                message: format!("YouTube InnerTube search failed: {}", e),
            })?;

        if !resp.status().is_success() {
            return Err(ProviderError::Network {
                provider: "youtube".to_string(),
                message: format!("YouTube InnerTube returned HTTP {}", resp.status()),
            });
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::Extraction(format!("YouTube JSON parse error: {}", e)))?;

        let mut results = Vec::new();
        self.extract_video_renderers(&body, &mut results, limit);
        debug!("YouTube InnerTube search for '{}' returned {} results", query, results.len());
        Ok(results)
    }

    /// Resolve a YouTube video ID (`yt_<id>` or raw 11-char ID) via InnerTube `/youtubei/v1/player`.
    pub async fn get_track(&self, track_id: &str) -> Result<Option<TrackMetadata>, ProviderError> {
        let video_id = track_id.strip_prefix("yt_").unwrap_or(track_id);
        let url = format!(
            "https://www.youtube.com/youtubei/v1/player?key={}",
            self.api_key
        );

        let payload = json!({
            "context": {
                "client": {
                    "clientName": "ANDROID_MUSIC",
                    "clientVersion": "7.02.52",
                    "androidSdkVersion": 34,
                    "hl": "en",
                    "gl": "US"
                }
            },
            "videoId": video_id,
            "contentCheckOk": true,
            "racyCheckOk": true
        });

        let resp = self
            .client
            .post(&url)
            .json(&payload)
            .send()
            .await
            .map_err(|e| ProviderError::Network {
                provider: "youtube".to_string(),
                message: format!("YouTube player request failed: {}", e),
            })?;

        if !resp.status().is_success() {
            warn!("YouTube player returned HTTP {} for {}", resp.status(), video_id);
            return Ok(None);
        }

        let body: Value = resp
            .json()
            .await
            .map_err(|e| ProviderError::Extraction(format!("YouTube player JSON error: {}", e)))?;

        let details: &Value = match body.get("videoDetails") {
            Some(v) => v,
            None => return Ok(None),
        };

        let title = details
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Title")
            .to_string();
        let artist = details
            .get("author")
            .and_then(|v| v.as_str())
            .unwrap_or("Unknown Artist")
            .to_string();
        let duration = details
            .get("lengthSeconds")
            .and_then(|v| v.as_str())
            .and_then(|s| s.parse::<u64>().ok())
            .unwrap_or(0);
        let thumbnail = details
            .get("thumbnail")
            .and_then(|t| t.get("thumbnails"))
            .and_then(|arr| arr.as_array())
            .and_then(|arr| arr.last())
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(|s| s.to_string());

        let source_url = body
            .get("streamingData")
            .and_then(|s| s.get("adaptiveFormats"))
            .and_then(|f| f.as_array())
            .and_then(|formats| {
                formats
                    .iter()
                    .filter(|f| {
                        f.get("mimeType")
                            .and_then(|m| m.as_str())
                            .map(|m| m.starts_with("audio/"))
                            .unwrap_or(false)
                    })
                    .filter_map(|f| {
                        let bitrate = f.get("bitrate").and_then(|b| b.as_u64()).unwrap_or(0);
                        let url = f.get("url").and_then(|u| u.as_str())?;
                        Some((bitrate, url.to_string()))
                    })
                    .max_by_key(|(bitrate, _)| *bitrate)
                    .map(|(_, url)| url)
            })
            .unwrap_or_default();

        Ok(Some(TrackMetadata {
            provider: "youtube".to_string(),
            provider_song_id: video_id.to_string(),
            track_id: format!("yt_{}", video_id),
            title,
            artist,
            album: None,
            duration,
            language: None,
            thumbnail,
            source_url,
            audio_format: "m4a".to_string(),
        }))
    }

    fn extract_video_renderers(
        &self,
        node: &Value,
        out: &mut Vec<TrackMetadata>,
        limit: usize,
    ) {
        if out.len() >= limit {
            return;
        }
        match node {
            Value::Object(map) => {
                if let Some(vr) = map.get("videoRenderer") {
                    if let Some(video_id) = vr.get("videoId").and_then(|v| v.as_str()) {
                        let title = vr
                            .get("title")
                            .and_then(|t| t.get("runs"))
                            .and_then(|r| r.as_array())
                            .and_then(|r| r.first())
                            .and_then(|r| r.get("text"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("Unknown")
                            .to_string();

                        let artist = vr
                            .get("ownerText")
                            .and_then(|t| t.get("runs"))
                            .and_then(|r| r.as_array())
                            .and_then(|r| r.first())
                            .and_then(|r| r.get("text"))
                            .and_then(|t| t.as_str())
                            .unwrap_or("YouTube")
                            .to_string();

                        let thumbnail = vr
                            .get("thumbnail")
                            .and_then(|t| t.get("thumbnails"))
                            .and_then(|a| a.as_array())
                            .and_then(|a| a.last())
                            .and_then(|t| t.get("url"))
                            .and_then(|u| u.as_str())
                            .map(|s| s.to_string());

                        out.push(TrackMetadata {
                            provider: "youtube".to_string(),
                            provider_song_id: video_id.to_string(),
                            track_id: format!("yt_{}", video_id),
                            title,
                            artist,
                            album: None,
                            duration: 0,
                            language: None,
                            thumbnail,
                            source_url: String::new(),
                            audio_format: "m4a".to_string(),
                        });
                    }
                }
                for (_, v) in map {
                    self.extract_video_renderers(v, out, limit);
                    if out.len() >= limit {
                        break;
                    }
                }
            }
            Value::Array(arr) => {
                for v in arr {
                    self.extract_video_renderers(v, out, limit);
                    if out.len() >= limit {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
}
