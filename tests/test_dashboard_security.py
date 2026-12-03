import sys
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path
from urllib.parse import parse_qs, urlparse

import pytest

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs import dashboard as dashboard_module  # noqa: E402


@pytest.fixture
def dashboard_app(tmp_path, monkeypatch):
    bot_dir = tmp_path / "bot"
    core_dir = bot_dir / "core"
    cogs_dir = bot_dir / "cogs"
    core_dir.mkdir(parents=True)
    cogs_dir.mkdir()
    monkeypatch.setattr(dashboard_module, "_EDITOR_ROOTS", {
        "discord_bot": str(bot_dir),
        "core": str(core_dir),
        "cogs": str(cogs_dir),
    })
    monkeypatch.setattr(dashboard_module, "OWNER_ID", 123456)
    monkeypatch.setattr(dashboard_module, "DASHBOARD_CLIENT_ID", "client-id")
    monkeypatch.setattr(dashboard_module, "DASHBOARD_CLIENT_SECRET", "client-secret")
    monkeypatch.setattr(dashboard_module, "DASHBOARD_REDIRECT_URI", "http://127.0.0.1/oauth/callback")
    monkeypatch.setattr(dashboard_module, "DASHBOARD_SESSION_SECRET", "x" * 48)
    app = dashboard_module._create_app()
    app.config["TESTING"] = True
    return app


def _login(client, monkeypatch, user_id):
    login_response = client.get("/login")
    state = parse_qs(urlparse(login_response.location).query)["state"][0]

    def fake_oauth_request(url, *, form=None, access_token=None):
        if form is not None:
            return {"access_token": "test-access-token", "token_type": "Bearer"}
        return {"id": str(user_id)}

    monkeypatch.setattr(dashboard_module, "_discord_oauth_request", fake_oauth_request)
    return client.get("/oauth/callback", query_string={"state": state, "code": "test-code"})


def test_dashboard_requires_login_and_rejects_bad_oauth_state(dashboard_app):
    client = dashboard_app.test_client()
    assert client.get("/api/editor/tree").status_code == 401
    login_response = client.get("/login")
    state = parse_qs(urlparse(login_response.location).query)["state"][0]
    assert client.get("/oauth/callback", query_string={"state": "wrong", "code": "x"}).status_code == 400
    assert state


def test_dashboard_oauth_checks_discord_identity_and_csrf(dashboard_app, monkeypatch, tmp_path):
    client = dashboard_app.test_client()
    assert _login(client, monkeypatch, 999).status_code == 403
    client = dashboard_app.test_client()
    assert _login(client, monkeypatch, 123456).status_code == 302

    tree_response = client.get("/api/editor/tree")
    assert tree_response.status_code == 200
    assert tree_response.headers["X-Frame-Options"] == "DENY"

    payload = {"path": "core/new_module.py"}
    assert client.post("/api/editor/file", json=payload).status_code == 403
    with client.session_transaction() as session:
        csrf_token = session["csrf_token"]
    response = client.post(
        "/api/editor/file",
        json=payload,
        headers={"X-CSRF-Token": csrf_token},
    )
    assert response.status_code == 200
    assert (tmp_path / "bot" / "core" / "new_module.py").is_file()


def test_editor_path_rejects_traversal_sensitive_files_and_prefix_siblings(dashboard_app, tmp_path):
    dashboard = dashboard_module
    assert dashboard._safe_path("core/../outside.py") is None
    assert dashboard._safe_path(r"core\..\..\outside.py") is None
    assert dashboard._safe_path(r"C:\secrets\token.txt") is None
    assert dashboard._safe_path("discord_bot/core/.env") is None
    assert dashboard._safe_path("discord_bot/README.md", for_write=True) is None

    sibling = tmp_path / "bot-sibling"
    sibling.mkdir()
    (sibling / "secret.py").write_text("no", encoding="utf-8")
    dashboard._EDITOR_ROOTS["discord_bot"] = str(tmp_path / "bot")
    assert dashboard._safe_path("discord_bot/../bot-sibling/secret.py") is None
    dashboard._EDITOR_ROOTS["core"] = str(sibling)
    assert dashboard._safe_path("core/secret.py") is None


def test_editor_path_rejects_symlink_escape(dashboard_app, tmp_path):
    core = tmp_path / "bot" / "core"
    outside = tmp_path / "outside"
    outside.mkdir()
    try:
        (core / "escape").symlink_to(outside, target_is_directory=True)
    except OSError as exc:
        pytest.skip(f"Symlinks are unavailable: {exc}")
    assert dashboard_module._safe_path("core/escape/secret.py") is None


def test_dashboard_mute_limit_reserves_slots_atomically(monkeypatch):
    monkeypatch.setattr(dashboard_module, "_ENFORCE_MUTE_LIMIT", 5)
    monkeypatch.setattr(dashboard_module, "_enforce_mute_counter", 0)
    monkeypatch.setattr(dashboard_module, "_enforce_lock_until", 0.0)
    monkeypatch.setattr(dashboard_module, "_enforce_window_start", 0.0)

    with ThreadPoolExecutor(max_workers=12) as executor:
        results = list(executor.map(lambda _: dashboard_module._reserve_enforce_mute_slot(now=1000), range(20)))

    reserved = [counter for counter, error in results if error is None]
    rejected = [error for counter, error in results if error is not None]
    assert sorted(reserved) == [1, 2, 3, 4, 5]
    assert len(rejected) == 15
    assert all(status == 429 for _, status in rejected)


def test_auto_mute_start_is_atomic_and_scoped_by_guild(monkeypatch):
    fake_bot = type("FakeBot", (), {"loop": type("FakeLoop", (), {"is_closed": lambda self: False})()})()
    monkeypatch.setattr(dashboard_module, "_bot", fake_bot)
    monkeypatch.setattr(dashboard_module, "_auto_mutes", {})

    def schedule(coroutine, _loop):
        coroutine.close()

    monkeypatch.setattr(dashboard_module.asyncio, "run_coroutine_threadsafe", schedule)
    with ThreadPoolExecutor(max_workers=12) as executor:
        starts = list(executor.map(
            lambda _: dashboard_module._start_auto_mute(77, 88, "Member"),
            range(20),
        ))

    run_ids = [run_id for run_id in starts if run_id is not None]
    assert len(run_ids) == 1
    old_run_id = run_ids[0]
    assert dashboard_module._stop_auto_mute(77, 88, run_id=old_run_id)

    replacement_id = dashboard_module._start_auto_mute(77, 88, "Member")
    other_guild_id = dashboard_module._start_auto_mute(77, 99, "Member")
    assert replacement_id and replacement_id != old_run_id
    assert other_guild_id
    assert not dashboard_module._auto_mute_is_active(77, 88, old_run_id)
    assert dashboard_module._auto_mute_is_active(77, 88, replacement_id)


def test_dashboard_guild_actions_require_current_member_permissions(dashboard_app, monkeypatch):
    member = type("Member", (), {"guild_permissions": type("Permissions", (), {"manage_roles": True, "kick_members": False})()})()

    class FakeGuild:
        async def fetch_member(self, _user_id):
            return member

    guild = FakeGuild()
    fake_bot = type("FakeBot", (), {"get_guild": lambda self, _guild_id: guild})()
    monkeypatch.setattr(dashboard_module, "_bot", fake_bot)

    def run_coroutine(coroutine):
        coroutine.close()
        return member

    monkeypatch.setattr(dashboard_module, "_run_on_bot_loop", run_coroutine)
    with dashboard_app.test_request_context("/"):
        from flask import session

        session["dashboard_user_id"] = "123456"
        allowed_guild, actor, error = dashboard_module._authorize_guild_actor(
            "42", all_permissions=("manage_roles",)
        )
        assert allowed_guild is guild
        assert actor is member
        assert error is None

        denied_guild, denied_actor, error = dashboard_module._authorize_guild_actor(
            "42", all_permissions=("kick_members",)
        )
        assert denied_guild is None
        assert denied_actor is None
        assert error[1] == 403
