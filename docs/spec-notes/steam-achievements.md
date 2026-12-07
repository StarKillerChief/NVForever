# Steam achievements (`AddAchievement`)

Code: `crates/fnv-game/src/functions/player.rs` (`add_achievement`), `crates/fnv-game/src/game.rs`
(`Game::take_achievements`), `engine/nvforever/src/steam_achievements.rs` (the Steam side).
Probe: `tools/capture/steam_achievements.py`.

What this covers: when a script runs `AddAchievement n`, NVForever unlocks the matching
*Fallout: New Vegas* achievement on the player's Steam account, through the public Steamworks
C interface of a `steam_api64.dll` the player already has. Nothing of the original program
was read for it: the numbers come from the data files' scripts, the names from Steam itself,
the calls from Valve's public documentation and headers.

## 1. What the scripts give

[documented: GECK wiki, AddAchievement: "Unlocks the achievement with the given index";
docs/spec-notes/script-functions-catalogue.md: one integer parameter, not called on a reference]

[observed: 2026-12-07, `fnvtool script decompile --schema schemas/fnv <Data> FalloutNV.esm
DeadMoney.esm HonestHearts.esm OldWorldBlues.esm LonesomeRoad.esm GunRunnersArsenal.esm`
(14 902 units), every line containing `addachievement` collected; Steam copy of the game,
masters as Steam installs them]

- Every call takes a literal integer; no script passes a variable.
- The numbers are 1 to 75, each used at least once, no gaps, none above 75.
- By plugin: FalloutNV.esm 1-50, DeadMoney.esm 51-55, HonestHearts.esm 56-60,
  OldWorldBlues.esm 61-65, LonesomeRoad.esm 66-70, GunRunnersArsenal.esm 71-75.
- Where the calls are: effect scripts (`begin scripteffectstart`, the challenges' reward
  scripts: docs/spec-notes/challenges.md §2), quest stage result scripts (stage 100 of most
  main and side quests), dialogue result scripts (4, a companion recruited), death and
  activation blocks, and one `gamemode` script that gives 1, 2 and 3 at levels 10, 20 and 30,
  each behind its own script variable set to 1 after the call (`ten`, `twenty`, `thirty`).
- 30 is given from four stage-100 scripts (the four endings' battle quests) besides those
  quests' own number.
- 49 and 50 are also given by 21 scripts of FalloutNV.esm that count `bobbles` (10 and 20)
  [hypothesis: left over from an earlier game's bobblehead scripts and not reached in play;
  nothing here depends on it].
- A number can be given more than once in a playthrough (no script checks first); the
  script variables that guard the level ones are saved with the game.

## 2. Steam's achievements for app 22380

[observed: 2026-12-07, `python tools/capture/steam_achievements.py list --dll <Barony>\steam_api64.dll`
(committed probe), Windows 10, the Steam client running and signed in to the owner's
account, which owns the game; the probe logged `# init SteamAPI_InitSafe`,
`# accessor SteamAPI_SteamUserStats_v012`, `# RequestCurrentStats -> True`]

- `GetNumAchievements` gives 75.
- `GetAchievementName(i)` for index i = 0..74 gives `A01` .. `A75`: the letter A and the
  number i + 1 in two digits.
- Display names (key `name`) checked against the scripts, for example: A01 "New Kid"
  ("Reached 10th level."), A02 "Up and Comer" (20th), A03 "The Boss" (30th), A04 "Ol' Buddy
  Ol' Pal" ("Recruit any companion."), A30 "Hardcore", A51-A55 Dead Money's, A56-A60 Honest
  Hearts', A61-A65 Old World Blues', A66-A70 Lonesome Road's, A71-A75 Gun Runners' Arsenal's.
- `hidden` is "0" for all 75.

### The rule: script number n is Steam's `A` + n in two digits

[observed: the two lists above set side by side, 2026-12-07]

- The level script's 1, 2, 3 (levels 10, 20, 30) are A01, A02, A03 (10th, 20th, 30th level).
- 25 quest-stage calls of FalloutNV.esm name a quest whose FULL is the Steam achievement's
  name or its quest: 31 VCG01 "Ain't That a Kick in the Head" = A31; 32 VMQ01 "They Went
  That-a-Way" = A32; 33 VMQTops = A33 "Ring-a-Ding-Ding"; 34 VMQHouse8 = A34 "The House Always
  Wins"; 35 VMQ05 = A35 "For the Republic"; 36 VMQ02 = A36 "Render Unto Caesar"; 37
  VMQYesMan03 = A37 "Wild Card"; 38 VHDHouseBattle = A38 "All or Nothing"; 39 VHDLegionBattle
  = A39 "Veni, Vidi, Vici"; 40 vHDBattleController = A40 "Eureka!"; 41 VHDIndependentBattle =
  A41 "No Gods, No Masters"; 42 VMS01 = A42 "Come Fly With Me"; 43 VMSTopsTalentPool = A43
  "Talent Pool"; 44 VMS52 = A44 "Return to Sender"; 45 VMQ03b = A45 "Arizona Killer"; 46
  VMQ03a = A46 "You'll Know It When It Happens"; 47 VMS19 = A47 "G.I. Blues"; 49 VMS15 = A49
  "Volare!"; 50 VMS09a = A50 "The Legend of the Star" (`fnvtool esm inventory FalloutNV.esm`
  for the EDID and FULL).
- The add-on ranges of §1 fall on the add-ons' achievements of §2.
- So the engine maps n in 1..=75 to `format!("A{n:02}")` and gives nothing for any other n
  [design: a load order's own number outside Steam's list has no achievement to unlock; it
  is logged once].

## 3. The Steamworks calls

Sources: [documented: partner.steamgames.com/doc/api/steam_api,
/doc/api/ISteamUserStats, /doc/sdk/api, read 2026-12-07]; the flat C declarations from
`public/steam/steam_api_flat.h`, `steam_api.h`, `steam_api_common.h` of the Steamworks SDK
[documented: the copy at github.com/rlabrecque/SteamworksSDK, master, read 2026-12-07].

- The library is `steam_api64.dll` on 64-bit Windows; a game ships it "next to your
  program's executable, or in your dll search path" [documented: /doc/sdk/api]. It loads
  the running Steam client's own `steamclient` library [documented: /doc/sdk/api].
- Init must succeed before any interface is used. It fails when the Steam client is not
  running, the app ID cannot be found, Steam runs as another OS user, or the account has
  no licence for the app [documented: /doc/api/steam_api, SteamAPI_Init].
- Init entry points differ by SDK version [documented: steam_api.h]: newer headers make
  `SteamAPI_Init` an inline wrapper and export `SteamAPI_InitFlat(SteamErrMsg *)`
  (returns `ESteamAPIInitResult`, 0 = OK; `SteamErrMsg` is a 1024-byte char buffer) and
  `SteamAPI_InitSafe()` (bool, "only for backwards compat"); older libraries export
  `SteamAPI_Init()` (bool). [observed, 2026-12-07, export tables of four installed games'
  `steam_api64.dll`: Barony's and Amnesia's export `SteamAPI_InitSafe` and not
  `SteamAPI_Init`; NieR:Automata's and Dark Souls III's export both.] Tried in that order:
  InitFlat, InitSafe, Init.
- The interface: `SteamAPI_SteamUserStats_v013()` in the newer header, `_v012` in Barony's
  and Amnesia's library [observed: export tables]; NieR's and Dark Souls III's export no
  flat accessor [observed], so they cannot be used [design]. Tried: v013, then v012.
- The calls, all taking the interface pointer first [documented: steam_api_flat.h]:
  `uint32 GetNumAchievements(self)`, `const char *GetAchievementName(self, uint32)`,
  `const char *GetAchievementDisplayAttribute(self, const char *name, const char *key)` (keys
  `name`, `desc`, `hidden`), `bool GetAchievement(self, const char *name, bool *achieved)`,
  `bool SetAchievement(self, const char *name)`, `bool StoreStats(self)`, each named
  `SteamAPI_ISteamUserStats_<call>`. `bool RequestCurrentStats(self)` is "deprecated; it is no
  longer necessary to call" [documented: /doc/api/ISteamUserStats] and missing from the newer
  header, but Barony's library still exports it [observed]: it is called when present.
- `SetAchievement` unlocks in memory; `StoreStats` sends it to the server and is what shows
  the unlock notification [documented: /doc/api/ISteamUserStats]. `StoreStats` "can be rate
  limited", calls "on the order of minutes, rather than seconds" [documented: same page], so
  unlocks close together share one `StoreStats` (§4).
- `SteamAPI_RunCallbacks` is to be called often (">10Hz"), may be called from any thread,
  and runs callbacks on the calling thread [documented: /doc/api/steam_api]. `SteamAPI_Shutdown`
  "during process shutdown if possible" [documented: same].
- The app ID: `steam_appid.txt` in the working directory [documented: /doc/api/steam_api],
  which "you should not ship" [documented: /doc/sdk/api]. The probe sets the environment
  variables `SteamAppId` and `SteamGameId` to 22380 for its own process instead and Steam
  took it as app 22380 (it listed that app's achievements) [observed: the probe run of §2].
  No document read names that variable; that it works is only observed.
- The calling convention is the platform's C one (`extern "C"`; on 64-bit Windows there is
  only one) [documented: steam_api_common.h `S_API`].

## 4. What NVForever does [design unless marked]

Fábio's decisions for this feature (the owner of this fork, 2026-12-07):

1. **Run-time library, never linked, and only Valve's.** The engine looks for
   `steam_api64.dll` beside `nvforever.exe` only: never in NVForever's home folder
   (`Documents\My Games\NVForever`), where mods and mod managers write, nor through the
   Windows search path. The first time an achievement is to be sent it opens the file so no
   one can write, rename or delete it while it is checked and loaded
   (`nvf_dlss_files::open_shared_read`, as for the DLSS files), has Windows verify its
   Authenticode signature (`WinVerifyTrust`) and requires the signer's common name to be one
   Valve's copies carry, "Valve Corp." or "Valve" [observed: 2026-12-07,
   `Get-AuthenticodeSignature` on five installed games' copies, all valid:
   `nvf_dlss_files::security::STEAM_API_SIGNERS`], then loads it by full path with its own
   dependencies searched only in its folder and System32 (`LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR |
   LOAD_LIBRARY_SEARCH_SYSTEM32`). No library, a refused one, no Steam running, an account
   without the game, or a library without the entry points of §3: one line in the log and
   nothing else, for the rest of the run. NVForever ships no Steam library.
2. **Off the main thread.** The first achievement starts one worker thread; Init, the
   interface calls, `RunCallbacks` (every 100 ms while it lives) and `Shutdown` all run on
   it. The frame only moves numbers from the game to a channel: a vector `take` each frame.
3. **What is sent.** Every `AddAchievement` a script runs after the game starts or a save is
   loaded, once per run per number (the game queues a number once until the engine takes
   it; the engine keeps the set sent). Calls while co-op replays
   claimed stages stay muted, as the rest of that replay's rewards
   (docs/design/coop-shared-progress.md §3.5).
4. **A loaded save gives nothing by default.** The achievements a save already holds
   (`player.achievements`) are not sent when it is loaded, so another player's save never
   unlocks the player's own; only those earned after the load go to Steam. The setting
   *Unlock a loaded save's achievements* (off by default) sends them too, at each load.
5. **The console never turns achievements off.** Nothing the player types, and no cheat,
   clears or blocks them [design: Fábio].
6. **A setting turns it all off**: *Steam achievements*, on by default. Off, nothing is
   loaded and nothing sent; numbers met while it is off are dropped, not kept for later.
7. **Never from a test or developer run.** As with player reports (CONTRIBUTING.md, "Don't
   send player reports from development builds"): off when a test aid drives the run
   (`NVF_PLAY_TEST_*`), for player 2 of split screen, on Android, with `--data` /
   `NVFOREVER_DATA`, or with `NVF_STEAM_ACHIEVEMENTS=0`. `NVF_STEAM_ACHIEVEMENTS=1` turns it
   on for a `--data` run (testing the feature itself).
8. **Batched store.** After the first number arrives the worker waits up to one second
   for more, sets each, then calls `StoreStats` once. A failed `SetAchievement` (a name
   Steam does not know) is logged with the name.
9. **Waiting for Steam's stats.** After Init the worker calls `RequestCurrentStats` when the
   library has it and pumps `RunCallbacks` until `GetNumAchievements` is non-zero, for at most
   15 seconds; with none by then it gives up for the run [hypothesis: an older library
   needs the stats received before `SetAchievement`; the 15 s is a margin, not a measured
   time].
10. **A co-op guest's only when the player turns it on.** While this game is a guest
    (`Game::coop_guest`), the world and the scripts it runs are the host's
    (`crates/fnv-game/src/coop_story.rs`), and a host can change them. Numbers its scripts
    give are kept in the game (`player.achievements`) and queued apart
    (`Game::achievements_guest`); they go to Steam only with the setting *Achievements as a
    co-op guest* on (off by default, "turn on only with hosts you trust" [design: Fábio,
    2026-12-07]); otherwise they are dropped when taken, as a loaded save's are. The host's
    own game sends what its scripts give, guests' actions in its world included: that is
    the host's play.

## 5. What reaches the Steam calls [design]

- Only names the engine builds itself: `A` and a number 1..=75 (§2). No text from a
  script, a save, a mod or a co-op peer is passed to Steam. Other numbers are logged once
  each and dropped.
- At most 75 names a run reach the worker (each once), so a script or mod giving numbers
  in a loop cannot flood Steam or the channel; `StoreStats` runs once per batch.
- A null interface pointer, a missing export or a failed Init ends the worker before any
  interface call. Init's error text is read within its 1024-byte buffer whether or not it
  ends with a NUL.
- Steam closed, restarted or signed in to another account after Init: `SetAchievement` and
  `StoreStats` then fail and are logged ("Steam refused A…", "StoreStats failed"); nothing is
  retried and the game goes on [hypothesis: what Steam does on an account switch mid-run is
  not observed]. The worker does not start Steam again in that run.
- What the signer check leaves open: any Valve-signed library renamed `steam_api64.dll`
  passes it, an old build too (no version, name or hash is pinned, and no revocation is
  checked, as for the NGX files). Placing one needs write access to `nvforever.exe`'s own
  folder, which already lets one replace the program; mods are installed elsewhere.
- The run log's foreign-module line (`foreign_modules.rs`) leaves out only the library this
  feature loaded after its check, by its full path, while it is loaded [design]. A file of
  that name that was refused, or loaded some other way, is still named. The line is for
  crash reports; it is not what keeps a renamed library out (the signer check is).
- Co-op messages never name an achievement: no message type carries one, and a guest's game
  sends none unless its player turned that on (§4.10). A host's save or world reaching a guest does not go through
  `Game::restore`, so it sets no loaded achievements either [documented: NVForever's own code, `PendingGame`
  is made only from a save file the player loads, `engine/nvf-play/src/save.rs`].

## 6. Checked in a run

[observed: 2026-12-07, Windows 10, Steam client running and signed in to an account that owns
the game and already held A31; `nvforever.exe` of this branch (commit 5e58d61df) with a
Valve-signed `steam_api64.dll` from another installed Steam game beside it; console
`AddAchievement 31` in play]

- The run log gave, in order: the console line at 19:58:13; `steam achievements: Steam started
  as app 22380 (SteamAPI_InitSafe, SteamAPI_SteamUserStats_v012)` at 19:58:31;
  `steam achievements: unlocked A31` at 19:58:32.
- So the first unlock of a run came about 18 s after the call (loading and checking the
  library, starting the Steam API, its stats), on the worker thread; the game kept running.
  The unlock itself followed the stats by about the 1 s gather (§4.8).
- No notification was shown, the account already holding A31 [observed]; Steam showing one for
  a new unlock is [documented: /doc/api/ISteamUserStats, StoreStats], not seen here.
- The same run's foreign-module line named `steam_api64.dll` (before the change of §5 that
  leaves out the checked library).
