use anyhow::Result;
use poise::serenity_prelude as serenity;

use crate::commands::Context;

/// Kicks a member after Discord checks the caller and bot permissions.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "KICK_MEMBERS",
    default_member_permissions = "KICK_MEMBERS",
    required_bot_permissions = "KICK_MEMBERS",
    user_cooldown = 10
)]
pub async fn kick(
    ctx: Context<'_>,
    #[description = "Mitglied, das gekickt werden soll"] member: serenity::User,
    #[description = "Grund für den Kick"] reason: Option<String>,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    if member.id == ctx.author().id {
        ctx.say("Du kannst dich nicht selbst kicken.").await?;
        return Ok(());
    }
    let bot_id = match ctx.http().get_current_user().await {
        Ok(bot) => bot.id,
        Err(error) => {
            tracing::warn!(error = %error, "Could not identify the bot before a kick");
            ctx.say("Die Aktion wurde aus Sicherheitsgründen abgebrochen.")
                .await?;
            return Ok(());
        }
    };
    if member.id == bot_id {
        ctx.say("Der Bot kann sich nicht selbst kicken.").await?;
        return Ok(());
    }

    let reason = audit_reason(
        reason.as_deref(),
        ctx.author().name.as_str(),
        ctx.author().id,
    );
    match guild_id
        .kick_with_reason(ctx.http(), member.id, &reason)
        .await
    {
        Ok(()) => {
            ctx.say(format!("`{}` wurde gekickt.", safe_name(&member.name)))
                .await?;
        }
        Err(error) => {
            tracing::warn!(guild_id = %guild_id, target_id = %member.id, error = %error, "Kick failed");
            ctx.say("Kick fehlgeschlagen. Prüfe die Rollenrangfolge und die Bot-Rechte.")
                .await?;
        }
    }
    Ok(())
}

/// Bans a member without deleting any messages by default.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "BAN_MEMBERS",
    default_member_permissions = "BAN_MEMBERS",
    required_bot_permissions = "BAN_MEMBERS",
    user_cooldown = 10
)]
pub async fn ban(
    ctx: Context<'_>,
    #[description = "Mitglied, das gebannt werden soll"] member: serenity::User,
    #[description = "Grund für den Ban"] reason: Option<String>,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    if member.id == ctx.author().id {
        ctx.say("Du kannst dich nicht selbst bannen.").await?;
        return Ok(());
    }
    let bot_id = match ctx.http().get_current_user().await {
        Ok(bot) => bot.id,
        Err(error) => {
            tracing::warn!(error = %error, "Could not identify the bot before a ban");
            ctx.say("Die Aktion wurde aus Sicherheitsgründen abgebrochen.")
                .await?;
            return Ok(());
        }
    };
    if member.id == bot_id {
        ctx.say("Der Bot kann sich nicht selbst bannen.").await?;
        return Ok(());
    }

    let reason = audit_reason(
        reason.as_deref(),
        ctx.author().name.as_str(),
        ctx.author().id,
    );
    match guild_id
        .ban_with_reason(ctx.http(), member.id, 0, &reason)
        .await
    {
        Ok(()) => {
            ctx.say(format!("`{}` wurde gebannt.", safe_name(&member.name)))
                .await?;
        }
        Err(error) => {
            tracing::warn!(guild_id = %guild_id, target_id = %member.id, error = %error, "Ban failed");
            ctx.say("Ban fehlgeschlagen. Prüfe die Rollenrangfolge und die Bot-Rechte.")
                .await?;
        }
    }
    Ok(())
}

/// Unbans a Discord user by ID or user mention.
#[poise::command(
    slash_command,
    guild_only,
    required_permissions = "BAN_MEMBERS",
    default_member_permissions = "BAN_MEMBERS",
    required_bot_permissions = "BAN_MEMBERS",
    user_cooldown = 10
)]
pub async fn unban(
    ctx: Context<'_>,
    #[description = "Discord-Benutzer-ID oder Mention"] user_id: String,
    #[description = "Grund für den Unban"] reason: Option<String>,
) -> Result<()> {
    ctx.defer_ephemeral().await?;
    let Some(guild_id) = ctx.guild_id() else {
        ctx.say("Dieser Befehl funktioniert nur auf einem Server.")
            .await?;
        return Ok(());
    };
    let Some(user_id) = parse_user_id(&user_id) else {
        ctx.say("Bitte gib eine gültige Benutzer-ID oder User-Mention ein.")
            .await?;
        return Ok(());
    };
    let reason = audit_reason(
        reason.as_deref(),
        ctx.author().name.as_str(),
        ctx.author().id,
    );
    match ctx
        .http()
        .remove_ban(guild_id, user_id, Some(&reason))
        .await
    {
        Ok(()) => {
            ctx.say(format!("Benutzer `{user_id}` wurde entbannt."))
                .await?;
        }
        Err(error) => {
            tracing::warn!(guild_id = %guild_id, target_id = %user_id, error = %error, "Unban failed");
            ctx.say("Unban fehlgeschlagen. Prüfe die Bot-Rechte und die Benutzer-ID.")
                .await?;
        }
    }
    Ok(())
}

fn audit_reason(
    reason: Option<&str>,
    moderator_name: &str,
    moderator_id: serenity::UserId,
) -> String {
    let reason = reason
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    let reason = if reason.is_empty() {
        "Kein Grund angegeben"
    } else {
        reason.as_str()
    };
    format!("{reason} | Moderator: {moderator_name} ({moderator_id})")
        .chars()
        .take(512)
        .collect()
}

fn parse_user_id(input: &str) -> Option<serenity::UserId> {
    let value = input.trim();
    let digits = value
        .strip_prefix("<@")
        .and_then(|mention| mention.strip_suffix('>'))
        .map(|mention| mention.strip_prefix('!').unwrap_or(mention))
        .unwrap_or(value);
    let id = digits.parse::<u64>().ok()?;
    (id != 0).then(|| serenity::UserId::new(id))
}

fn safe_name(value: &str) -> String {
    value.replace('@', "@\u{200b}").chars().take(100).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_user_ids_and_user_mentions() {
        assert_eq!(parse_user_id("123456"), Some(serenity::UserId::new(123456)));
        assert_eq!(
            parse_user_id("<@123456>"),
            Some(serenity::UserId::new(123456))
        );
        assert_eq!(
            parse_user_id("<@!123456>"),
            Some(serenity::UserId::new(123456))
        );
    }

    #[test]
    fn rejects_invalid_user_ids() {
        assert_eq!(parse_user_id("0"), None);
        assert_eq!(parse_user_id("<@&123456>"), None);
        assert_eq!(parse_user_id("not-an-id"), None);
    }

    #[test]
    fn audit_reason_is_bounded_and_identifies_the_moderator() {
        let short = audit_reason(Some("test reason"), "Mod", serenity::UserId::new(42));
        assert_eq!(short, "test reason | Moderator: Mod (42)");
        let long = audit_reason(Some(&"ü".repeat(600)), "Mod", serenity::UserId::new(42));
        assert!(long.chars().count() <= 512);
    }
}
