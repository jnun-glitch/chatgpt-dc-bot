import json
import sys
import zipfile
from pathlib import Path

import pytest

BOT_DIR = Path(__file__).resolve().parents[1] / "_inner_bot"
if str(BOT_DIR) not in sys.path:
    sys.path.insert(0, str(BOT_DIR))

from cogs.resourcepacks import _extract_zip_secure, _is_child_path, _validate_zip  # noqa: E402


def _write_zip(path, entries):
    with zipfile.ZipFile(path, "w", compression=zipfile.ZIP_DEFLATED) as archive:
        for name, value in entries:
            archive.writestr(name, value)


def test_resourcepack_extracts_nested_entries_from_exact_zip_members(tmp_path):
    source = tmp_path / "pack.zip"
    target = tmp_path / "output"
    _write_zip(source, [
        ("pack/", ""),
        ("pack/pack.mcmeta", json.dumps({"pack": {"pack_format": 1}})),
        ("pack/assets/example.txt", "content"),
    ])

    analysis = _validate_zip(source)
    assert analysis["prefix"] == "pack/"
    _extract_zip_secure(source, target, analysis["prefix"])

    assert (target / "pack.mcmeta").is_file()
    assert (target / "assets" / "example.txt").read_text(encoding="utf-8") == "content"


@pytest.mark.parametrize("name", ["../escape.txt", "C:/escape.txt", "pack/file.txt:stream"])
def test_resourcepack_rejects_traversal_and_windows_special_paths(tmp_path, name):
    source = tmp_path / "unsafe.zip"
    _write_zip(source, [(name, "bad")])

    with pytest.raises(ValueError, match="Unsicherer ZIP-Pfad"):
        _validate_zip(source)


def test_pack_delete_path_must_be_strictly_inside_library(tmp_path):
    root = tmp_path / "resourcepacks"
    root.mkdir()
    child = root / "example"
    child.mkdir()

    assert _is_child_path(child, root)
    assert not _is_child_path(root, root)
    assert not _is_child_path(tmp_path / "resourcepacks-elsewhere", root)
