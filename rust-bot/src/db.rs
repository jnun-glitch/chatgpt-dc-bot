use std::{path::Path, time::Duration};

use anyhow::Result;
use sqlx::{FromRow, SqlitePool, sqlite::SqlitePoolOptions};

#[derive(Clone, Debug, FromRow)]
pub struct Subscription {
    pub id: i64,
    pub channel_id: String,
    pub youtube_channel_id: String,
    pub youtube_handle: Option<String>,
    pub last_video_id: Option<String>,
}

#[derive(Clone, Debug, FromRow)]
pub struct TwitchSubscription {
    pub id: i64,
    pub channel_id: String,
    pub twitch_login: String,
    pub last_stream_id: Option<String>,
}

pub async fn connect(path: &Path) -> Result<SqlitePool> {
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        tokio::fs::create_dir_all(parent).await?;
    }

    let options = sqlx::sqlite::SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(true)
        .journal_mode(sqlx::sqlite::SqliteJournalMode::Wal)
        .busy_timeout(Duration::from_secs(5));
    let pool = SqlitePoolOptions::new()
        .max_connections(5)
        .connect_with(options)
        .await?;

    sqlx::query(
        "CREATE TABLE IF NOT EXISTS youtube_notifications (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            guild_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            youtube_channel_id TEXT NOT NULL,
            youtube_handle TEXT,
            last_video_id TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE (guild_id, youtube_channel_id)
        )",
    )
    .execute(&pool)
    .await?;
    sqlx::query(
        "CREATE TABLE IF NOT EXISTS twitch_notifications (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            guild_id TEXT NOT NULL,
            channel_id TEXT NOT NULL,
            twitch_login TEXT NOT NULL,
            last_stream_id TEXT,
            created_at TEXT NOT NULL DEFAULT (datetime('now')),
            UNIQUE (guild_id, twitch_login)
        )",
    )
    .execute(&pool)
    .await?;
    Ok(pool)
}

pub async fn add_twitch_subscription(
    pool: &SqlitePool,
    guild_id: &str,
    channel_id: &str,
    twitch_login: &str,
    last_stream_id: Option<&str>,
) -> Result<bool> {
    let mut transaction = pool.begin().await?;
    let already_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS(
            SELECT 1 FROM twitch_notifications WHERE guild_id = ? AND twitch_login = ?
         )",
    )
    .bind(guild_id)
    .bind(twitch_login)
    .fetch_one(&mut *transaction)
    .await?;
    if already_exists {
        transaction.rollback().await?;
        return Ok(false);
    }

    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM twitch_notifications WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_one(&mut *transaction)
            .await?;
    if count >= 25 {
        transaction.rollback().await?;
        anyhow::bail!("A server can configure at most 25 Twitch alerts");
    }

    let result = sqlx::query(
        "INSERT INTO twitch_notifications
            (guild_id, channel_id, twitch_login, last_stream_id)
         VALUES (?, ?, ?, ?)
         ON CONFLICT (guild_id, twitch_login) DO NOTHING",
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(twitch_login)
    .bind(last_stream_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(result.rows_affected() == 1)
}

pub async fn list_twitch_for_guild(
    pool: &SqlitePool,
    guild_id: &str,
) -> Result<Vec<TwitchSubscription>> {
    Ok(sqlx::query_as::<_, TwitchSubscription>(
        "SELECT id, channel_id, twitch_login, last_stream_id
         FROM twitch_notifications WHERE guild_id = ? ORDER BY id LIMIT 25",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await?)
}

pub async fn find_twitch_for_guild(
    pool: &SqlitePool,
    guild_id: &str,
    id: i64,
) -> Result<Option<TwitchSubscription>> {
    Ok(sqlx::query_as::<_, TwitchSubscription>(
        "SELECT id, channel_id, twitch_login, last_stream_id
         FROM twitch_notifications WHERE guild_id = ? AND id = ?",
    )
    .bind(guild_id)
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn remove_twitch_for_guild(pool: &SqlitePool, guild_id: &str, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM twitch_notifications WHERE guild_id = ? AND id = ?")
        .bind(guild_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() == 1)
}

pub async fn enabled_twitch_subscriptions(pool: &SqlitePool) -> Result<Vec<TwitchSubscription>> {
    Ok(sqlx::query_as::<_, TwitchSubscription>(
        "SELECT id, channel_id, twitch_login, last_stream_id
         FROM twitch_notifications ORDER BY twitch_login, id",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn update_twitch_marker(
    pool: &SqlitePool,
    subscription_id: i64,
    stream_id: Option<&str>,
) -> Result<()> {
    sqlx::query("UPDATE twitch_notifications SET last_stream_id = ? WHERE id = ?")
        .bind(stream_id)
        .bind(subscription_id)
        .execute(pool)
        .await?;
    Ok(())
}

pub async fn add_subscription(
    pool: &SqlitePool,
    guild_id: &str,
    channel_id: &str,
    youtube_channel_id: &str,
    youtube_handle: Option<&str>,
    last_video_id: Option<&str>,
) -> Result<bool> {
    let mut transaction = pool.begin().await?;
    let count: i64 =
        sqlx::query_scalar("SELECT COUNT(*) FROM youtube_notifications WHERE guild_id = ?")
            .bind(guild_id)
            .fetch_one(&mut *transaction)
            .await?;
    if count >= 25 {
        transaction.rollback().await?;
        anyhow::bail!("A server can configure at most 25 YouTube alerts");
    }

    let result = sqlx::query(
        "INSERT INTO youtube_notifications
            (guild_id, channel_id, youtube_channel_id, youtube_handle, last_video_id)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT (guild_id, youtube_channel_id) DO NOTHING",
    )
    .bind(guild_id)
    .bind(channel_id)
    .bind(youtube_channel_id)
    .bind(youtube_handle)
    .bind(last_video_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(result.rows_affected() == 1)
}

pub async fn list_for_guild(pool: &SqlitePool, guild_id: &str) -> Result<Vec<Subscription>> {
    Ok(sqlx::query_as::<_, Subscription>(
        "SELECT id, channel_id, youtube_channel_id, youtube_handle, last_video_id
         FROM youtube_notifications WHERE guild_id = ? ORDER BY id LIMIT 25",
    )
    .bind(guild_id)
    .fetch_all(pool)
    .await?)
}

pub async fn find_for_guild(
    pool: &SqlitePool,
    guild_id: &str,
    id: i64,
) -> Result<Option<Subscription>> {
    Ok(sqlx::query_as::<_, Subscription>(
        "SELECT id, channel_id, youtube_channel_id, youtube_handle, last_video_id
         FROM youtube_notifications WHERE guild_id = ? AND id = ?",
    )
    .bind(guild_id)
    .bind(id)
    .fetch_optional(pool)
    .await?)
}

pub async fn remove_for_guild(pool: &SqlitePool, guild_id: &str, id: i64) -> Result<bool> {
    let result = sqlx::query("DELETE FROM youtube_notifications WHERE guild_id = ? AND id = ?")
        .bind(guild_id)
        .bind(id)
        .execute(pool)
        .await?;
    Ok(result.rows_affected() == 1)
}

pub async fn enabled_subscriptions(pool: &SqlitePool) -> Result<Vec<Subscription>> {
    Ok(sqlx::query_as::<_, Subscription>(
        "SELECT id, channel_id, youtube_channel_id, youtube_handle, last_video_id
         FROM youtube_notifications ORDER BY youtube_channel_id, id",
    )
    .fetch_all(pool)
    .await?)
}

pub async fn initialize_marker_if_empty(
    pool: &SqlitePool,
    subscription_id: i64,
    video_id: &str,
) -> Result<()> {
    sqlx::query(
        "UPDATE youtube_notifications SET last_video_id = ?
         WHERE id = ? AND last_video_id IS NULL",
    )
    .bind(video_id)
    .bind(subscription_id)
    .execute(pool)
    .await?;
    Ok(())
}

pub async fn update_marker(pool: &SqlitePool, subscription_id: i64, video_id: &str) -> Result<()> {
    sqlx::query("UPDATE youtube_notifications SET last_video_id = ? WHERE id = ?")
        .bind(video_id)
        .bind(subscription_id)
        .execute(pool)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{
        env, fs,
        sync::atomic::{AtomicU64, Ordering},
    };

    use super::*;

    static NEXT_FILE: AtomicU64 = AtomicU64::new(0);

    async fn temporary_database() -> (SqlitePool, std::path::PathBuf) {
        let filename = format!(
            "community-bot-rs-{}-{}.sqlite3",
            std::process::id(),
            NEXT_FILE.fetch_add(1, Ordering::Relaxed)
        );
        let path = env::temp_dir().join(filename);
        let pool = connect(&path).await.expect("test database should open");
        (pool, path)
    }

    #[tokio::test]
    async fn duplicate_alert_is_ignored_and_removal_is_guild_scoped() {
        let (pool, path) = temporary_database().await;
        assert!(
            add_subscription(
                &pool,
                "guild-a",
                "channel-a",
                "UC-channel-123456",
                None,
                None
            )
            .await
            .unwrap()
        );
        assert!(
            !add_subscription(
                &pool,
                "guild-a",
                "channel-b",
                "UC-channel-123456",
                None,
                None
            )
            .await
            .unwrap()
        );
        assert!(find_for_guild(&pool, "guild-a", 1).await.unwrap().is_some());
        assert!(!remove_for_guild(&pool, "guild-b", 1).await.unwrap());
        assert!(remove_for_guild(&pool, "guild-a", 1).await.unwrap());
        pool.close().await;
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[tokio::test]
    async fn alert_limit_is_enforced_per_guild() {
        let (pool, path) = temporary_database().await;
        for index in 0..25 {
            let channel_id = format!("UC-channel-{index:02}-123456");
            assert!(
                add_subscription(&pool, "guild-a", "channel-a", &channel_id, None, None)
                    .await
                    .unwrap()
            );
        }
        assert!(
            add_subscription(
                &pool,
                "guild-a",
                "channel-a",
                "UC-channel-extra-123456",
                None,
                None
            )
            .await
            .is_err()
        );
        assert!(
            add_subscription(
                &pool,
                "guild-b",
                "channel-b",
                "UC-channel-extra-123456",
                None,
                None
            )
            .await
            .unwrap()
        );
        pool.close().await;
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = fs::remove_file(path.with_extension("sqlite3-shm"));
    }

    #[tokio::test]
    async fn twitch_alerts_are_unique_and_guild_scoped() {
        let (pool, path) = temporary_database().await;
        assert!(
            add_twitch_subscription(&pool, "guild-a", "channel-a", "creator", Some("stream-1"))
                .await
                .unwrap()
        );
        assert!(
            !add_twitch_subscription(&pool, "guild-a", "channel-b", "creator", None)
                .await
                .unwrap()
        );
        let listed = list_twitch_for_guild(&pool, "guild-a").await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].last_stream_id.as_deref(), Some("stream-1"));
        assert!(
            find_twitch_for_guild(&pool, "guild-b", listed[0].id)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            !remove_twitch_for_guild(&pool, "guild-b", listed[0].id)
                .await
                .unwrap()
        );
        assert!(
            remove_twitch_for_guild(&pool, "guild-a", listed[0].id)
                .await
                .unwrap()
        );
        pool.close().await;
        let _ = fs::remove_file(&path);
        let _ = fs::remove_file(path.with_extension("sqlite3-wal"));
        let _ = fs::remove_file(path.with_extension("sqlite3-shm"));
    }
}
