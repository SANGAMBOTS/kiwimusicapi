use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use regex::Regex;
use reqwest::Client;
use serde_json::{json, Value};
use std::time::{Duration, Instant};
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::error::ProviderError;
use crate::models::TrackMetadata;
use crate::providers::probe_media_url;
use crate::security::SecurityValidator;

const Y2JAR_PAGE_BASE: &str = "https://v2.y2jar.cc";
const FALLBACK_MAU: &str = "https://mapi.y2jar.cc";
const FALLBACK_CAU: &str = "https://capi2.y2jar.cc";
const BROWSER_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/126.0.0.0 Safari/537.36";

#[derive(Clone)]
pub struct Y2JarProvider {
    lookup_client: Client,
    probe_client: Client,
}

struct Y2JarPageConfig {
    tk: String,
    mau: String,
    cau: String,
}

impl Y2JarProvider {
    pub fn new() -> Self {
        let lookup_client = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(BROWSER_UA)
            .build()
            .unwrap_or_else(|_| Client::new());

        let probe_client = Client::builder()
            .timeout(Duration::from_secs(15))
            .user_agent(BROWSER_UA)
            .build()
            .unwrap_or_else(|_| Client::new());

        Self {
            lookup_client,
            probe_client,
        }
    }

    pub async fn get_track(
        &self,
        track_id: &str,
        security: &SecurityValidator,
    ) -> Result<Option<TrackMetadata>, ProviderError> {
        let video_id = track_id.strip_prefix("yt_").unwrap_or(track_id);
        let escaped_id: String = url::form_urlencoded::byte_serialize(video_id.as_bytes()).collect();
        let started = Instant::now();

        let page_url = format!("{}/?id={}", Y2JAR_PAGE_BASE, escaped_id);
        let page_resp = self
            .lookup_client
            .get(&page_url)
            .header("Origin", Y2JAR_PAGE_BASE)
            .header("Referer", format!("{}/", Y2JAR_PAGE_BASE))
            .send()
            .await
            .map_err(|e| ProviderError::Network {
                provider: "y2jar".to_string(),
                message: format!("token-page request failed ({}ms): {}", started.elapsed().as_millis(), e),
            })?;

        if !page_resp.status().is_success() {
            warn!(
                "Y2Jar token-page returned HTTP {} for '{}' in {}ms",
                page_resp.status(),
                video_id,
                started.elapsed().as_millis()
            );
            return Ok(None);
        }

        let html = page_resp
            .text()
            .await
            .map_err(|e| ProviderError::Extraction(format!("y2jar page read error: {}", e)))?;

        let Some(cfg) = parse_y2j_config(&html) else {
            warn!("Y2Jar config object not found for '{}'", video_id);
            return Ok(None);
        };

        if cfg.tk.is_empty() {
            warn!("Y2Jar empty token for '{}'", video_id);
            return Ok(None);
        }

        // Concurrently run cached MP3 (128, 320) and direct resolver (/scr/)
        let mut set: JoinSet<Option<(String, String)>> = JoinSet::new();

        for quality in ["128", "320"] {
            let client = self.lookup_client.clone();
            let probe = self.probe_client.clone();
            let mau = cfg.mau.clone();
            let tk = cfg.tk.clone();
            let eid = escaped_id.clone();
            let sec_hosts = security.clone();
            set.spawn(async move {
                let endpoint = format!("{}/c/mp3/{}", mau.trim_end_matches('/'), eid);
                let resp = client
                    .post(&endpoint)
                    .header("Content-Type", "application/json")
                    .header("X-Token", &tk)
                    .header("Origin", Y2JAR_PAGE_BASE)
                    .header("Referer", format!("{}/", Y2JAR_PAGE_BASE))
                    .json(&json!({ "quality": quality }))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let json: Value = resp.json().await.ok()?;
                let media_url = json.get("url").and_then(|u| u.as_str())?.to_string();
                if media_url.is_empty() || sec_hosts.validate_url(&media_url).is_err() {
                    return None;
                }
                if probe_media_url(&probe, "y2jar", &media_url).await {
                    Some((media_url, "mp3".to_string()))
                } else {
                    None
                }
            });
        }

        {
            let client = self.lookup_client.clone();
            let probe = self.probe_client.clone();
            let mau = cfg.mau.clone();
            let tk = cfg.tk.clone();
            let eid = escaped_id.clone();
            let sec_hosts = security.clone();
            set.spawn(async move {
                let escaped_tk: String = url::form_urlencoded::byte_serialize(tk.as_bytes()).collect();
                let endpoint = format!("{}/scr/{}?s=1&sig={}", mau.trim_end_matches('/'), eid, escaped_tk);
                let resp = client
                    .get(&endpoint)
                    .header("Origin", Y2JAR_PAGE_BASE)
                    .header("Referer", format!("{}/", Y2JAR_PAGE_BASE))
                    .send()
                    .await
                    .ok()?;
                if !resp.status().is_success() {
                    return None;
                }
                let json: Value = resp.json().await.ok()?;
                let media_url = json.get("url").and_then(|u| u.as_str())?.to_string();
                if media_url.is_empty() || sec_hosts.validate_url(&media_url).is_err() {
                    return None;
                }
                if probe_media_url(&probe, "y2jar", &media_url).await {
                    Some((media_url, "mp3".to_string()))
                } else {
                    None
                }
            });
        }

        let mut winner: Option<(String, String)> = None;
        while let Some(res) = set.join_next().await {
            if let Ok(Some(found)) = res {
                winner = Some(found);
                set.abort_all();
                break;
            }
        }

        // Direct CDN fallback: {cau}/str/{id}/audio.mp4?sig={tk}
        if winner.is_none() {
            let escaped_tk: String = url::form_urlencoded::byte_serialize(cfg.tk.as_bytes()).collect();
            let cdn_url = format!(
                "{}/str/{}/audio.mp4?sig={}",
                cfg.cau.trim_end_matches('/'),
                escaped_id,
                escaped_tk
            );
            if security.validate_url(&cdn_url).is_ok()
                && probe_media_url(&self.probe_client, "y2jar", &cdn_url).await
            {
                winner = Some((cdn_url, "mp4".to_string()));
            }
        }

        let Some((source_url, audio_format)) = winner else {
            debug!("Y2Jar all endpoints failed for '{}' in {}ms", video_id, started.elapsed().as_millis());
            return Ok(None);
        };

        info!(
            "Y2Jar resolved & verified '{}' ({}) in {}ms",
            video_id,
            audio_format,
            started.elapsed().as_millis()
        );

        Ok(Some(TrackMetadata {
            provider: "y2jar".to_string(),
            provider_song_id: video_id.to_string(),
            track_id: format!("yt_{}", video_id),
            title: format!("Track {}", video_id),
            artist: "YouTube".to_string(),
            album: None,
            duration: 0,
            language: None,
            thumbnail: None,
            source_url,
            audio_format,
        }))
    }
}

fn parse_y2j_config(html: &str) -> Option<Y2JarPageConfig> {
    let re = Regex::new(r"var\s+y2j\s*=\s*(\{[^;]+\})").ok()?;
    let caps = re.captures(html)?;
    let json_str = caps.get(1)?.as_str();
    let val: Value = serde_json::from_str(json_str).ok()?;

    let tk = val.get("tk").and_then(|v| v.as_str()).unwrap_or("").to_string();
    let mau = decode_base_url(val.get("mau").and_then(|v| v.as_str()), FALLBACK_MAU);
    let cau = decode_base_url(val.get("cau").and_then(|v| v.as_str()), FALLBACK_CAU);

    for base in [&mau, &cau] {
        let url = url::Url::parse(base).ok()?;
        let host = url.host_str()?;
        if url.scheme() != "https" || !(host == "y2jar.cc" || host.ends_with(".y2jar.cc")) {
            return None;
        }
    }
    Some(Y2JarPageConfig { tk, mau, cau })
}

fn decode_base_url(raw: Option<&str>, fallback: &str) -> String {
    let Some(s) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback.to_string();
    };
    if s.starts_with("http://") || s.starts_with("https://") {
        return s.to_string();
    }
    if let Ok(bytes) = BASE64.decode(s) {
        if let Ok(decoded) = String::from_utf8(bytes) {
            let trimmed = decoded.trim();
            if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
                return trimmed.to_string();
            }
        }
    }
    fallback.to_string()
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    #[test]
    fn parses_config_and_restricts_token_destinations() {
        let cfg = parse_y2j_config(r#"var y2j = {"tk":"abc","mau":"https://mapi.y2jar.cc"};"#).unwrap();
        assert_eq!(cfg.tk, "abc");
        assert_eq!(cfg.cau, FALLBACK_CAU);
        assert!(parse_y2j_config(r#"var y2j = {"tk":"abc","mau":"https://y2jar.cc.example.org"};"#).is_none());
    }
}
