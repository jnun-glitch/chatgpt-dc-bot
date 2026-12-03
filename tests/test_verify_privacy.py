import asyncio
import sys
from datetime import datetime, timedelta
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import AsyncMock

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs import verify as verify_module  # noqa: E402


class _FakeConnection:
    def __init__(self, row):
        self.row = row

    def cursor(self):
        return self

    def execute(self, *_args):
        return self

    def fetchone(self):
        return self.row

    def close(self):
        pass


def _interaction(actor_id, *, manage_guild=False, owner_id=99):
    actor = SimpleNamespace(
        id=actor_id,
        guild_permissions=SimpleNamespace(manage_guild=manage_guild),
    )
    return SimpleNamespace(
        user=actor,
        guild=SimpleNamespace(owner_id=owner_id),
        response=SimpleNamespace(send_message=AsyncMock()),
    )


def test_verify_check_blocks_public_queries_about_other_members():
    interaction = _interaction(1)
    target = SimpleNamespace(id=2, display_name="Member")

    asyncio.run(verify_module.VerifyCog.cmd_verify_check.callback(None, interaction, target))

    interaction.response.send_message.assert_awaited_once()
    assert interaction.response.send_message.await_args.kwargs["ephemeral"] is True
    assert "Nur Server-Manager" in interaction.response.send_message.await_args.args[0]


def test_verify_check_hides_other_members_website_name_even_for_manager(monkeypatch):
    row = {"website_username": "private-account", "created_at": "2026-01-02 03:04:05"}
    monkeypatch.setattr(verify_module, "get_db", lambda: _FakeConnection(row))
    interaction = _interaction(1, manage_guild=True)
    target = SimpleNamespace(id=2, display_name="Member")

    asyncio.run(verify_module.VerifyCog.cmd_verify_check.callback(None, interaction, target))

    kwargs = interaction.response.send_message.await_args.kwargs
    assert kwargs["ephemeral"] is True
    assert "private-account" not in kwargs["embed"].description


def test_global_verified_list_is_bot_owner_only(monkeypatch):
    monkeypatch.setattr(verify_module, "_is_owner", lambda user: False)
    interaction = _interaction(1, manage_guild=True)

    asyncio.run(verify_module.VerifyCog.cmd_verified.callback(None, interaction))

    kwargs = interaction.response.send_message.await_args.kwargs
    assert kwargs["ephemeral"] is True
    assert "Bot-Owner" in interaction.response.send_message.await_args.args[0]


def test_verify_does_not_consume_code_when_verified_role_is_missing(monkeypatch):
    row = {
        "username": "site-user",
        "expires_at": (datetime.now() + timedelta(hours=1)).isoformat(),
        "used": False,
    }
    connection = _FakeConnection(row)
    monkeypatch.setattr(verify_module, "_is_allowed_channel", lambda _interaction: True)
    monkeypatch.setattr(verify_module, "check_rate_limit", lambda _user_id: (False, 0))
    monkeypatch.setattr(verify_module, "get_db", lambda: connection)
    interaction = SimpleNamespace(
        user=SimpleNamespace(id=1, display_name="Member", roles=[]),
        guild=SimpleNamespace(roles=[], me=None),
        response=SimpleNamespace(send_message=AsyncMock()),
        edit_original_response=AsyncMock(),
    )

    asyncio.run(verify_module.VerifyCog.cmd_verify.callback(None, interaction, "ABC123"))

    assert interaction.response.send_message.await_args.kwargs["ephemeral"] is True
    error_embed = interaction.edit_original_response.await_args.kwargs["embed"]
    assert "Verified-Rolle nicht gefunden" in error_embed.description
