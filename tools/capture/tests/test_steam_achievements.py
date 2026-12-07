"""Tests for steam_achievements.py, the read-only Steam probe, with no Steam and no library.

Run from the repo root:

    python3 -m unittest discover -s tools/capture/tests -v
"""
import os
import re
import sys
import unittest

CAPTURE_DIR = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
sys.path.insert(0, CAPTURE_DIR)

import steam_achievements as sa  # noqa: E402

READ_ONLY = {
    "SteamAPI_ISteamUserStats_RequestCurrentStats",
    "SteamAPI_ISteamUserStats_GetNumAchievements",
    "SteamAPI_ISteamUserStats_GetAchievementName",
    "SteamAPI_ISteamUserStats_GetAchievementDisplayAttribute",
}


class Lines(unittest.TestCase):
    def test_a_printed_row_reads_back(self):
        row = {"index": 3, "api": "X04", "name": "Made-up name", "desc": "Made up, with a comma.", "hidden": "0"}
        self.assertEqual(sa.parse_lines(["# app 1: 1 achievements", sa.row_line(row)]), [row])

    def test_other_lines_are_skipped(self):
        self.assertEqual(sa.parse_lines(["# init SteamAPI_InitSafe", "", "x\ty"]), [])


class ReadOnly(unittest.TestCase):
    def test_the_probe_looks_up_no_writing_call(self):
        with open(sa.__file__, encoding="utf-8") as f:
            code = f.read()
        looked_up = set(re.findall(r'"(SteamAPI_ISteamUserStats_\w+)"', code))
        self.assertTrue(looked_up)
        self.assertLessEqual(looked_up, READ_ONLY)


if __name__ == "__main__":
    unittest.main()
