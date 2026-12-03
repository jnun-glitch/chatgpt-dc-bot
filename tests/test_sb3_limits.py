import io
import json
import sys
import zipfile
from pathlib import Path

import pytest

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs.ai import _read_sb3_project  # noqa: E402


def _archive(entries):
    buffer = io.BytesIO()
    with zipfile.ZipFile(buffer, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, value in entries:
            archive.writestr(name, value)
    return buffer.getvalue()


def test_sb3_project_is_read_from_valid_archive():
    project_data = json.dumps({"targets": [{"name": "Sprite1"}]}).encode()
    project, names = _read_sb3_project(_archive([("project.json", project_data), ("costumes/a.svg", "<svg/> ")]))
    assert project["targets"][0]["name"] == "Sprite1"
    assert "costumes/a.svg" in names


def test_sb3_rejects_oversized_project_json_before_parsing():
    oversized = json.dumps({"targets": [], "unused": "x" * (4 * 1024 * 1024)}).encode()
    with pytest.raises(ValueError, match="project.json"):
        _read_sb3_project(_archive([("project.json", oversized)]))


def test_sb3_rejects_too_many_entries():
    entries = [(f"asset-{index}.txt", "") for index in range(5001)]
    with pytest.raises(ValueError, match="zu viele"):
        _read_sb3_project(_archive(entries))


def test_sb3_rejects_corrupted_archive():
    with pytest.raises(zipfile.BadZipFile):
        _read_sb3_project(b"not a zip")
