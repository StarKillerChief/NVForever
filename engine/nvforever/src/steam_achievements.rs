//! Steam achievements: what scripts give with `AddAchievement` is unlocked on the player's
//! Steam account (docs/spec-notes/steam-achievements.md).
//!
//! - The game hands its numbers over ([`fnv_game::Game::take_achievements`]); a system here
//!   takes them each frame and passes the new ones to a channel (§4.2). That is all the frame
//!   does.
//! - The first one starts a worker thread that loads Steam's library at run time (never
//!   linked), only from beside `nvforever.exe` and only signed by Valve, starts the Steam API
//!   as app 22380 and unlocks; every Steam call is made there (§3, §4.1, §4.2, §4.8, §4.9). With no library, no Steam or an account without the game,
//!   it logs one line and ends; nothing else happens for the rest of the run.
//! - Three rows of the settings page: the feature on or off, whether a loaded save's
//!   achievements go too (off: only those earned after the load, §4.4), and whether those
//!   given while a co-op guest in another player's world go (off, §4.10).

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

use bevy::prelude::*;
use nvf_play::script::ScriptState;
use nvf_play::settings::{add_setting, Setting};

/// The settings page's row for the whole feature.
pub const SETTING_KEY: &str = "steam-achievements";
/// The row that also sends a loaded save's achievements.
pub const FROM_SAVES_KEY: &str = "steam-achievements-from-saves";
/// The row that also sends those given while a co-op guest.
pub const AS_GUEST_KEY: &str = "steam-achievements-as-guest";
/// `0`: never in this run; `1`: also in a `--data` run (§4.7).
pub const ENV: &str = "NVF_STEAM_ACHIEVEMENTS";
/// Fallout: New Vegas on Steam (spec §2; `fnv_install::steam`).
pub const APP_ID: u32 = 22380;
/// Steam lists 75 achievements for the app, `A01`..`A75` [observed: spec §2].
pub const COUNT: i32 = 75;
/// Steam's library on 64-bit Windows [documented: spec §3]. Other systems have none here
/// [design: the library's name there is not checked; the Windows build runs under Proton].
pub const LIBRARY: Option<&str> = if cfg!(windows) { Some("steam_api64.dll") } else { None };

/// Steam's API name for script number `n`: `A` and the number in two digits, for the 75
/// Steam lists [observed: spec §2]; none for any other number.
pub fn api_name(n: i32) -> Option<String> {
    (1..=COUNT).contains(&n).then(|| format!("A{n:02}"))
}

/// Why this run never sends (§4.7), from its environment: `env` reads a variable,
/// `test_aid` says a test aid drives the run, `player_two` that this is player 2's game of
/// split screen. `None`: it may.
pub fn forced_off(developer_data: bool, env: impl Fn(&str) -> Option<String>, test_aid: bool, player_two: bool) -> Option<&'static str> {
    let choice = env(ENV).map(|v| v.trim().to_owned());
    if choice.as_deref() == Some("0") {
        return Some("NVF_STEAM_ACHIEVEMENTS=0");
    }
    if LIBRARY.is_none() || cfg!(target_os = "android") {
        return Some("not on this system");
    }
    if test_aid {
        return Some("a test aid drives this run");
    }
    if player_two {
        return Some("player 2 of split screen");
    }
    if developer_data && choice.as_deref() != Some("1") {
        return Some("a developer or smoke run (--data; NVF_STEAM_ACHIEVEMENTS=1 to test them)");
    }
    None
}

/// Make the Steam API start as app 22380 in this process: `SteamAppId` and `SteamGameId`
/// [observed: spec §3, the probe's run], set over any value a launcher left (a non-Steam
/// shortcut's own ID). Called before any thread starts; nothing reads them without
/// Steam's library.
pub fn set_app_env() {
    if LIBRARY.is_some() {
        std::env::set_var("SteamAppId", APP_ID.to_string());
        std::env::set_var("SteamGameId", APP_ID.to_string());
    }
}

/// The two switches and this run's link to the worker.
#[derive(Resource)]
pub struct SteamAchievements {
    pub on: bool,
    pub from_saves: bool,
    pub as_guest: bool,
    /// Why this run never sends ([`forced_off`]), logged once.
    off: Option<&'static str>,
    told_off: bool,
    link: Link,
    /// The numbers handed to the worker this run, each once (§4.3).
    sent: BTreeSet<i32>,
    /// Numbers with no Steam achievement, logged once each.
    unknown: BTreeSet<i32>,
    /// The folder the library must be in: `nvforever.exe`'s (§4.1).
    dirs: Vec<PathBuf>,
}

enum Link {
    Idle,
    Running(Sender<String>),
    Gone,
}

impl SteamAchievements {
    fn new(off: Option<&'static str>, dirs: Vec<PathBuf>) -> Self {
        SteamAchievements { on: true, from_saves: false, as_guest: false, off, told_off: false, link: Link::Idle, sent: BTreeSet::new(), unknown: BTreeSet::new(), dirs }
    }

    /// The names to unlock among `ids`: on, allowed, known to Steam and not sent before.
    fn admit(&mut self, ids: Vec<i32>) -> Vec<String> {
        if !self.on || ids.is_empty() {
            return Vec::new();
        }
        if let Some(why) = self.off {
            if !std::mem::replace(&mut self.told_off, true) {
                info!("steam achievements: off ({why})");
            }
            return Vec::new();
        }
        let mut names = Vec::new();
        for n in ids {
            match api_name(n) {
                Some(name) if self.sent.insert(n) => names.push(name),
                Some(_) => {}
                None => {
                    if self.unknown.insert(n) {
                        info!("steam achievements: AddAchievement {n} has no Steam achievement (1 to {COUNT})");
                    }
                }
            }
        }
        names
    }

    fn send(&mut self, names: Vec<String>) {
        if names.is_empty() {
            return;
        }
        if matches!(self.link, Link::Idle) {
            let (tx, rx) = mpsc::channel();
            let dirs = self.dirs.clone();
            match std::thread::Builder::new().name("steam achievements".into()).spawn(move || worker(rx, &dirs)) {
                Ok(_) => self.link = Link::Running(tx),
                Err(e) => {
                    warn!("steam achievements: no worker thread ({e}); none will be sent this run");
                    self.link = Link::Gone;
                }
            }
        }
        if let Link::Running(tx) = &self.link {
            for name in names {
                if tx.send(name).is_err() {
                    // The worker ended (no Steam): it said why.
                    self.link = Link::Gone;
                    break;
                }
            }
        }
    }
}

/// Register the rows and the system. `developer_data`: `--data` / `NVFOREVER_DATA`.
pub fn add(app: &mut App, developer_data: bool) {
    let off = forced_off(
        developer_data,
        |k| std::env::var(k).ok(),
        std::env::vars_os().any(|(k, _)| k.to_str().is_some_and(nvf_play::drives_run)),
        std::env::var_os(crate::split::P2_ENV).is_some(),
    );
    // Beside the program only, never the home folder, where mods and mod managers write (§4.1).
    let exe_dir = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf));
    app.insert_resource(SteamAchievements::new(off, exe_dir.into_iter().collect()));
    add_setting(
        app,
        Setting {
            key: SETTING_KEY,
            group: "Gameplay",
            label: "Steam achievements",
            note: "On: an achievement the game gives is unlocked on your Steam account, while Steam runs and steam_api64.dll is beside NVForever. Off: none are sent.",
            switches: "",
            get: |w| w.resource::<SteamAchievements>().on,
            set: |w, on| w.resource_mut::<SteamAchievements>().on = on,
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: FROM_SAVES_KEY,
            group: "Gameplay",
            label: "Unlock a loaded save's achievements",
            note: "On: loading a save also unlocks on Steam the achievements it already holds. Off: only those earned after the load.",
            switches: "",
            get: |w| w.resource::<SteamAchievements>().from_saves,
            set: |w, on| w.resource_mut::<SteamAchievements>().from_saves = on,
            slider: None,
        },
    );
    add_setting(
        app,
        Setting {
            key: AS_GUEST_KEY,
            group: "Gameplay",
            label: "Achievements as a co-op guest",
            note: "On: what you earn in another player's co-op world also unlocks on Steam. That world is the host's: turn on only with hosts you trust.",
            switches: "",
            get: |w| w.resource::<SteamAchievements>().as_guest,
            set: |w, on| w.resource_mut::<SteamAchievements>().as_guest = on,
            slider: None,
        },
    );
    app.add_systems(Update, hand_over);
}

/// Take what the game gave this frame (dropped while the feature is off) and send the new.
fn hand_over(mut steam: ResMut<SteamAchievements>, script: Option<ResMut<ScriptState>>) {
    let Some(mut script) = script else { return };
    let pending = script.rt.as_ref().is_some_and(|rt| {
        let g = &rt.game;
        !g.achievements_out.is_empty() || !g.achievements_loaded.is_empty() || !g.achievements_guest.is_empty()
    });
    if !pending {
        return;
    }
    let Some(rt) = script.rt.as_mut() else { return };
    let ids = rt.game.take_achievements(fnv_game::AchievementSources { loaded_save: steam.on && steam.from_saves, as_guest: steam.on && steam.as_guest });
    let names = steam.admit(ids);
    steam.send(names);
}

/// How long the worker waits for Steam's stats after starting (§4.9) [hypothesis].
const STATS_WAIT: Duration = Duration::from_secs(15);
/// How long it gathers unlocks before one `StoreStats` (§4.8) [design].
const GATHER: Duration = Duration::from_secs(1);
/// How often it pumps `RunCallbacks` [documented: ">10Hz", spec §3].
/// The library this run loaded after its Valve signature was checked, from just before
/// Windows loads it until it is freed. The run log's foreign-module line leaves out only
/// this file (foreign_modules.rs): another file of the same name, or one loaded some other
/// way, is still named [design: the line is for reports; it is not what keeps a renamed
/// DLL out, the signature check is].
static CHECKED: std::sync::Mutex<Option<PathBuf>> = std::sync::Mutex::new(None);

/// The library loaded after its signature check ([`CHECKED`]), while loaded.
pub fn checked_library() -> Option<PathBuf> {
    CHECKED.lock().ok()?.clone()
}

#[cfg_attr(not(windows), allow(dead_code))]
fn set_checked(path: Option<&Path>) {
    if let Ok(mut c) = CHECKED.lock() {
        *c = path.map(Path::to_path_buf);
    }
}

const TICK: Duration = Duration::from_millis(100);

fn worker(rx: Receiver<String>, dirs: &[PathBuf]) {
    let steam = match ffi::Steam::open(dirs) {
        Ok(s) => s,
        Err(e) => {
            info!("steam achievements: {e}; none will be sent this run");
            return;
        }
    };
    info!("steam achievements: Steam started as app {APP_ID} ({})", steam.how);
    if !steam.wait_for_stats(STATS_WAIT) {
        info!("steam achievements: Steam gave no achievements for app {APP_ID}; none will be sent this run");
        return;
    }
    loop {
        match rx.recv_timeout(TICK) {
            Ok(first) => {
                let mut batch = vec![first];
                let until = Instant::now() + GATHER;
                while let Some(left) = until.checked_duration_since(Instant::now()) {
                    match rx.recv_timeout(left) {
                        Ok(name) => batch.push(name),
                        Err(_) => break,
                    }
                }
                steam.unlock(&batch);
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => break,
        }
        steam.run_callbacks();
    }
}

/// The Steamworks flat C interface, looked up by name [documented: spec §3].
mod ffi {
    use std::ffi::{c_char, c_int, c_void, CStr, CString};
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use bevy::log::{info, warn};

    type BoolFn = unsafe extern "C" fn() -> bool;
    type InitFlatFn = unsafe extern "C" fn(*mut c_char) -> c_int;
    type VoidFn = unsafe extern "C" fn();
    type StatsFn = unsafe extern "C" fn() -> *mut c_void;
    type SelfBoolFn = unsafe extern "C" fn(*mut c_void) -> bool;
    type CountFn = unsafe extern "C" fn(*mut c_void) -> u32;
    type NameBoolFn = unsafe extern "C" fn(*mut c_void, *const c_char) -> bool;

    /// Init entry points, newest SDK first [documented and observed: spec §3].
    const INITS: [&CStr; 3] = [c"SteamAPI_InitFlat", c"SteamAPI_InitSafe", c"SteamAPI_Init"];
    /// The ISteamUserStats accessors [observed: spec §3].
    const ACCESSORS: [&CStr; 2] = [c"SteamAPI_SteamUserStats_v013", c"SteamAPI_SteamUserStats_v012"];
    const COUNT_FN: &CStr = c"SteamAPI_ISteamUserStats_GetNumAchievements";
    const SET_FN: &CStr = c"SteamAPI_ISteamUserStats_SetAchievement";
    const STORE_FN: &CStr = c"SteamAPI_ISteamUserStats_StoreStats";
    /// `SteamErrMsg`: a char[1024] [documented: steam_api.h].
    const ERR_LEN: usize = 1024;

    pub(super) struct Steam {
        pub how: String,
        stats: *mut c_void,
        count: CountFn,
        set: NameBoolFn,
        store: SelfBoolFn,
        run_callbacks: Option<VoidFn>,
        shutdown: Option<VoidFn>,
        // [design] Kept loaded while any function pointer above is used, until after Shutdown
        // (fields drop after `Drop::drop`).
        _module: module::Module,
    }

    /// Loading the library (spec §4.1).
    #[cfg(windows)]
    mod module {
        use std::ffi::CStr;
        use std::fs::File;
        use std::os::windows::ffi::OsStrExt;
        use std::path::Path;

        use windows_sys::Win32::Foundation::{FreeLibrary, HMODULE};
        use windows_sys::Win32::System::LibraryLoader::{GetModuleFileNameW, GetProcAddress, LoadLibraryExW, LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32};

        pub(crate) struct Module {
            handle: HMODULE,
            /// The file checked, held open while loaded so it cannot be written, renamed or
            /// deleted in between (`nvf_dlss_files::open_shared_read`).
            _checked: File,
        }

        impl Module {
            /// `path` (a full path) opened so no one can change it, its signature checked as
            /// Valve's, then loaded by that path with its own imports searched only in its
            /// folder and System32 [documented: Microsoft Learn, "LoadLibraryExW function",
            /// LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR, LOAD_LIBRARY_SEARCH_SYSTEM32]; refused when the
            /// module Windows gives back is not that file.
            pub(crate) fn load(path: &Path) -> Result<Module, String> {
                let file = nvf_dlss_files::open_shared_read(path).map_err(|e| format!("{} could not be opened for its check ({e})", path.display()))?;
                nvf_dlss_files::security::check_steam_api(path, &file).map_err(|e| format!("{} was refused: {e}", path.display()))?;
                let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
                // Before loading, so the foreign-module line never sees it loaded but unnamed.
                super::super::set_checked(Some(path));
                // SAFETY: a NUL-terminated full path to a file Windows verified as signed by
                // Valve, held open; loading runs its initialiser.
                let handle = unsafe { LoadLibraryExW(wide.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_DLL_LOAD_DIR | LOAD_LIBRARY_SEARCH_SYSTEM32) };
                if handle.is_null() {
                    super::super::set_checked(None);
                    return Err(format!("{} could not be loaded ({})", path.display(), std::io::Error::last_os_error()));
                }
                let module = Module { handle, _checked: file };
                let mut name = [0u16; 1024];
                // SAFETY: the buffer and its length in characters.
                let n = unsafe { GetModuleFileNameW(handle, name.as_mut_ptr(), name.len() as u32) } as usize;
                let loaded = String::from_utf16_lossy(&name[..n.min(name.len())]);
                if !loaded.eq_ignore_ascii_case(&path.to_string_lossy()) {
                    // Dropping `module` frees it.
                    return Err(format!("Windows gave {loaded} for {}; refused", path.display()));
                }
                Ok(module)
            }

            /// The export `sym` as a function pointer of type `F`.
            ///
            /// # Safety
            /// `F` must be the export's real signature, an `extern "C"` function pointer.
            pub(crate) unsafe fn get<F: Copy>(&self, sym: &CStr) -> Option<F> {
                assert_eq!(std::mem::size_of::<F>(), std::mem::size_of::<usize>());
                // SAFETY: a NUL-terminated name, this loaded module.
                let f = unsafe { GetProcAddress(self.handle, sym.as_ptr().cast()) }?;
                // SAFETY: one function pointer for another of the same size; the caller
                // names the real signature (on 64-bit Windows "system" is the C convention).
                Some(unsafe { std::mem::transmute_copy(&f) })
            }
        }

        impl Drop for Module {
            fn drop(&mut self) {
                // SAFETY: the handle LoadLibraryExW gave, freed once.
                unsafe { FreeLibrary(self.handle) };
                super::super::set_checked(None);
            }
        }
    }

    #[cfg(not(windows))]
    mod module {
        use std::ffi::CStr;
        use std::path::Path;

        pub(crate) struct Module;

        impl Module {
            pub(crate) fn load(_: &Path) -> Result<Module, String> {
                Err("not on this system".into())
            }

            /// # Safety
            /// Never returns a pointer.
            pub(crate) unsafe fn get<F: Copy>(&self, _: &CStr) -> Option<F> {
                None
            }
        }
    }

    fn name(sym: &CStr) -> &str {
        sym.to_str().unwrap_or("?")
    }

    impl Steam {
        pub(super) fn open(dirs: &[PathBuf]) -> Result<Steam, String> {
            let file = super::LIBRARY.ok_or("not on this system")?;
            let path = dirs.iter().map(|d| d.join(file)).find(|p| p.is_file()).ok_or_else(|| format!("no {file} beside nvforever.exe"))?;
            let module = module::Module::load(&path)?;
            // SAFETY: [documented: spec §3] Steam's own library, checked as Valve's and loaded
            // by full path; its exports are looked up by the names and C signatures of
            // steam_api_flat.h and steam_api.h, and every pointer is used only while
            // `_module` keeps it loaded.
            unsafe {
                let mut how = None;
                for sym in INITS {
                    let ok = if sym == INITS[0] {
                        let Some(init) = module.get::<InitFlatFn>(sym) else { continue };
                        let mut err = [0u8; ERR_LEN];
                        let r = init(err.as_mut_ptr().cast::<c_char>());
                        if r != 0 {
                            // Read within the buffer, whether or not Steam ended it with a NUL.
                            let msg = CStr::from_bytes_until_nul(&err).map_or_else(|_| String::from_utf8_lossy(&err).into_owned(), |m| m.to_string_lossy().into_owned());
                            return Err(format!("Steam did not start (SteamAPI_InitFlat {r}: {msg}; is Steam running and does this account own the game?)"));
                        }
                        true
                    } else {
                        let Some(init) = module.get::<BoolFn>(sym) else { continue };
                        init()
                    };
                    if !ok {
                        return Err(format!("Steam did not start ({} failed; is Steam running and does this account own the game?)", name(sym)));
                    }
                    how = Some(name(sym).to_owned());
                    break;
                }
                let how = how.ok_or_else(|| format!("{} has no Steam init entry point", path.display()))?;
                let shutdown = module.get::<VoidFn>(c"SteamAPI_Shutdown");
                let run_callbacks = module.get::<VoidFn>(c"SteamAPI_RunCallbacks");
                let close = |why: String| {
                    if let Some(f) = shutdown {
                        f();
                    }
                    why
                };
                let Some((accessor, stats)) = ACCESSORS.iter().find_map(|sym| module.get::<StatsFn>(sym).map(|f| (name(sym), f()))) else {
                    return Err(close(format!("{} has no ISteamUserStats accessor (v013 or v012)", path.display())));
                };
                if stats.is_null() {
                    return Err(close(format!("{accessor} gave no interface")));
                }
                let missing = |sym: &CStr| close(format!("{} has no {}", path.display(), name(sym)));
                let Some(count) = module.get::<CountFn>(COUNT_FN) else { return Err(missing(COUNT_FN)) };
                let Some(set) = module.get::<NameBoolFn>(SET_FN) else { return Err(missing(SET_FN)) };
                let Some(store) = module.get::<SelfBoolFn>(STORE_FN) else { return Err(missing(STORE_FN)) };
                // Deprecated and gone from newer headers; called where the library has it.
                if let Some(request) = module.get::<SelfBoolFn>(c"SteamAPI_ISteamUserStats_RequestCurrentStats") {
                    request(stats);
                }
                Ok(Steam { how: format!("{how}, {accessor}"), stats, count, set, store, run_callbacks, shutdown, _module: module })
            }
        }

        pub(super) fn run_callbacks(&self) {
            if let Some(f) = self.run_callbacks {
                // SAFETY: [documented: spec §3] may be called from any thread; Steam is started.
                unsafe { f() };
            }
        }

        /// Pump callbacks until Steam lists the app's achievements, for at most `wait`.
        pub(super) fn wait_for_stats(&self, wait: Duration) -> bool {
            let until = Instant::now() + wait;
            loop {
                self.run_callbacks();
                // SAFETY: [documented: spec §3] the interface pointer of this started API.
                if unsafe { (self.count)(self.stats) } > 0 {
                    return true;
                }
                if Instant::now() >= until {
                    return false;
                }
                std::thread::sleep(super::TICK);
            }
        }

        pub(super) fn unlock(&self, names: &[String]) {
            let mut set = Vec::new();
            for n in names {
                let Ok(c) = CString::new(n.as_str()) else { continue };
                // SAFETY: [documented: spec §3] a NUL-terminated name, the started API's interface.
                if unsafe { (self.set)(self.stats, c.as_ptr()) } {
                    set.push(n.as_str());
                } else {
                    warn!("steam achievements: Steam refused {n}");
                }
            }
            if set.is_empty() {
                return;
            }
            // SAFETY: as above.
            let stored = unsafe { (self.store)(self.stats) };
            info!("steam achievements: unlocked {}{}", set.join(", "), if stored { "" } else { " (StoreStats failed; Steam stores again on exit)" });
        }
    }

    impl Drop for Steam {
        fn drop(&mut self) {
            if let Some(f) = self.shutdown {
                // SAFETY: [documented: spec §3] once, after the last call, before `_module` drops.
                unsafe { f() };
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_numbers_name_steam_achievements() {
        assert_eq!(api_name(1).as_deref(), Some("A01"));
        assert_eq!(api_name(9).as_deref(), Some("A09"));
        assert_eq!(api_name(75).as_deref(), Some("A75"));
        assert_eq!(api_name(0), None);
        assert_eq!(api_name(76), None);
        assert_eq!(api_name(-4), None);
    }

    fn env(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |k| pairs.iter().find(|(n, _)| *n == k).map(|(_, v)| v.to_string())
    }

    #[test]
    fn test_and_developer_runs_never_send() {
        if LIBRARY.is_none() {
            assert_eq!(forced_off(false, env(&[]), false, false), Some("not on this system"));
            return;
        }
        assert_eq!(forced_off(false, env(&[]), false, false), None);
        assert!(forced_off(true, env(&[]), false, false).is_some());
        assert_eq!(forced_off(true, env(&[(ENV, "1")]), false, false), None);
        assert!(forced_off(false, env(&[(ENV, "0")]), false, false).is_some());
        assert!(forced_off(false, env(&[(ENV, "1")]), true, false).is_some(), "a test aid wins over =1");
        assert!(forced_off(false, env(&[]), false, true).is_some());
    }

    #[test]
    fn each_known_number_once_and_nothing_while_off() {
        let mut s = SteamAchievements::new(None, Vec::new());
        assert_eq!(s.admit(vec![4, 31, 4, 0, 99]), ["A04", "A31"]);
        assert_eq!(s.admit(vec![31, 2]), ["A02"]);
        s.on = false;
        assert!(s.admit(vec![5]).is_empty());
        s.on = true;
        assert_eq!(s.admit(vec![5]), ["A05"], "dropped while off, not remembered as sent");
        let mut test_run = SteamAchievements::new(Some("a test aid drives this run"), Vec::new());
        assert!(test_run.admit(vec![1]).is_empty());
    }

    /// A file of the library's name that Valve did not sign is never loaded (§4.1).
    #[cfg(windows)]
    #[test]
    fn an_unsigned_library_is_refused() {
        let dir = std::env::temp_dir().join(format!("nvf-steam-unsigned-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("steam_api64.dll"), b"MZ: not Valve's").unwrap();
        let e = ffi::Steam::open(std::slice::from_ref(&dir)).err().expect("refused");
        let _ = std::fs::remove_dir_all(&dir);
        assert!(e.contains("was refused"), "{e}");
    }

    #[test]
    fn no_library_means_no_steam() {
        let dir = std::env::temp_dir().join(format!("nvf-steam-none-{}", std::process::id()));
        let e = ffi::Steam::open(&[dir]).err().expect("no library there");
        assert!(e.contains("no ") || e.contains("not on this system"), "{e}");
    }
}
