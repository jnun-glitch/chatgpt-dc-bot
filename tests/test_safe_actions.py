import sys
from pathlib import Path
from urllib.request import Request

import pytest

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs.safe_actions import _SameOriginRedirectHandler, website_status  # noqa: E402


def test_website_status_rejects_nonstandard_ports_and_userinfo(monkeypatch):
    monkeypatch.setenv("WEBSITE_STATUS_DOMAINS", "status.example")
    with pytest.raises(ValueError):
        website_status("https://status.example:8080/health")
    with pytest.raises(ValueError):
        website_status("https://status.example@127.0.0.1/health")


def test_website_status_requires_exact_configured_host(monkeypatch):
    monkeypatch.setenv("WEBSITE_STATUS_DOMAINS", "status.example")
    with pytest.raises(ValueError, match="freigegeben"):
        website_status("https://other.example/health")


def test_status_redirect_handler_blocks_cross_origin_and_allows_same_origin():
    handler = _SameOriginRedirectHandler()
    request = Request("https://status.example/health")
    assert handler.redirect_request(request, None, 302, "Found", {}, "https://attacker.example/") is None
    assert handler.redirect_request(request, None, 302, "Found", {}, "https://status.example/ready") is not None
