import sys
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
BOT_DIR = ROOT / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs import voice as voice_module  # noqa: E402
from cogs.voice import VoiceCog  # noqa: E402


def test_voice_safe_name_removes_path_like_characters():
    value = VoiceCog._safe_name('../Speaker:Name?.txt')
    assert '/' not in value
    assert '\\' not in value
    assert '..' not in value
    assert value


def test_voice_safe_name_has_reasonable_length_limit():
    value = VoiceCog._safe_name('A' * 500)
    assert len(value) <= 60


def test_voice_safe_name_keeps_normal_name_readable():
    assert VoiceCog._safe_name('Luis_123') == 'Luis_123'


def test_voice_safe_name_never_returns_empty_for_punctuation_only():
    assert VoiceCog._safe_name('///???')


def test_transcripts_use_central_configured_directory():
    from core.config import TRANSCRIPTS_DIR

    assert voice_module.TRANSCRIPTS_DIR == TRANSCRIPTS_DIR


def test_transcript_retention_removes_only_expired_text_files(tmp_path, monkeypatch):
    monkeypatch.setattr(voice_module, "TRANSCRIPTS_DIR", tmp_path)
    monkeypatch.setattr(voice_module, "TRANSCRIPT_RETENTION_DAYS", 1)
    old_transcript = tmp_path / "guild" / "old.txt"
    fresh_transcript = tmp_path / "guild" / "fresh.txt"
    old_binary = tmp_path / "guild" / "archive.json"
    old_transcript.parent.mkdir()
    old_transcript.write_text("old", encoding="utf-8")
    fresh_transcript.write_text("fresh", encoding="utf-8")
    old_binary.write_text("keep", encoding="utf-8")
    now = 2_000_000_000
    os.utime(old_transcript, (now - 2 * 86400, now - 2 * 86400))
    os.utime(fresh_transcript, (now, now))
    os.utime(old_binary, (now - 2 * 86400, now - 2 * 86400))

    deleted = voice_module._purge_expired_transcripts(now=now)

    assert deleted == 1
    assert not old_transcript.exists()
    assert fresh_transcript.exists()
    assert old_binary.exists()
