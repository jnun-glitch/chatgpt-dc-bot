use crate::{Data, db, twitch, youtube::YoutubeChannel};
use anyhow::Result;
use poise::serenity_prelude as serenity;

pub type Error = anyhow::Error;
pub type Context<'a> = poise::Context<'a, Data, Error>;

/// Checks that the bot is responding and its slash commands are registered.
#[poise::command(slash_command)]
pub async fn ping(ctx: Context<'_>) -> Result<()> {
    ctx.say("Pong! Der Rust-Bot ist online.").await?;
    Ok(())
}

/// Lists the first commands available in this Rust migration.
#[poise::command(slash_command)]
pub async fn help(ctx: Context<'_>) -> Result<()> {
    ctx.say(
        "Rust-Bot – aktuell verfügbar:\n\
         `/ping` – Bot-Status prüfen\n\
         `/kick`, `/ban`, `/unban` – Moderation mit Discord-Rechteprüfung\n\
         `/youtube` – YouTube-Kanalstatistiken abrufen\n\
         `/twitch` – Twitch-Live-Status abrufen\n\
         `/notify youtube_add` – Upload-Alert im aktuellen Kanal einrichten\n\
         `/notify youtube_list` – Alerts dieses Servers anzeigen\n\
         `/notify youtube_remove` – Alert über seine ID entfernen\n\
         `/notify youtube_test` – Test-Alert senden\n\
         `/notify twitch_add` – Twitch-Live-Alert einrichten\n\
         `/notify twitch_list`, `twitch_remove`, `twitch_test` – Twitch-Alerts verwalten\n\
         Social-Funktionen laufen unabhängig von KI-Diensten; X-Alerts sind nicht enthalten.",
    )
    .await?;
    Ok(())
}

/// Checks whether a Twitch channel is currently live.
#[poise::command(slash_command, user_cooldown = 10, guild_cooldown = 5)]
pub async fn twitch(
    ctx: Context<'_>,
    #[description = "Twitch channel name or profile URL"] channel: String,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let login = match twitch::normalize_login(&channel) {
        Ok(login) => login,
        Err(error) => {
            ctx.say(format!("Ungültiger Twitch-Kanal: {error}")).await?;
            return Ok(());
        }
    };
    if !ctx.data().twitch.is_configured() {
        ctx.say("Twitch ist noch nicht konfiguriert. Der Bot-Owner muss `TWITCH_CLIENT_ID` und `TWITCH_CLIENT_SECRET` setzen.")
            .await?;
        return Ok(());
    }
    match ctx.data().twitch.stream(&login).await {
        Ok(Some(stream)) => {
            ctx.send(
                poise::CreateReply::default()
                    .embed(twitch::make_embed(&stream, &login))
                    .ephemeral(true),
            )
            .await?;
        }
        Ok(None) => {
            let user = ctx.data().twitch.user(&login).await;
            match user {
                Ok(user) => {
                    ctx.say(format!(
                        "`{}` ist gerade offline.",
                        neutralize_mentions(&user.display_name)
                    ))
                    .await?;
                }
                Err(error) => {
                    tracing::warn!(error = %error, "Twitch channel lookup failed");
                    ctx.say("Twitch-Kanal nicht gefunden oder gerade nicht erreichbar.")
                        .await?;
                }
            }
        }
        Err(error) => {
            tracing::warn!(error = %error, "Twitch status lookup failed");
            ctx.say("Twitch konnte gerade nicht abgefragt werden.")
                .await?;
        }
    }
    Ok(())
}

/// Looks up public YouTube channel statistics by channel ID, handle, or channel URL.
#[poise::command(slash_command, user_cooldown = 10, guild_cooldown = 5)]
pub async fn youtube(
    ctx: Context<'_>,
    #[description = "YouTube channel ID, @handle, or channel URL"] channel: String,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    match ctx.data().youtube.channel(&channel).await {
        Ok(channel) => {
            ctx.say(format_channel(&channel)).await?;
        }
        Err(error) => {
            tracing::warn!(error = %error, "YouTube channel lookup failed");
            ctx.say(
                "YouTube konnte den Kanal nicht abrufen. Prüfe den Kanalnamen und ob `YOUTUBE_API_KEY` gesetzt ist.",
            )
            .await?;
        }
    }
    Ok(())
}

/// Configure YouTube upload alerts for this server.
#[poise::command(
    slash_command,
    subcommands(
        "youtube_add",
        "youtube_list",
        "youtube_remove",
        "youtube_test",
        "twitch_add",
        "twitch_list",
        "twitch_remove",
        "twitch_test"
    )
)]
pub async fn notify(ctx: Context<'_>) -> Result<()> {
    ctx.say("Wähle eine YouTube- oder Twitch-Alert-Unterfunktion.")
        .await?;
    Ok(())
}

/// Adds a YouTube upload alert to the channel where this command is used.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD",
    required_bot_permissions = "VIEW_CHANNEL | SEND_MESSAGES | EMBED_LINKS"
)]
pub async fn youtube_add(
    ctx: Context<'_>,
    #[description = "YouTube channel ID, @handle, or channel URL"] creator: String,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let Some(channel) = ctx.guild_channel().await else {
        ctx.say("Der Alert kann in diesem Kanal nicht eingerichtet werden.")
            .await?;
        return Ok(());
    };
    if !matches!(
        channel.kind,
        serenity::ChannelType::Text | serenity::ChannelType::News
    ) {
        ctx.say("YouTube-Alerts können nur in normalen Text- oder Ankündigungskanälen eingerichtet werden.")
            .await?;
        return Ok(());
    }

    let (channel_id, handle) = match ctx.data().youtube.resolve_channel_id(&creator).await {
        Ok(value) => value,
        Err(error) => {
            tracing::warn!(error = %error, "Could not add YouTube alert");
            let message = if error.to_string().contains("YOUTUBE_API_KEY") {
                "Für Handles/Links wird ein `YOUTUBE_API_KEY` benötigt. Alternativ kannst du die `UC...`-Kanal-ID eintragen."
            } else {
                "Der YouTube-Kanal konnte nicht erkannt werden. Bitte prüfe die Kanal-ID oder den Kanal-Link."
            };
            ctx.say(message).await?;
            return Ok(());
        }
    };

    let baseline = match ctx.data().youtube.feed(&channel_id).await {
        Ok(videos) => crate::youtube::latest_video_id(&videos).map(str::to_owned),
        Err(error) => {
            tracing::warn!(error = %error, "Could not read the initial YouTube feed");
            None
        }
    };

    match db::add_subscription(
        &ctx.data().db,
        &guild_id.to_string(),
        &ctx.channel_id().get().to_string(),
        &channel_id,
        handle.as_deref(),
        baseline.as_deref(),
    )
    .await
    {
        Ok(true) => {
            let display_name = neutralize_mentions(handle.as_deref().unwrap_or(&channel_id));
            ctx.say(format!(
                "YouTube-Alert eingerichtet. Neue Uploads von `{}` werden in diesem Kanal gepostet. Bereits vorhandene Uploads werden nicht nachträglich gemeldet.",
                display_name
            ))
            .await?;
        }
        Ok(false) => {
            ctx.say("Für diesen YouTube-Kanal gibt es auf diesem Server bereits einen Alert.")
                .await?;
        }
        Err(error) if error.to_string().contains("at most 25") => {
            ctx.say("Dieser Server hat bereits das Limit von 25 YouTube-Alerts erreicht.")
                .await?;
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Lists YouTube alerts belonging to this server.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn youtube_list(ctx: Context<'_>) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let subscriptions = db::list_for_guild(&ctx.data().db, &guild_id.to_string()).await?;
    if subscriptions.is_empty() {
        ctx.say("Für diesen Server sind keine YouTube-Alerts eingerichtet.")
            .await?;
        return Ok(());
    }

    let lines = subscriptions
        .iter()
        .map(|subscription| {
            format!(
                "`{}` · {} → <#{}>",
                subscription.id,
                subscription
                    .youtube_handle
                    .as_deref()
                    .map(neutralize_mentions)
                    .unwrap_or_else(|| subscription.youtube_channel_id.clone()),
                subscription.channel_id
            )
        })
        .collect::<Vec<_>>();
    ctx.send(
        poise::CreateReply::default()
            .content(lines.join("\n"))
            .ephemeral(true),
    )
    .await?;
    Ok(())
}

/// Removes a YouTube alert by ID, limited to this server.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn youtube_remove(
    ctx: Context<'_>,
    #[description = "Alert ID from /notify youtube_list"] subscription_id: i64,
) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let removed =
        db::remove_for_guild(&ctx.data().db, &guild_id.to_string(), subscription_id).await?;
    ctx.say(if removed {
        "YouTube-Alert entfernt."
    } else {
        "Alert nicht gefunden."
    })
    .await?;
    Ok(())
}

/// Sends a test message for one YouTube alert in its configured channel.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn youtube_test(
    ctx: Context<'_>,
    #[description = "Alert ID from /notify youtube_list"] subscription_id: i64,
) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let Some(subscription) =
        db::find_for_guild(&ctx.data().db, &guild_id.to_string(), subscription_id).await?
    else {
        ctx.say("Alert nicht gefunden.").await?;
        return Ok(());
    };

    let channel_id: u64 = subscription.channel_id.parse()?;
    let message = serenity::CreateMessage::new().embed(
        serenity::CreateEmbed::new()
            .title("YouTube-Alert-Test")
            .description("Der Bot kann in diesem Alert-Kanal Nachrichten senden."),
    );
    match serenity::ChannelId::new(channel_id)
        .send_message(ctx, message)
        .await
    {
        Ok(_) => {
            ctx.say("Test-Alert gesendet.").await?;
        }
        Err(_) => {
            ctx.say("Test-Alert fehlgeschlagen. Prüfe die Kanalrechte des Bots.")
                .await?;
        }
    }
    Ok(())
}

/// Adds a Twitch live alert to the channel where this command is used.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD",
    required_bot_permissions = "VIEW_CHANNEL | SEND_MESSAGES | EMBED_LINKS"
)]
pub async fn twitch_add(
    ctx: Context<'_>,
    #[description = "Twitch channel name or profile URL"] creator: String,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let Some(channel) = ctx.guild_channel().await else {
        ctx.say("Der Alert kann in diesem Kanal nicht eingerichtet werden.")
            .await?;
        return Ok(());
    };
    if !matches!(
        channel.kind,
        serenity::ChannelType::Text | serenity::ChannelType::News
    ) {
        ctx.say("Twitch-Alerts können nur in normalen Text- oder Ankündigungskanälen eingerichtet werden.")
            .await?;
        return Ok(());
    }
    if !ctx.data().twitch.is_configured() {
        ctx.say("Twitch ist noch nicht konfiguriert. Der Bot-Owner muss `TWITCH_CLIENT_ID` und `TWITCH_CLIENT_SECRET` setzen.")
            .await?;
        return Ok(());
    }
    let login = match twitch::normalize_login(&creator) {
        Ok(login) => login,
        Err(error) => {
            ctx.say(format!("Ungültiger Twitch-Kanal: {error}")).await?;
            return Ok(());
        }
    };
    if let Err(error) = ctx.data().twitch.user(&login).await {
        tracing::warn!(error = %error, "Twitch alert target validation failed");
        ctx.say("Twitch-Kanal nicht gefunden oder gerade nicht erreichbar.")
            .await?;
        return Ok(());
    }
    let baseline = match ctx.data().twitch.stream(&login).await {
        Ok(stream) => stream.map(|stream| stream.id),
        Err(error) => {
            tracing::warn!(error = %error, "Could not read Twitch state when adding alert");
            ctx.say("Der Twitch-Kanal konnte gerade nicht geprüft werden. Bitte versuche es später erneut.")
                .await?;
            return Ok(());
        }
    };
    match db::add_twitch_subscription(
        &ctx.data().db,
        &guild_id.to_string(),
        &ctx.channel_id().get().to_string(),
        &login,
        baseline.as_deref(),
    )
    .await
    {
        Ok(true) => {
            ctx.say(format!(
                "Twitch-Live-Alert für `{login}` in diesem Kanal eingerichtet."
            ))
            .await?;
        }
        Ok(false) => {
            ctx.say("Für diesen Twitch-Kanal gibt es auf diesem Server bereits einen Alert.")
                .await?;
        }
        Err(error) if error.to_string().contains("at most 25") => {
            ctx.say("Dieser Server hat bereits das Limit von 25 Twitch-Alerts erreicht.")
                .await?;
        }
        Err(error) => return Err(error),
    }
    Ok(())
}

/// Lists Twitch alerts belonging to this server.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn twitch_list(ctx: Context<'_>) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let subscriptions = db::list_twitch_for_guild(&ctx.data().db, &guild_id.to_string()).await?;
    if subscriptions.is_empty() {
        ctx.say("Für diesen Server sind keine Twitch-Alerts eingerichtet.")
            .await?;
        return Ok(());
    }
    let lines = subscriptions
        .iter()
        .map(|subscription| {
            format!(
                "`{}` · `{}` → <#{}>",
                subscription.id, subscription.twitch_login, subscription.channel_id
            )
        })
        .collect::<Vec<_>>();
    ctx.send(
        poise::CreateReply::default()
            .content(lines.join("\n"))
            .ephemeral(true),
    )
    .await?;
    Ok(())
}

/// Removes a Twitch alert by ID, limited to this server.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn twitch_remove(
    ctx: Context<'_>,
    #[description = "Alert ID from /notify twitch_list"] subscription_id: i64,
) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let removed =
        db::remove_twitch_for_guild(&ctx.data().db, &guild_id.to_string(), subscription_id).await?;
    ctx.say(if removed {
        "Twitch-Alert entfernt."
    } else {
        "Alert nicht gefunden."
    })
    .await?;
    Ok(())
}

/// Sends a test message for a Twitch alert in its configured channel.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "MANAGE_GUILD",
    default_member_permissions = "MANAGE_GUILD"
)]
pub async fn twitch_test(
    ctx: Context<'_>,
    #[description = "Alert ID from /notify twitch_list"] subscription_id: i64,
) -> Result<()> {
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let Some(subscription) =
        db::find_twitch_for_guild(&ctx.data().db, &guild_id.to_string(), subscription_id).await?
    else {
        ctx.say("Alert nicht gefunden.").await?;
        return Ok(());
    };
    let channel_id: u64 = subscription.channel_id.parse()?;
    let sample = twitch::TwitchStream {
        id: "test-stream".to_owned(),
        user_name: subscription.twitch_login.clone(),
        title: "Beispiel-Stream".to_owned(),
        game_name: "Test".to_owned(),
        viewer_count: 42,
        thumbnail_url: String::new(),
    };
    let message = serenity::CreateMessage::new()
        .embed(twitch::make_embed(&sample, &subscription.twitch_login));
    match serenity::ChannelId::new(channel_id)
        .send_message(ctx, message)
        .await
    {
        Ok(_) => {
            ctx.say("Test-Alert gesendet.").await?;
        }
        Err(_) => {
            ctx.say("Test-Alert fehlgeschlagen. Prüfe die Kanalrechte des Bots.")
                .await?;
        }
    }
    Ok(())
}

fn format_channel(channel: &YoutubeChannel) -> String {
    let title = neutralize_mentions(&channel.title);
    let handle = channel
        .handle
        .as_deref()
        .map(neutralize_mentions)
        .unwrap_or_default();
    let handle_line = if handle.is_empty() {
        String::new()
    } else {
        format!("\nKanal: {handle}")
    };
    format!(
        "{title}{handle_line}\nAbonnenten: {}\nVideos: {}\nAufrufe: {}\nhttps://www.youtube.com/channel/{}",
        channel.subscribers.as_deref().unwrap_or("nicht öffentlich"),
        channel.videos.as_deref().unwrap_or("—"),
        channel.views.as_deref().unwrap_or("—"),
        channel.id
    )
}

fn neutralize_mentions(value: &str) -> String {
    value.replace('@', "@\u{200b}").chars().take(500).collect()
}
