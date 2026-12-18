pub mod jiosaavn;
pub(crate) mod recordings;
pub mod spotify;
pub mod y2jar;
pub mod youtube;
pub mod ytdlp;
pub mod ytultra;

use reqwest::Client;
use std::sync::Arc;
use std::time::Duration;
use tokio::task::JoinSet;
use tracing::{debug, info, warn};

use crate::config::ProviderConfig;
use crate::error::ProviderError;
use crate::models::TrackMetadata;
use crate::security::SecurityValidator;
use jiosaavn::JioSaavnProvider;
use spotify::SpotifyProvider;
use y2jar::Y2JarProvider;
use youtube::YouTubeProvider;
use ytdlp::YtDlpProvider;
use ytultra::YtUltraProvider;

const SHARED_RACE_WAIT_SECS: u64 = 15;

/// Validate a candidate media URL by checking HTTP 200/206, non-text/HTML/JSON
/// Content-Type, and reading a small initial chunk before accepting a race winner.
/// Never logs signed query strings.
pub async fn probe_media_url(client: &Client, provider: &str, media_url: &str) -> bool {
    let resp = match client
        .get(media_url)
        .header("Accept", "*/*")
        .send()
        .await
    {
        Ok(r) => r,
        Err(e) => {
            debug!("{} media probe request error: {}", provider, e.without_url());
            return false;
        }
    };

    let status = resp.status();
    if status != reqwest::StatusCode::OK && status != reqwest::StatusCode::PARTIAL_CONTENT {
        debug!("{} media probe rejected HTTP {}", provider, status);
        return false;
    }

    if let Some(ct) = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()) {
        let lower = ct.to_ascii_lowercase();
        if lower.starts_with("text/")
            || lower.contains("html")
            || lower.contains("json")
            || lower.contains("xml")
        {
            debug!("{} media probe rejected Content-Type '{}'", provider, ct);
            return false;
        }
    }

    let mut resp = resp;
    match resp.chunk().await {
        Ok(Some(chunk)) if !chunk.is_empty() => {
            let trimmed = chunk.iter().copied().skip_while(|b| b.is_ascii_whitespace()).take(16).collect::<Vec<u8>>();
            if matches!(trimmed.first(), None | Some(b'<' | b'{' | b'[')) {
                debug!("{} media probe rejected HTML/JSON payload bytes", provider);
                return false;
            }
            true
        }
        _ => {
            debug!("{} media probe received empty first chunk", provider);
            false
        }
    }
}

#[derive(Clone)]
pub struct ProviderManager {
    jiosaavn: Arc<JioSaavnProvider>,
    youtube: Arc<YouTubeProvider>,
    spotify: Arc<SpotifyProvider>,
    ytultra: Arc<YtUltraProvider>,
    y2jar: Arc<Y2JarProvider>,
    ytdlp: Arc<YtDlpProvider>,
    security: Arc<SecurityValidator>,
    provider_order: Vec<String>,
    searches: moka::future::Cache<(String, usize), Vec<TrackMetadata>>,
}

impl ProviderManager {
    pub fn new(config: &ProviderConfig) -> Self {
        let jiosaavn = Arc::new(JioSaavnProvider::new(
            config.jiosaavn_base_url.clone(),
            config.jiosaavn_timeout_secs,
            config.match_threshold,
        ));

        let youtube = Arc::new(YouTubeProvider::new(config.jiosaavn_timeout_secs));
        let spotify = Arc::new(SpotifyProvider::new(config.jiosaavn_timeout_secs));
        let ytultra = Arc::new(YtUltraProvider::new());
        let y2jar = Arc::new(Y2JarProvider::new());

        let ytdlp = Arc::new(YtDlpProvider::new(
            config.ytdlp_executable.clone(),
            config.ytdlp_timeout_secs,
            config.max_concurrency,
        ));

        let security = Arc::new(SecurityValidator::new(config.allowed_media_hosts.clone()));

        Self {
            jiosaavn,
            youtube,
            spotify,
            ytultra,
            y2jar,
            ytdlp,
            security,
            provider_order: config.provider_order.clone(),
            searches: moka::future::Cache::builder()
                .max_capacity(1024)
                .time_to_live(Duration::from_secs(180))
                .build(),
        }
    }

    pub fn jiosaavn(&self) -> &Arc<JioSaavnProvider> {
        &self.jiosaavn
    }

    pub fn ytdlp(&self) -> &Arc<YtDlpProvider> {
        &self.ytdlp
    }

    pub fn security(&self) -> &Arc<SecurityValidator> {
        &self.security
    }

    /// Search across eligible providers (JioSaavn primary, YouTube InnerTube fallback).
    pub async fn search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<TrackMetadata>, ProviderError> {
        let normalized = query.split_whitespace().collect::<Vec<_>>().join(" ");
        let alias = recordings::lyric(&normalized);
        if let Some(song) = alias {
            if limit == 1 {
                return Ok(vec![song.track()]);
            }
        }
        let key = (normalized.to_lowercase(), limit);
        let tracks = self.searches.optionally_get_with(key, async {
            let mut tracks = search_with_fallback(
                self.jiosaavn.search(&normalized, limit),
                self.youtube.search(&normalized, limit.max(5)),
                limit,
                |track| recordings::relevance(&normalized, track),
            ).await;
            if let Some(song) = alias {
                let official = song.track();
                tracks.retain(|t| t.track_id != official.track_id && recordings::relevance(&normalized, t) >= 100);
                tracks.insert(0, official);
                tracks.truncate(limit);
            }
            (!tracks.is_empty()).then_some(tracks)
        }).await;
        Ok(tracks.unwrap_or_default())
    }

    /// Tier 3 parallel provider race: concurrently run YTUltra, Y2Jar, and YouTube InnerTube.
    /// First provider with validated media headers + first chunk wins; losing workers are aborted.
    pub(crate) async fn retry_video(&self, track_id: &str, failed_url: &str) -> Option<TrackMetadata> {
        let id = track_id.strip_prefix("yt_").unwrap_or(track_id);
        if id.len() != 11 || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            || !self.provider_order.iter().any(|p| p == "race") {
            return None;
        }
        tokio::time::timeout(Duration::from_secs(5),
            self.race_youtube_providers(track_id, Some(failed_url))).await.ok().flatten()
    }

    async fn race_youtube_providers(&self, track_id: &str, failed_url: Option<&str>) -> Option<TrackMetadata> {
        let mut set: JoinSet<Option<TrackMetadata>> = JoinSet::new();

        {
            let ytultra = self.ytultra.clone();
            let sec = (*self.security).clone();
            let tid = track_id.to_string();
            set.spawn(async move {
                ytultra.get_track(&tid, &sec).await.ok().flatten()
            });
        }

        {
            let y2jar = self.y2jar.clone();
            let sec = (*self.security).clone();
            let tid = track_id.to_string();
            set.spawn(async move {
                y2jar.get_track(&tid, &sec).await.ok().flatten()
            });
        }

        {
            let youtube = self.youtube.clone();
            let sec = (*self.security).clone();
            let tid = track_id.to_string();
            set.spawn(async move {
                let track = youtube.get_track(&tid).await.ok().flatten()?;
                if track.source_url.is_empty() || sec.validate_url(&track.source_url).is_err() {
                    return None;
                }
                let probe = Client::new();
                if !probe_media_url(&probe, "youtube", &track.source_url).await {
                    return None;
                }
                Some(track)
            });
        }

        let race_future = async {
            while let Some(res) = set.join_next().await {
                if let Ok(Some(track)) = res {
                    if failed_url == Some(track.source_url.as_str()) {
                        continue;
                    }
                    set.abort_all();
                    return Some(track);
                }
            }
            None
        };

        match tokio::time::timeout(Duration::from_secs(SHARED_RACE_WAIT_SECS), race_future).await {
            Ok(Some(winner)) => {
                info!(
                    "Parallel provider race won by '{}' for '{}'",
                    winner.provider, track_id
                );
                Some(winner)
            }
            Ok(None) => {
                info!("Parallel provider race exhausted with no winner for '{}'", track_id);
                None
            }
            Err(_) => {
                warn!("Parallel provider race timed out after {}s for '{}'", SHARED_RACE_WAIT_SECS, track_id);
                set.abort_all();
                None
            }
        }
    }

    /// Resolve track metadata and authorized audio stream URL using fallback orchestration.
    pub async fn resolve(&self, track_id: &str) -> Result<TrackMetadata, ProviderError> {
        let mut errors = Vec::new();

        for provider_name in &self.provider_order {
            match provider_name.as_str() {
                "jiosaavn" => {
                    info!(
                        "Attempting resolution with provider 'jiosaavn' for '{}'...",
                        track_id
                    );
                    match self.jiosaavn.get_track(track_id).await {
                        Ok(Some(track)) => {
                            if let Err(sec_err) = self.security.validate_url(&track.source_url) {
                                warn!(
                                    "JioSaavn resolved URL rejected by security validator: {}",
                                    sec_err
                                );
                                errors.push(format!("jiosaavn security rejection: {}", sec_err));
                            } else {
                                info!(
                                    "Successfully resolved track '{}' via JioSaavn ('{}' by '{}')",
                                    track_id, track.title, track.artist
                                );
                                return Ok(track);
                            }
                        }
                        Ok(None) => {
                            info!("JioSaavn returned no confident match for '{}'. Triggering fallback.", track_id);
                            errors.push("jiosaavn: no confident match found".to_string());
                        }
                        Err(e) => {
                            warn!(
                                "JioSaavn resolution error for '{}': {}. Triggering fallback.",
                                track_id, e
                            );
                            errors.push(format!("jiosaavn: {}", e));
                        }
                    }
                }
                "race" => {
                    info!("Starting Tier-3 parallel provider race (ytultra + y2jar + youtube) for '{}'...", track_id);
                    if let Some(track) = self.race_youtube_providers(track_id, None).await {
                        return Ok(track);
                    }
                    errors.push("race(ytultra,y2jar,youtube): no valid media stream".to_string());
                }
                "ytultra" => {
                    if let Ok(Some(track)) = self.ytultra.get_track(track_id, &self.security).await {
                        return Ok(track);
                    }
                    errors.push("ytultra: no valid media stream".to_string());
                }
                "y2jar" => {
                    if let Ok(Some(track)) = self.y2jar.get_track(track_id, &self.security).await {
                        return Ok(track);
                    }
                    errors.push("y2jar: no valid media stream".to_string());
                }
                "ytdlp" => {
                    info!(
                        "Attempting fallback resolution with provider 'ytdlp' for '{}'...",
                        track_id
                    );
                    match self.ytdlp.extract_info(track_id).await {
                        Ok(Some(track)) => {
                            if let Err(sec_err) = self.security.validate_url(&track.source_url) {
                                warn!(
                                    "yt-dlp resolved URL rejected by security validator: {}",
                                    sec_err
                                );
                                errors.push(format!("ytdlp security rejection: {}", sec_err));
                            } else {
                                info!(
                                    "Successfully resolved track '{}' via yt-dlp ('{}' by '{}')",
                                    track_id, track.title, track.artist
                                );
                                return Ok(track);
                            }
                        }
                        Ok(None) => {
                            info!("yt-dlp returned no result for '{}'.", track_id);
                            errors.push("ytdlp: media unavailable or private".to_string());
                        }
                        Err(e) => {
                            warn!("yt-dlp extraction error for '{}': {}", track_id, e);
                            errors.push(format!("ytdlp: {}", e));
                        }
                    }
                }
                other => {
                    warn!("Unknown provider '{}' in provider_order. Skipping.", other);
                }
            }
        }

        Err(ProviderError::AllProvidersFailed(errors))
    }
}

// Give the primary provider a head start. Dropping a losing future cancels
// the request, and a partial result never waits for a full provider timeout.
async fn search_with_fallback<T>(
    primary: impl std::future::Future<Output = Result<Vec<T>, ProviderError>>,
    fallback: impl std::future::Future<Output = Result<Vec<T>, ProviderError>>,
    limit: usize,
    score: impl Fn(&T) -> usize,
) -> Vec<T> {
    use tokio::time::{timeout_at, Instant};
    let deadline = Instant::now() + Duration::from_secs(5);
    tokio::pin!(primary, fallback);
    let (mut results, primary_first) = tokio::select! {
        biased;
        res = &mut primary => (res.unwrap_or_default(), true),
        res = async {
            tokio::time::sleep(Duration::from_millis(250)).await;
            (&mut fallback).await
        } => (res.unwrap_or_default(), false),
        _ = tokio::time::sleep_until(deadline) => return Vec::new(),
    };
    let weak = !results.iter().any(|t| score(t) >= 100);
    if results.len() < limit || weak {
        let until = if results.is_empty() {
            deadline
        } else {
            deadline.min(Instant::now() + Duration::from_millis(if weak { 1500 } else { 450 }))
        };
        let other = if primary_first {
            timeout_at(until, fallback).await
        } else {
            timeout_at(until, primary).await
        };
        if let Ok(Ok(mut extra)) = other {
            if !primary_first {
                std::mem::swap(&mut results, &mut extra);
            }
            results.extend(extra);
        }
    }
    results.sort_by_cached_key(|t| std::cmp::Reverse(score(t)));
    results.truncate(limit);
    results
}

#[cfg(test)]
mod search_tests {
    use super::*;
    #[tokio::test]
    async fn low_relevance_full_page_still_checks_fallback() {
        let hits = search_with_fallback(async { Ok(vec![75]) }, async { Ok(vec![110]) }, 1, |n| *n).await;
        assert_eq!(hits, vec![110]);
    }

    #[tokio::test]
    async fn full_primary_skips_fallback() {
        let hits = search_with_fallback(async { Ok(vec![1]) }, async { panic!("unnecessary fallback") }, 1, |_| 100).await;
        assert_eq!(hits, vec![1]);
    }

    #[tokio::test]
    async fn fills_missing_results_in_order() {
        let hits = search_with_fallback(async { Ok(vec![1]) }, async { Ok(vec![2,3]) }, 2, |_| 100).await;
        assert_eq!(hits, vec![1,2]);
    }

    #[tokio::test]
    async fn stalled_primary_does_not_block_fallback() {
        let hits = tokio::time::timeout(Duration::from_secs(2),
            search_with_fallback(std::future::pending(), async { Ok(vec![2]) }, 1, |_| 100)
        ).await.unwrap();
        assert_eq!(hits, vec![2]);
    }
}
