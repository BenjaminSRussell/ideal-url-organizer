"""Regression (run-and-use pass, 2026-12-08): method 4 file names from URL path segments.

A NUL (or other control character) in a path made the save fail on Windows; names such as 'con' are Windows
device names. Both now produce a safe, writable name. The Rust organizer uses the same rule.
"""
from pathlib import Path

from src.organizers.method_04_by_path_structure import ByPathStructureOrganizer


def _org(tmp_path):
    return ByPathStructureOrganizer(Path(tmp_path))


def test_control_characters_and_forbidden_characters_are_replaced(tmp_path):
    name = _org(tmp_path).safe_filename("a\x00ctl")
    assert name == "a_ctl.jsonl"
    name = _org(tmp_path).safe_filename('x*y?z|"w' + chr(92) + 'v:u')
    assert name == "x_y_z__w_v_u.jsonl"


def test_windows_device_names_get_a_prefix(tmp_path):
    assert _org(tmp_path).safe_filename("con") == "_con.jsonl"
    assert _org(tmp_path).safe_filename("LPT1") == "_LPT1.jsonl"
    assert _org(tmp_path).safe_filename("console") == "console.jsonl"


def test_ordinary_names_are_unchanged(tmp_path):
    assert _org(tmp_path).safe_filename("docs") == "docs.jsonl"
    assert _org(tmp_path).safe_filename("a.b<c>") == "a_bc.jsonl"
