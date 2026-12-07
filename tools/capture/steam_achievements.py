"""Read-only probe: list a Steam app's achievements through Steam's own client.

docs/spec-notes/steam-achievements.md cites this probe's output. It starts the Steam API as
the given app (default 22380, Fallout: New Vegas), asks Steam how many achievements the app
has and prints, for each index, its API name and the display attributes "name", "desc" and
"hidden" [documented: partner.steamgames.com/doc/api/ISteamUserStats]. It never changes
anything: SetAchievement, StoreStats and the other writing calls are not even looked up.

    python tools/capture/steam_achievements.py list --dll "<a game>/steam_api64.dll"
    python tools/capture/steam_achievements.py list --dll ... --json out.json

The Steam client must be running and signed in to an account that owns the app. The library
is any 64-bit `steam_api64.dll` (Steamworks redistributable) the user already has; none is
committed. The app is chosen through the `SteamAppId` environment variable, set for this
process only, so no steam_appid.txt is written anywhere.
"""

from __future__ import annotations

import argparse
import ctypes
import json
import os
import sys
import time

APP_ID = 22380
KEYS = ("name", "desc", "hidden")
FORMAT = "fnv.steam.achievements/1"

# Exported entry points tried in order, newest SDK first (spec note §2).
INITS = ("SteamAPI_InitFlat", "SteamAPI_InitSafe", "SteamAPI_Init")
ACCESSORS = ("SteamAPI_SteamUserStats_v013", "SteamAPI_SteamUserStats_v012")


def row_line(row: dict) -> str:
    """One printed line per achievement: index, API name, then the display attributes."""
    return "\t".join([str(row["index"]), row["api"], *(row[k] for k in KEYS)])


def parse_lines(lines: list[str]) -> list[dict]:
    """The inverse of `row_line`, for reading a saved printout back."""
    rows = []
    for line in lines:
        parts = line.rstrip("\n").split("\t")
        if len(parts) != 2 + len(KEYS) or not parts[0].isdigit():
            continue
        rows.append({"index": int(parts[0]), "api": parts[1], **dict(zip(KEYS, parts[2:]))})
    return rows


def _fn(lib, name, restype, *argtypes):
    try:
        f = getattr(lib, name)
    except AttributeError:
        return None
    f.restype = restype
    f.argtypes = list(argtypes)
    return f


def read(dll: str, app: int, wait: float) -> list[dict]:
    os.environ["SteamAppId"] = str(app)
    os.environ["SteamGameId"] = str(app)
    lib = ctypes.CDLL(dll)
    init = None
    for name in INITS:
        if name == "SteamAPI_InitFlat":
            # ESteamAPIInitResult SteamAPI_InitFlat(SteamErrMsg *) ; 0 is OK, the message
            # buffer is a char[1024] (steam_api.h).
            f = _fn(lib, name, ctypes.c_int, ctypes.c_char_p)
            if f:
                buf = ctypes.create_string_buffer(1024)
                init = (name, lambda f=f, buf=buf: f(buf) == 0, buf)
                break
        else:
            f = _fn(lib, name, ctypes.c_bool)
            if f:
                init = (name, f, None)
                break
    if init is None:
        sys.exit("no Steam init entry point in " + dll)
    if not init[1]():
        msg = init[2].value.decode(errors="replace") if init[2] is not None else ""
        sys.exit(f"{init[0]} failed (is Steam running and does the account own app {app}?) {msg}")
    print(f"# init {init[0]}", file=sys.stderr)
    shutdown = _fn(lib, "SteamAPI_Shutdown", None)
    run_callbacks = _fn(lib, "SteamAPI_RunCallbacks", None)
    try:
        stats = None
        for name in ACCESSORS:
            f = _fn(lib, name, ctypes.c_void_p)
            if f:
                stats = f()
                print(f"# accessor {name}", file=sys.stderr)
                break
        if not stats:
            sys.exit("no ISteamUserStats accessor in " + dll)
        p = ctypes.c_void_p
        request = _fn(lib, "SteamAPI_ISteamUserStats_RequestCurrentStats", ctypes.c_bool, p)
        count = _fn(lib, "SteamAPI_ISteamUserStats_GetNumAchievements", ctypes.c_uint32, p)
        api_name = _fn(lib, "SteamAPI_ISteamUserStats_GetAchievementName", ctypes.c_char_p, p, ctypes.c_uint32)
        attr = _fn(lib, "SteamAPI_ISteamUserStats_GetAchievementDisplayAttribute",
                   ctypes.c_char_p, p, ctypes.c_char_p, ctypes.c_char_p)
        if request:
            print(f"# RequestCurrentStats -> {request(stats)}", file=sys.stderr)
        n = 0
        deadline = time.monotonic() + wait
        while True:
            if run_callbacks:
                run_callbacks()
            n = count(stats)
            if n or time.monotonic() > deadline:
                break
            time.sleep(0.1)
        rows = []
        for i in range(n):
            api = (api_name(stats, i) or b"").decode("utf-8", errors="replace")
            row = {"index": i, "api": api}
            for k in KEYS:
                row[k] = (attr(stats, api.encode(), k.encode()) or b"").decode("utf-8", errors="replace")
            rows.append(row)
        return rows
    finally:
        if shutdown:
            shutdown()


def main(argv=None) -> int:
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    sub = ap.add_subparsers(dest="cmd", required=True)
    ls = sub.add_parser("list", help="print every achievement of the app (read only)")
    ls.add_argument("--dll", required=True, help="path to a 64-bit steam_api64.dll")
    ls.add_argument("--app", type=int, default=APP_ID)
    ls.add_argument("--wait", type=float, default=10.0, help="seconds to wait for Steam's stats")
    ls.add_argument("--json", help="also write the rows here")
    a = ap.parse_args(argv)
    rows = read(a.dll, a.app, a.wait)
    print(f"# app {a.app}: {len(rows)} achievements")
    for row in rows:
        print(row_line(row))
    if a.json:
        with open(a.json, "w", encoding="utf-8") as f:
            json.dump({"format": FORMAT, "app": a.app, "achievements": rows}, f, indent=1, ensure_ascii=False)
    return 0


if __name__ == "__main__":
    sys.exit(main())
