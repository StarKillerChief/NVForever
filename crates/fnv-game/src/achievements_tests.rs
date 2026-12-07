//! `AddAchievement` hands its numbers to the engine, and a loaded save's achievements are
//! kept apart (docs/spec-notes/steam-achievements.md §4).
use crate::common::*;
use crate::game::{GameConfig, GameSnapshot, RunCtx};
use crate::{AchievementSources, Game, GameData};
use fnv_esm::{LoadOrder, Plugin, Schema};
use fnv_script::FunctionTable;
use fnv_sim::{FormId, FormStore, RefTable, SimConfig, World};

const OWN: AchievementSources = AchievementSources { loaded_save: false, as_guest: false };
const ALL: AchievementSources = AchievementSources { loaded_save: true, as_guest: true };

struct Fixture {
    data: GameData,
    forms: FormStore,
    refs: RefTable,
}

fn fixture() -> Fixture {
    let bytes = [tes4(), top(b"NPC_", &record(b"NPC_", 0, FormId::PLAYER_BASE.0, &[sub(b"EDID", z("Player"))]))].concat();
    let plugins = vec![Plugin::parse(&bytes, "AchievementBase.esm".into()).unwrap()];
    let lo = LoadOrder::new(&plugins).unwrap();
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas");
    let schema = Schema::load_dir(root.join("fnv")).unwrap();
    let path = root.join("script/functions.json");
    let catalogue = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
    let forms = FormStore::build(&lo, &schema);
    let refs = RefTable::build(&lo, &schema);
    let data = GameData::build(&lo, &schema, FunctionTable::load(&path).unwrap(), &catalogue, &refs);
    Fixture { data, forms, refs }
}

fn game(f: &Fixture) -> Game<'_> {
    Game::new(&f.data, World::new(&f.forms, &f.refs, SimConfig::default()), GameConfig { strict: true, ..Default::default() })
}

fn run(g: &mut Game<'_>, body: &str) {
    g.run_query(&format!("ref empty\nBegin Function {{}}\n{body}\nEnd\n"), RunCtx::default()).unwrap_or_else(|e| panic!("{body}: {e}"));
}

fn reload<'a>(f: &'a Fixture, g: &Game<'_>) -> Game<'a> {
    let bytes = serde_json::to_vec(&g.checked_snapshot().unwrap()).unwrap();
    let saved: GameSnapshot = serde_json::from_slice(&bytes).unwrap();
    let world = World::restore(&f.forms, &f.refs, &saved.sim).unwrap();
    Game::restore(&f.data, world, g.cfg, &saved).unwrap()
}

#[test]
fn every_call_is_handed_over_once() {
    let f = fixture();
    let mut g = game(&f);
    assert!(g.take_achievements(ALL).is_empty(), "a new game holds none");
    run(&mut g, "AddAchievement 4\nAddAchievement 31\nAddAchievement 4");
    assert_eq!(g.take_achievements(OWN), [4, 31], "a number given twice in a frame goes once");
    run(&mut g, "AddAchievement 4");
    assert_eq!(g.take_achievements(OWN), [4], "and again after it was taken: the engine sends it once per run");
    assert!(g.take_achievements(OWN).is_empty());
    assert_eq!(g.player.achievements.iter().copied().collect::<Vec<_>>(), [4, 31]);
}

#[test]
fn coop_replay_gives_none() {
    let f = fixture();
    let mut g = game(&f);
    g.coop_replaying = true;
    run(&mut g, "AddAchievement 7");
    g.coop_replaying = false;
    assert!(g.take_achievements(ALL).is_empty());
    assert!(g.player.achievements.is_empty());
}

#[test]
fn a_coop_guest_gives_only_when_asked() {
    // The host's world and scripts: a host could make them give anything (§4.10).
    let f = fixture();
    let mut g = game(&f);
    g.coop_guest = true;
    run(&mut g, "AddAchievement 31");
    assert!(g.take_achievements(OWN).is_empty(), "off by default");
    assert!(g.player.achievements.contains(&31), "still recorded in the game");
    run(&mut g, "AddAchievement 32
AddAchievement 32");
    g.coop_guest = false;
    run(&mut g, "AddAchievement 4");
    let as_guest = AchievementSources { as_guest: true, ..OWN };
    assert_eq!(g.take_achievements(as_guest), [32, 4], "asked: the guest's, once, then the own");
    assert!(g.take_achievements(ALL).is_empty(), "dropped or taken once, not kept for later");
}

#[test]
fn a_loaded_save_gives_nothing_unless_asked() {
    let f = fixture();
    let mut g = game(&f);
    run(&mut g, "AddAchievement 1\nAddAchievement 51");
    // What was not taken before the save is not in it: the outbox is not saved.
    let mut back = reload(&f, &g);
    assert!(back.take_achievements(OWN).is_empty(), "by default the save's own are dropped");
    run(&mut back, "AddAchievement 2");
    assert_eq!(back.take_achievements(ALL), [2], "dropped once, not held for later");
    assert_eq!(back.player.achievements.iter().copied().collect::<Vec<_>>(), [1, 2, 51]);

    let mut again = reload(&f, &g);
    run(&mut again, "AddAchievement 2");
    assert_eq!(again.take_achievements(ALL), [1, 51, 2], "opted in: the save's, then the new");
    assert!(again.take_achievements(ALL).is_empty());
}
