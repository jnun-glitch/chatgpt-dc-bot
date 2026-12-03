mod commands;
mod config;
mod db;
mod moderation;
mod twitch;
mod youtube;

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use anyhow::{Context as _, Result};
use futures_util::stream::{self, StreamExt as _};
use poise::serenity_prelude as serenity;
use sqlx::SqlitePool;
use tracing_subscriber::EnvFilter;

use crate::{config::Config, youtube::YoutubeClient};

#[derive(Clone)]
pub struct Data {
    db: SqlitePool,
    youtube: YoutubeClient,
    twitch: twitch::TwitchClient,
    poll_interval_seconds: u64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let _ = dotenvy::dotenv();
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let config = Config::from_env()?;
    let pool = db::connect(&config.database_path)
        .await
        .context("Could not initialize SQLite database")?;
    let youtube = YoutubeClient::new(config.youtube_api_key.clone())?;
    let twitch = twitch::TwitchClient::new(
        config.twitch_client_id.clone(),
        config.twitch_client_secret.clone(),
    )?;
    let data = Data {
        db: pool,
        youtube,
        twitch,
        poll_interval_seconds: config.poll_interval_seconds,
    };
    let token = config.discord_token;
    let dev_guild_id = config.dev_guild_id;

    let framework = poise::Framework::builder()
        .options(poise::FrameworkOptions {
            commands: vec![
                commands::ping(),
                commands::help(),
                commands::youtube(),
                commands::twitch(),
                commands::notify(),
                moderation::kick(),
                moderation::ban(),
                moderation::unban(),
            ],
            on_error: |error| {
                Box::pin(async move {
                    if let Err(report_error) = poise::builtins::on_error(error).await {
                        tracing::error!(error = %report_error, "Could not report command error");
                    }
                })
            },
            ..Default::default()
        })
        .setup(move |ctx, ready, framework| {
            let data = data.clone();
            Box::pin(async move {
                let application_commands =
                    poise::builtins::create_application_commands(&framework.options().commands);
                if let Some(guild_id) = dev_guild_id {
                    serenity::GuildId::new(guild_id)
                        .set_commands(ctx, application_commands)
                        .await
                        .context("Could not register test-server commands")?;
                } else {
                    serenity::Command::set_global_commands(ctx, application_commands)
                        .await
                        .context("Could not register global commands")?;
                }

                tracing::info!(bot = %ready.user.name, "Rust bot connected");
                let poll_data = data.clone();
                let http = ctx.http.clone();
                tokio::spawn(async move {
                    let mut interval =
                        tokio::time::interval(Duration::from_secs(poll_data.poll_interval_seconds));
                    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
                    loop {
                        interval.tick().await;
                        if let Err(error) = poll_once(http.clone(), poll_data.clone()).await {
                            tracing::error!(error = %error, "YouTube alert poll failed");
                        }
                    }
                });
                Ok(data)
            })
        })
        .build();

    let mut client =
        serenity::ClientBuilder::new(token, serenity::GatewayIntents::non_privileged())
            .framework(framework)
            .await
            .context("Could not create Discord client")?;
    client.start().await.context("Discord connection stopped")?;
    Ok(())
}

async fn poll_once(http: Arc<serenity::Http>, data: Data) -> Result<()> {
    let subscriptions = db::enabled_subscriptions(&data.db).await?;
    let mut grouped = BTreeMap::<String, Vec<db::Subscription>>::new();
    for subscription in subscriptions {
        grouped
            .entry(subscription.youtube_channel_id.clone())
            .or_default()
            .push(subscription);
    }

    {
        let mut pending = stream::iter(grouped)
            .map(|(channel_id, subscriptions)| {
                let data = data.clone();
                let http = http.clone();
                async move { poll_channel(http, data, channel_id, subscriptions).await }
            })
            .buffer_unordered(5);
        while let Some(result) = pending.next().await {
            if let Err(error) = result {
                tracing::warn!(error = %error, "A YouTube alert channel could not be polled");
            }
        }
    }
    if data.twitch.is_configured()
        && let Err(error) = poll_twitch_once(http, data).await
    {
        tracing::error!(error = %error, "Twitch alert poll failed");
    }
    Ok(())
}

async fn poll_twitch_once(http: Arc<serenity::Http>, data: Data) -> Result<()> {
    let subscriptions = db::enabled_twitch_subscriptions(&data.db).await?;
    let mut grouped = BTreeMap::<String, Vec<db::TwitchSubscription>>::new();
    for subscription in subscriptions {
        grouped
            .entry(subscription.twitch_login.clone())
            .or_default()
            .push(subscription);
    }

    let mut pending = stream::iter(grouped)
        .map(|(login, subscriptions)| {
            let data = data.clone();
            let http = http.clone();
            async move { poll_twitch_channel(http, data, login, subscriptions).await }
        })
        .buffer_unordered(5);
    while let Some(result) = pending.next().await {
        if let Err(error) = result {
            tracing::warn!(error = %error, "A Twitch alert channel could not be polled");
        }
    }
    Ok(())
}

async fn poll_twitch_channel(
    http: Arc<serenity::Http>,
    data: Data,
    login: String,
    subscriptions: Vec<db::TwitchSubscription>,
) -> Result<()> {
    let stream = data.twitch.stream(&login).await?;
    let Some(stream) = stream else {
        for subscription in subscriptions {
            if subscription.last_stream_id.is_some() {
                db::update_twitch_marker(&data.db, subscription.id, None).await?;
            }
        }
        return Ok(());
    };

    for subscription in subscriptions {
        if !twitch::should_notify(subscription.last_stream_id.as_deref(), &stream.id) {
            continue;
        }
        let channel_id: u64 = subscription
            .channel_id
            .parse()
            .context("Stored Discord channel ID is invalid")?;
        let message = serenity::CreateMessage::new().embed(twitch::make_embed(&stream, &login));
        match serenity::ChannelId::new(channel_id)
            .send_message(http.as_ref(), message)
            .await
        {
            Ok(_) => {
                db::update_twitch_marker(&data.db, subscription.id, Some(&stream.id)).await?;
            }
            Err(error) => {
                tracing::warn!(
                    subscription_id = subscription.id,
                    error = %error,
                    "Twitch alert could not be sent; its stream marker was not advanced"
                );
            }
        }
    }
    Ok(())
}

async fn poll_channel(
    http: Arc<serenity::Http>,
    data: Data,
    youtube_channel_id: String,
    subscriptions: Vec<db::Subscription>,
) -> Result<()> {
    let videos = data.youtube.feed(&youtube_channel_id).await?;
    for subscription in subscriptions {
        let Some(last_seen) = subscription.last_video_id.as_deref() else {
            if let Some(latest) = youtube::latest_video_id(&videos) {
                db::initialize_marker_if_empty(&data.db, subscription.id, latest).await?;
            }
            continue;
        };

        for video in youtube::unseen_videos(&videos, last_seen) {
            let channel_id: u64 = subscription
                .channel_id
                .parse()
                .context("Stored Discord channel ID is invalid")?;
            let embed = serenity::CreateEmbed::new()
                .title(video.title.chars().take(250).collect::<String>())
                .url(format!("https://www.youtube.com/watch?v={}", video.id))
                .description("Ein neuer Upload wurde veröffentlicht.")
                .image(format!("https://i.ytimg.com/vi/{}/hqdefault.jpg", video.id));
            let message = serenity::CreateMessage::new().embed(embed);
            match serenity::ChannelId::new(channel_id)
                .send_message(http.as_ref(), message)
                .await
            {
                Ok(_) => {
                    db::update_marker(&data.db, subscription.id, &video.id).await?;
                }
                Err(error) => {
                    tracing::warn!(
                        subscription_id = subscription.id,
                        error = %error,
                        "YouTube alert could not be sent; its cursor was not advanced"
                    );
                    break;
                }
            }
        }
    }
    Ok(())
}
