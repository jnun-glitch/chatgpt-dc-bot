import sys
import zipfile
from pathlib import Path

import pytest

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs.schematics import _safe_extract  # noqa: E402


def _write_zip(path, entries):
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, value in entries:
            archive.writestr(name, value)


def test_nested_zip_entries_are_opened_and_flattened_by_original_entry(tmp_path):
    source = tmp_path / "nested.zip"
    target = tmp_path / "output"
    _write_zip(source, [("folder/project.txt", "project"), ("other/readme.md", "readme")])

    extracted = _safe_extract(source, target)

    assert extracted == ["project.txt", "readme.md"]
    assert (target / "project.txt").read_text(encoding="utf-8") == "project"
    assert (target / "readme.md").read_text(encoding="utf-8") == "readme"


def test_zip_slip_and_flattened_name_collisions_are_rejected(tmp_path):
    source = tmp_path / "unsafe.zip"
    _write_zip(source, [("../../outside.txt", "bad")])
    with pytest.raises(ValueError):
        _safe_extract(source, tmp_path / "unsafe-output")

    _write_zip(source, [("first/same.txt", "one"), ("second/same.txt", "two")])
    with pytest.raises(ValueError, match="Doppelte"):
        _safe_extract(source, tmp_path / "duplicate-output")


def test_failed_extraction_does_not_remove_existing_directory(tmp_path):
    source = tmp_path / "valid.zip"
    target = tmp_path / "existing-output"
    _write_zip(source, [("file.txt", "new")])
    target.mkdir()
    sentinel = target / "keep.txt"
    sentinel.write_text("existing", encoding="utf-8")

    with pytest.raises(FileExistsError):
        _safe_extract(source, target)

    assert sentinel.read_text(encoding="utf-8") == "existing"
