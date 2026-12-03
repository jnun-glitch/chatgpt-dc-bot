"""Isolierte SQLite-Schema-, Integritäts- und Persistenztests."""
from __future__ import annotations

import sqlite3
from concurrent.futures import ThreadPoolExecutor

import pytest

import core.db as db_module


@pytest.fixture
def temp_db(tmp_path, monkeypatch):
    """Ersetzt die aktuelle Thread-Verbindung durch eine Testdatenbank."""
    connection = getattr(db_module._db_local, "connection", None)
    if connection is not None:
        try:
            connection.close()
        except Exception:
            pass
        del db_module._db_local.connection
    monkeypatch.setattr(db_module, "DB_PATH", tmp_path / "test.sqlite3")
    db_module.init_db()
    yield db_module.get_db()
    connection = getattr(db_module._db_local, "connection", None)
    if connection is not None:
        connection.close()
        del db_module._db_local.connection


def test_init_db_creates_core_tables(temp_db):
    rows = temp_db.execute("SELECT name FROM sqlite_master WHERE type='table'").fetchall()
    names = {row[0] for row in rows}
    assert {"tickets", "user_xp", "user_warns", "bad_word_log", "reminders", "polls", "afk_users", "counting", "tags", "birthdays"} <= names


def test_ticket_row_round_trip(temp_db):
    temp_db.execute(
        "INSERT INTO tickets(ticket_number, channel_id, user_id, username, betreff) VALUES (?, ?, ?, ?, ?)",
        (42, "100", "200", "Tester", "Testticket"),
    )
    temp_db.commit()
    row = temp_db.execute("SELECT ticket_number, username, betreff FROM tickets WHERE ticket_number=?", (42,)).fetchone()
    assert tuple(row) == (42, "Tester", "Testticket")


def test_duplicate_unique_fields_are_rejected(temp_db):
    temp_db.execute(
        "INSERT INTO reaction_roles(guild_id, channel_id, message_id, emoji, role_id) VALUES (?, ?, ?, ?, ?)",
        ("1", "2", "3", "✅", "4"),
    )
    temp_db.commit()
    with pytest.raises(sqlite3.IntegrityError):
        temp_db.execute(
            "INSERT INTO reaction_roles(guild_id, channel_id, message_id, emoji, role_id) VALUES (?, ?, ?, ?, ?)",
            ("1", "2", "3", "✅", "5"),
        )


def test_giveaway_entry_unique_constraint(temp_db):
    temp_db.execute(
        "INSERT INTO giveaways(guild_id, channel_id, message_id, prize, host_id, end_time) VALUES (?, ?, ?, ?, ?, datetime('now'))",
        ("1", "2", "3", "Prize", "4"),
    )
    giveaway_id = temp_db.execute("SELECT id FROM giveaways").fetchone()[0]
    temp_db.execute("INSERT INTO giveaway_entries(giveaway_id, user_id) VALUES (?, ?)", (giveaway_id, "55"))
    temp_db.commit()
    with pytest.raises(sqlite3.IntegrityError):
        temp_db.execute("INSERT INTO giveaway_entries(giveaway_id, user_id) VALUES (?, ?)", (giveaway_id, "55"))


def test_primary_keys_prevent_duplicate_user_xp_rows(temp_db):
    temp_db.execute("INSERT INTO user_xp(user_id, guild_id, xp, level) VALUES (?, ?, ?, ?)", ("1", "2", 10, 2))
    temp_db.commit()
    with pytest.raises(sqlite3.IntegrityError):
        temp_db.execute("INSERT INTO user_xp(user_id, guild_id, xp, level) VALUES (?, ?, ?, ?)", ("1", "2", 20, 3))


def test_primary_keys_prevent_duplicate_afk_rows(temp_db):
    temp_db.execute("INSERT INTO afk_users(guild_id, user_id, reason) VALUES (?, ?, ?)", ("1", "2", "pause"))
    temp_db.commit()
    with pytest.raises(sqlite3.IntegrityError):
        temp_db.execute("INSERT INTO afk_users(guild_id, user_id, reason) VALUES (?, ?, ?)", ("1", "2", "again"))


def test_indexes_exist(temp_db):
    rows = temp_db.execute("SELECT name FROM sqlite_master WHERE type='index'").fetchall()
    names = {row[0] for row in rows}
    assert {"idx_tickets_channel", "idx_tickets_status", "idx_bad_word_log_user", "idx_giveaway_entries_giveaway"} <= names


def test_connection_uses_row_factory(temp_db):
    row = temp_db.execute("SELECT 1 AS value").fetchone()
    assert isinstance(row, sqlite3.Row)
    assert row["value"] == 1


def test_cached_connection_is_reused(temp_db):
    first = db_module.get_db()._conn
    second = db_module.get_db()._conn
    assert first is second


def test_database_survives_reopen(temp_db, tmp_path, monkeypatch):
    temp_db.execute("INSERT INTO tickets(ticket_number, channel_id, user_id, username, betreff) VALUES (?, ?, ?, ?, ?)", (7, "1", "2", "persist", "yes"))
    temp_db.commit()
    db_module._db_local.connection.close()
    del db_module._db_local.connection
    reopened = db_module.get_db()
    row = reopened.execute("SELECT username FROM tickets WHERE ticket_number=7").fetchone()
    assert row[0] == "persist"


def test_guild_settings_upsert_shape(temp_db):
    temp_db.execute("INSERT INTO guild_settings(guild_id, key, value) VALUES (?, ?, ?)", ("1", "mode", "strict"))
    temp_db.commit()
    temp_db.execute("UPDATE guild_settings SET value=? WHERE guild_id=? AND key=?", ("relaxed", "1", "mode"))
    temp_db.commit()
    assert temp_db.execute("SELECT value FROM guild_settings WHERE guild_id=? AND key=?", ("1", "mode")).fetchone()[0] == "relaxed"


def test_rate_limit_reserves_at_most_five_parallel_attempts(temp_db):
    def attempt(_):
        return db_module.check_rate_limit("parallel-user")

    with ThreadPoolExecutor(max_workers=12) as executor:
        results = list(executor.map(attempt, range(20)))

    assert sum(not blocked for blocked, _ in results) == 5
    attempts = temp_db.execute(
        "SELECT attempts FROM rate_limits WHERE user_id=?", ("parallel-user",)
    ).fetchone()[0]
    assert attempts == 5


def test_each_thread_gets_its_own_sqlite_connection(temp_db):
    main_connection = db_module._db_local.connection

    def read_connection_id(_):
        db_module.get_db().execute("SELECT 1")
        return id(db_module._db_local.connection)

    with ThreadPoolExecutor(max_workers=2) as executor:
        connection_ids = list(executor.map(read_connection_id, range(2)))

    assert id(main_connection) not in connection_ids


def test_close_rolls_back_an_uncommitted_transaction(temp_db):
    temp_db.execute("BEGIN IMMEDIATE")
    temp_db.execute(
        "INSERT INTO tickets(ticket_number, channel_id, user_id, username, betreff) VALUES (?, ?, ?, ?, ?)",
        (99, "1", "2", "uncommitted", "rollback"),
    )

    temp_db.close()

    row = db_module.get_db().execute(
        "SELECT ticket_number FROM tickets WHERE ticket_number=99"
    ).fetchone()
    assert row is None


def test_sqlite_statement_error_rolls_back_current_transaction(temp_db):
    temp_db.execute("BEGIN IMMEDIATE")
    temp_db.execute(
        "INSERT INTO tickets(ticket_number, channel_id, user_id, username, betreff) VALUES (?, ?, ?, ?, ?)",
        (100, "1", "2", "before-error", "rollback"),
    )

    with pytest.raises(sqlite3.OperationalError):
        temp_db.cursor().execute("INSERT INTO missing_table(value) VALUES (1)")

    assert not db_module._db_local.connection.in_transaction
    assert temp_db.execute("SELECT 1 FROM tickets WHERE ticket_number=100").fetchone() is None
