use crate::models::TrackMetadata;

pub struct Recording {
    lyrics: &'static [&'static str],
    pub title: &'static str,
    pub artist: &'static str,
    pub id: &'static str,
    uploads: &'static [&'static str],
    duration: u64,
}

// Only pair recordings checked against the artist's release. Do not infer
// equivalence from similar lyrics, which can also match covers and remixes.
const RECORDINGS: &[Recording] = &[Recording {
    lyrics: &[
        "kabhi aisa bhi ho",
        "kabhi aisa bhi ho rubaru tum baitho",
        "kabhi aisa bhi ho ru ba ru tum baitho",
        "kabhi aisa bhi ho rubaru",
    ],
    title: "O Sahib OST - Complete Soundtrack of Abdullahpur Ka Devdas",
    artist: "Adnan Dhool",
    id: "dZ9jCtcC9NI",
    uploads: &["048Siwpv5ok"],
    duration: 238,
}];

fn words(text: &str) -> String {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty())
        .map(str::to_lowercase)
        .collect::<Vec<_>>()
        .join(" ")
}

pub fn lyric(query: &str) -> Option<&'static Recording> {
    let phrase = words(query);
    RECORDINGS
        .iter()
        .find(|song| song.lyrics.contains(&phrase.as_str()))
}

pub fn alternate(track: &str) -> Option<String> {
    let video = track.strip_prefix("yt_").unwrap_or(track);
    RECORDINGS
        .iter()
        .find(|song| song.uploads.contains(&video))
        .map(|song| format!("yt_{}", song.id))
}

impl Recording {
    pub fn track(&self) -> TrackMetadata {
        TrackMetadata {
            provider: "youtube".into(),
            provider_song_id: self.id.into(),
            track_id: format!("yt_{}", self.id),
            title: self.title.into(),
            artist: self.artist.into(),
            duration: self.duration,
            album: None,
            language: None,
            thumbnail: Some(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", self.id)),
            source_url: String::new(),
            audio_format: "mp3".into(),
        }
    }
}

pub fn relevance(query: &str, track: &TrackMetadata) -> usize {
    let q = words(query);
    let title = words(&track.title);
    let all = format!("{} {}", title, words(&track.artist));
    if q.is_empty() {
        return 0;
    }
    if q == title {
        return 120;
    }
    if format!(" {title} ").contains(&format!(" {q} ")) {
        return 110;
    }
    let mut hits = 0;
    let mut count = 0;
    for token in q.split_whitespace() {
        count += 1;
        if all.split_whitespace().any(|t| t == token) {
            hits += 1;
        }
    }
    hits * 100 / count
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_verified_pairs_are_substituted() {
        let target = lyric("Kabhi   Aisa Bhi Ho!").unwrap().track();
        assert_eq!(alternate("yt_048Siwpv5ok"), Some(target.track_id.clone()));
        assert_eq!(alternate(&target.track_id), None);
        assert_eq!(alternate("yt_other"), None);
        assert!(lyric("kabhi aisa bhi ho remix").is_none());
    }

    #[test]
    fn whole_words_beat_partial_lyrics() {
        let mut song = RECORDINGS[0].track();
        song.title = "Kabhi Kabhi Aisa Bhi Hota Hai".into();
        assert_eq!(relevance("kabhi aisa bhi ho", &song), 75);
        song.title = "Kabhi Aisa Bhi Ho Rubaru Tum Baitho".into();
        assert_eq!(relevance("kabhi aisa bhi ho", &song), 110);
    }
}
