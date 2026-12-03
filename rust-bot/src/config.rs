use std::{env, path::PathBuf};

use anyhow::{Context as _, Result, bail};

#[derive(Clone)]
pub struct Config {
    pub discord_token: String,
    pub youtube_api_key: Option<String>,
    pub twitch_client_id: Option<String>,
    pub twitch_client_secret: Option<String>,
    pub database_path: PathBuf,
    pub poll_interval_seconds: u64,
    pub dev_guild_id: Option<u64>,
}

impl Config {
    pub fn from_env() -> Result<Self> {
        let discord_token = env::var("DISCORD_TOKEN")
            .context("DISCORD_TOKEN is missing")?
            .trim()
            .to_owned();
        if discord_token.is_empty() {
            bail!("DISCORD_TOKEN must not be empty");
        }

        let youtube_api_key = env::var("YOUTUBE_API_KEY")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());

        let twitch_client_id = env::var("TWITCH_CLIENT_ID")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        let twitch_client_secret = env::var("TWITCH_CLIENT_SECRET")
            .ok()
            .map(|value| value.trim().to_owned())
            .filter(|value| !value.is_empty());
        if twitch_client_id.is_some() != twitch_client_secret.is_some() {
            bail!("TWITCH_CLIENT_ID and TWITCH_CLIENT_SECRET must be set together");
        }

        let database_path = env::var_os("DATABASE_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("data/bot.sqlite3"));

        let poll_interval_seconds = match env::var("YOUTUBE_POLL_INTERVAL_SECONDS") {
            Ok(value) => {
                let seconds: u64 = value
                    .parse()
                    .context("YOUTUBE_POLL_INTERVAL_SECONDS must be an integer")?;
                if !(30..=3600).contains(&seconds) {
                    bail!("YOUTUBE_POLL_INTERVAL_SECONDS must be between 30 and 3600");
                }
                seconds
            }
            Err(env::VarError::NotPresent) => 120,
            Err(error) => {
                return Err(error).context("Could not read YOUTUBE_POLL_INTERVAL_SECONDS");
            }
        };

        let dev_guild_id = match env::var("DEV_GUILD_ID") {
            Ok(value) if !value.trim().is_empty() => {
                let id: u64 = value
                    .trim()
                    .parse()
                    .context("DEV_GUILD_ID must be a Discord server ID")?;
                if id == 0 {
                    bail!("DEV_GUILD_ID must be a non-zero Discord server ID");
                }
                Some(id)
            }
            Ok(_) | Err(env::VarError::NotPresent) => None,
            Err(error) => return Err(error).context("Could not read DEV_GUILD_ID"),
        };

        Ok(Self {
            discord_token,
            youtube_api_key,
            twitch_client_id,
            twitch_client_secret,
            database_path,
            poll_interval_seconds,
            dev_guild_id,
        })
    }
}
