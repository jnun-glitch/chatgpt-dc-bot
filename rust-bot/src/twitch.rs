use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use reqwest::{Client, Response, Url};
use serde::Deserialize;
use tokio::sync::Mutex;

const MAX_RESPONSE_BYTES: usize = 1_048_576;

#[derive(Clone)]
pub struct TwitchClient {
    http: Client,
    client_id: Option<String>,
    client_secret: Option<String>,
    token: Arc<Mutex<Option<AppToken>>>,
}

struct AppToken {
    value: String,
    expires_at: Instant,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TwitchUser {
    pub display_name: String,
}

#[derive(Clone, Debug, Deserialize)]
pub struct TwitchStream {
    pub id: String,
    pub user_name: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub game_name: String,
    #[serde(default)]
    pub viewer_count: u64,
    #[serde(default)]
    pub thumbnail_url: String,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Deserialize)]
struct ListResponse<T> {
    data: Vec<T>,
}

impl TwitchClient {
    pub fn new(client_id: Option<String>, client_secret: Option<String>) -> Result<Self> {
        if client_id.is_some() != client_secret.is_some() {
            bail!("TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET must be set together");
        }
        let http = Client::builder()
            .user_agent("community-bot-rs/0.1")
            .timeout(Duration::from_secs(15))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .context("Could not create Twitch HTTP client")?;
        Ok(Self {
            http,
            client_id,
            client_secret,
            token: Arc::new(Mutex::new(None)),
        })
    }

    pub fn is_configured(&self) -> bool {
        self.client_id.is_some()
    }

    async fn app_token(&self) -> Result<String> {
        let client_id = self
            .client_id
            .as_deref()
            .context("Twitch commands need TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET")?;
        let client_secret = self
            .client_secret
            .as_deref()
            .context("Twitch commands need TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET")?;
        let mut cached = self.token.lock().await;
        if let Some(token) = cached.as_ref() {
            if token.expires_at > Instant::now() + Duration::from_secs(60) {
                return Ok(token.value.clone());
            }
        }

        let body = url::form_urlencoded::Serializer::new(String::new())
            .append_pair("client_id", client_id)
            .append_pair("client_secret", client_secret)
            .append_pair("grant_type", "client_credentials")
            .finish();
        let response = self
            .http
            .post("https://id.twitch.tv/oauth2/token")
            .header(
                reqwest::header::CONTENT_TYPE,
                "application/x-www-form-urlencoded",
            )
            .body(body)
            .send()
            .await?
            .error_for_status()
            .context("Twitch app-token request failed")?;
        let body = read_bounded(response).await?;
        let response: TokenResponse =
            serde_json::from_slice(&body).context("Twitch returned an invalid token response")?;
        if response.access_token.is_empty() || response.expires_in <= 60 {
            bail!("Twitch returned an unusable app token");
        }
        let value = response.access_token;
        *cached = Some(AppToken {
            value: value.clone(),
            expires_at: Instant::now() + Duration::from_secs(response.expires_in),
        });
        Ok(value)
    }

    async fn helix_get<T: for<'de> Deserialize<'de>>(&self, url: Url) -> Result<T> {
        let client_id = self
            .client_id
            .as_deref()
            .context("Twitch commands need TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET")?;
        let token = self.app_token().await?;
        let response = self
            .http
            .get(url)
            .header("Client-ID", client_id)
            .bearer_auth(token)
            .send()
            .await?
            .error_for_status()
            .context("Twitch API request failed")?;
        let body = read_bounded(response).await?;
        serde_json::from_slice(&body).context("Twitch returned invalid JSON")
    }

    pub async fn user(&self, input: &str) -> Result<TwitchUser> {
        let login = normalize_login(input)?;
        let mut url = Url::parse("https://api.twitch.tv/helix/users")?;
        url.query_pairs_mut().append_pair("login", &login);
        let response: ListResponse<TwitchUser> = self.helix_get(url).await?;
        response
            .data
            .into_iter()
            .next()
            .context("Twitch channel not found")
    }

    pub async fn stream(&self, login: &str) -> Result<Option<TwitchStream>> {
        let login = normalize_login(login)?;
        let mut url = Url::parse("https://api.twitch.tv/helix/streams")?;
        url.query_pairs_mut().append_pair("user_login", &login);
        let response: ListResponse<TwitchStream> = self.helix_get(url).await?;
        Ok(response.data.into_iter().next())
    }
}

async fn read_bounded(mut response: Response) -> Result<Vec<u8>> {
    if response
        .content_length()
        .is_some_and(|size| size > MAX_RESPONSE_BYTES as u64)
    {
        bail!("Twitch response exceeded the size limit");
    }
    let mut body = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            bail!("Twitch response exceeded the size limit");
        }
        body.extend_from_slice(&chunk);
    }
    Ok(body)
}

pub fn normalize_login(input: &str) -> Result<String> {
    let value = input.trim();
    if value.is_empty() {
        bail!("Enter a Twitch channel name or profile URL");
    }

    let login = if value.contains("://") || value.starts_with("twitch.tv/") {
        let candidate = if value.contains("://") {
            value.to_owned()
        } else {
            format!("https://{value}")
        };
        let url = Url::parse(&candidate).context("Invalid Twitch URL")?;
        if !matches!(url.scheme(), "http" | "https")
            || !matches!(url.host_str(), Some("twitch.tv" | "www.twitch.tv"))
            || !url.username().is_empty()
            || url.password().is_some()
            || url.port().is_some()
        {
            bail!("Use a twitch.tv channel URL");
        }
        let mut segments = url
            .path_segments()
            .context("Invalid Twitch channel URL")?
            .filter(|segment| !segment.is_empty());
        let login = segments
            .next()
            .context("Twitch channel is missing from URL")?;
        if segments.next().is_some() {
            bail!("Use a channel profile URL without extra path segments");
        }
        login.to_owned()
    } else {
        value.strip_prefix('@').unwrap_or(value).to_owned()
    };

    if login.is_empty()
        || login.len() > 25
        || !login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        bail!("Twitch channel names must be 1–25 letters, numbers, or underscores");
    }
    Ok(login.to_ascii_lowercase())
}

pub fn should_notify(previous_stream_id: Option<&str>, current_stream_id: &str) -> bool {
    !current_stream_id.is_empty() && previous_stream_id != Some(current_stream_id)
}

pub fn make_embed(stream: &TwitchStream, login: &str) -> serenity_embed::CreateEmbed {
    let url = format!("https://www.twitch.tv/{login}");
    let thumbnail = stream
        .thumbnail_url
        .replace("{width}", "640")
        .replace("{height}", "360");
    let embed = serenity_embed::CreateEmbed::new()
        .title("🔴 Twitch ist LIVE!")
        .url(url)
        .description(stream.title.chars().take(3500).collect::<String>())
        .field("🎮 Kategorie", truncate(&stream.game_name, 256), true)
        .field("👀 Zuschauer", stream.viewer_count.to_string(), true)
        .footer(serenity_embed::CreateEmbedFooter::new(
            stream.user_name.chars().take(200).collect::<String>(),
        ));
    if thumbnail.is_empty() {
        embed
    } else {
        embed.image(thumbnail)
    }
}

fn truncate(value: &str, limit: usize) -> String {
    if value.is_empty() {
        "Unbekannt".to_owned()
    } else {
        value.chars().take(limit).collect()
    }
}

mod serenity_embed {
    pub use poise::serenity_prelude::{CreateEmbed, CreateEmbedFooter};
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalizes_login_and_channel_urls() {
        assert_eq!(normalize_login("@Some_User").unwrap(), "some_user");
        assert_eq!(
            normalize_login("https://www.twitch.tv/Some_User").unwrap(),
            "some_user"
        );
    }

    #[test]
    fn rejects_lookalike_hosts_and_invalid_names() {
        assert!(normalize_login("https://twitch.tv.evil.example/user").is_err());
        assert!(normalize_login("https://youtube.com/user").is_err());
        assert!(normalize_login("name/extra").is_err());
        assert!(normalize_login("user name").is_err());
    }

    #[test]
    fn sends_only_for_a_new_live_stream() {
        assert!(should_notify(None, "stream-1"));
        assert!(!should_notify(Some("stream-1"), "stream-1"));
        assert!(should_notify(Some("stream-1"), "stream-2"));
    }
}
