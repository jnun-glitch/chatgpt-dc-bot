use std::collections::HashSet;

use anyhow::{Context as _, Result, bail};
use futures_util::StreamExt as _;
use reqwest::{Client, Url};
use serde::Deserialize;

const MAX_RESPONSE_BYTES: usize = 1_048_576;

#[derive(Clone)]
pub struct YoutubeClient {
    http: Client,
    api_key: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct YoutubeChannel {
    pub id: String,
    pub handle: Option<String>,
    pub title: String,
    pub subscribers: Option<String>,
    pub videos: Option<String>,
    pub views: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Video {
    pub id: String,
    pub title: String,
    pub published: String,
}

#[derive(Deserialize)]
struct ChannelListResponse {
    #[serde(default)]
    items: Vec<ChannelItem>,
}

#[derive(Deserialize)]
struct ChannelItem {
    id: String,
    #[serde(default)]
    snippet: ChannelSnippet,
    #[serde(default)]
    statistics: ChannelStatistics,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelSnippet {
    #[serde(default)]
    title: String,
    #[serde(default)]
    custom_url: Option<String>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ChannelStatistics {
    #[serde(default)]
    subscriber_count: Option<String>,
    #[serde(default)]
    video_count: Option<String>,
    #[serde(default)]
    view_count: Option<String>,
}

impl YoutubeClient {
    pub fn new(api_key: Option<String>) -> Result<Self> {
        let http = Client::builder()
            .user_agent("community-bot-rs/0.1")
            .timeout(std::time::Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("Could not create HTTP client")?;
        Ok(Self { http, api_key })
    }

    pub async fn channel(&self, input: &str) -> Result<YoutubeChannel> {
        let normalized = normalize_channel_input(input)?;
        let key = self
            .api_key
            .as_deref()
            .context("YOUTUBE_API_KEY is required for channel statistics")?;

        let mut url = Url::parse("https://www.googleapis.com/youtube/v3/channels")?;
        {
            let mut query = url.query_pairs_mut();
            query
                .append_pair("part", "snippet,statistics")
                .append_pair("maxResults", "1")
                .append_pair("key", key);
            if normalized.starts_with("UC") {
                query.append_pair("id", &normalized);
            } else {
                query.append_pair("forHandle", &format!("@{normalized}"));
            }
        }

        let body = self.get_limited(url).await?;
        let response: ChannelListResponse =
            serde_json::from_slice(&body).context("YouTube returned invalid JSON")?;
        let item = response
            .items
            .into_iter()
            .next()
            .context("YouTube channel not found")?;
        Ok(YoutubeChannel {
            id: item.id,
            handle: item.snippet.custom_url,
            title: item.snippet.title,
            subscribers: item.statistics.subscriber_count,
            videos: item.statistics.video_count,
            views: item.statistics.view_count,
        })
    }

    pub async fn resolve_channel_id(&self, input: &str) -> Result<(String, Option<String>)> {
        let normalized = normalize_channel_input(input)?;
        if normalized.starts_with("UC") {
            return Ok((normalized, None));
        }
        let channel = self.channel(&normalized).await?;
        Ok((channel.id, channel.handle.or(Some(normalized))))
    }

    pub async fn feed(&self, channel_id: &str) -> Result<Vec<Video>> {
        if !is_channel_id(channel_id) {
            bail!("Invalid YouTube channel ID");
        }
        let mut url = Url::parse("https://www.youtube.com/feeds/videos.xml")?;
        url.query_pairs_mut().append_pair("channel_id", channel_id);
        let body = self.get_limited(url).await?;
        parse_feed(&body)
    }

    async fn get_limited(&self, url: Url) -> Result<Vec<u8>> {
        let response = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|_| anyhow::anyhow!("YouTube request failed"))?;
        if !response.status().is_success() {
            bail!("YouTube returned HTTP {}", response.status());
        }
        if response
            .content_length()
            .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
        {
            bail!("YouTube response exceeded the size limit");
        }

        let mut body = Vec::new();
        let mut stream = response.bytes_stream();
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| anyhow::anyhow!("Could not read YouTube response"))?;
            if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
                bail!("YouTube response exceeded the size limit");
            }
            body.extend_from_slice(&chunk);
        }
        Ok(body)
    }
}

pub fn normalize_channel_input(input: &str) -> Result<String> {
    let value = input.trim();
    if value.is_empty() || value.len() > 512 {
        bail!("Enter a YouTube channel handle or channel URL");
    }
    if is_channel_id(value) {
        return Ok(value.to_owned());
    }
    if let Some(handle) = value.strip_prefix('@') {
        if is_handle(handle) {
            return Ok(handle.to_owned());
        }
        bail!("Invalid YouTube handle");
    }

    let has_scheme = value.starts_with("https://") || value.starts_with("http://");
    let candidate = if has_scheme {
        value.to_owned()
    } else {
        format!("https://{value}")
    };
    let url = Url::parse(&candidate).context("Invalid YouTube channel URL")?;
    let host = url.host_str().unwrap_or_default().to_ascii_lowercase();
    if !matches!(
        host.as_str(),
        "youtube.com" | "www.youtube.com" | "m.youtube.com"
    ) || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
    {
        bail!("Use a youtube.com channel URL, not a video or unrelated link");
    }

    let parts: Vec<_> = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|part| !part.is_empty())
        .collect();
    let first = parts.first().context("No channel was found in the URL")?;
    if *first == "channel" {
        let id = parts.get(1).context("Channel ID is missing from the URL")?;
        if is_channel_id(id) {
            return Ok((*id).to_owned());
        }
        bail!("Invalid YouTube channel ID");
    }
    if let Some(handle) = first.strip_prefix('@') {
        if is_handle(handle) {
            return Ok(handle.to_owned());
        }
    }
    bail!("Use a YouTube channel handle or /channel/UC... URL");
}

fn is_channel_id(value: &str) -> bool {
    value.len() >= 22
        && value.len() <= 64
        && value.starts_with("UC")
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

fn is_handle(value: &str) -> bool {
    (1..=100).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'_' | b'-'))
}

fn parse_feed(body: &[u8]) -> Result<Vec<Video>> {
    let xml = std::str::from_utf8(body).context("YouTube feed was not valid UTF-8")?;
    let document = roxmltree::Document::parse(xml).context("YouTube feed was malformed")?;
    let mut videos = Vec::new();
    let mut seen = HashSet::new();

    for entry in document
        .descendants()
        .filter(|node| node.tag_name().name() == "entry")
    {
        let child_text = |name: &str| {
            entry
                .children()
                .find(|node| node.is_element() && node.tag_name().name() == name)
                .and_then(|node| node.text())
                .unwrap_or_default()
                .trim()
        };
        let id = child_text("videoId");
        if !is_video_id(id) || !seen.insert(id.to_owned()) {
            continue;
        }
        videos.push(Video {
            id: id.to_owned(),
            title: child_text("title").chars().take(500).collect(),
            published: child_text("published").to_owned(),
        });
    }
    videos.sort_by(|left, right| {
        left.published
            .cmp(&right.published)
            .then_with(|| left.id.cmp(&right.id))
    });
    Ok(videos)
}

fn is_video_id(value: &str) -> bool {
    (6..=20).contains(&value.len())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
}

pub fn latest_video_id(videos: &[Video]) -> Option<&str> {
    videos.last().map(|video| video.id.as_str())
}

pub fn unseen_videos(videos: &[Video], last_seen: &str) -> Vec<Video> {
    let Some(index) = videos.iter().position(|video| video.id == last_seen) else {
        return videos
            .iter()
            .rev()
            .take(15)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
    };
    videos.iter().skip(index + 1).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHANNEL_ID: &str = "UC1234567890123456789012";

    #[test]
    fn normalizes_handles_and_channel_tabs() {
        assert_eq!(
            normalize_channel_input("@CreatorName").unwrap(),
            "CreatorName"
        );
        assert_eq!(
            normalize_channel_input("https://www.youtube.com/@CreatorName/streams").unwrap(),
            "CreatorName"
        );
        assert_eq!(
            normalize_channel_input(&format!("youtube.com/channel/{CHANNEL_ID}/videos")).unwrap(),
            CHANNEL_ID
        );
    }

    #[test]
    fn rejects_video_urls_and_lookalike_hosts() {
        assert!(normalize_channel_input("https://youtube.com/watch?v=abc12345678").is_err());
        assert!(normalize_channel_input("https://youtube.com.evil.example/@creator").is_err());
        assert!(normalize_channel_input("https://youtu.be/abc12345678").is_err());
    }

    #[test]
    fn parses_namespaced_atom_feed_and_sorts_oldest_first() {
        let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
            <feed xmlns="http://www.w3.org/2005/Atom" xmlns:yt="http://www.youtube.com/xml/schemas/yt">
              <entry><yt:videoId>new_video12</yt:videoId><title>New &amp; nice</title><published>2026-02-02T00:00:00Z</published></entry>
              <entry><yt:videoId>old_video12</yt:videoId><title>Old</title><published>2026-02-01T00:00:00Z</published></entry>
            </feed>"#;
        let videos = parse_feed(xml).unwrap();
        assert_eq!(videos.len(), 2);
        assert_eq!(videos[0].id, "old_video12");
        assert_eq!(videos[1].title, "New & nice");
    }

    #[test]
    fn unseen_videos_are_chronological_and_exclude_the_marker() {
        let videos = vec![
            Video {
                id: "old_video12".into(),
                title: "Old".into(),
                published: "1".into(),
            },
            Video {
                id: "middle_vid12".into(),
                title: "Middle".into(),
                published: "2".into(),
            },
            Video {
                id: "new_video12".into(),
                title: "New".into(),
                published: "3".into(),
            },
        ];
        let unseen = unseen_videos(&videos, "old_video12");
        assert_eq!(
            unseen
                .iter()
                .map(|video| video.id.as_str())
                .collect::<Vec<_>>(),
            vec!["middle_vid12", "new_video12"]
        );
    }
}

