//! Battle results for replays that were left before the battle ended (they have no results block).
//!
//! The game keeps the results of recent battles in `%APPDATA%\Wargaming.net\WorldOfTanks\battle_results`
//! as pickled positional lists: no field names, only a layout checksum as the first entry. We
//! 1. archive those files (the game deletes old ones),
//! 2. learn the field names per checksum by pairing files with replays that do have a results block
//!    for the same battle (same values in the same places), and
//! 3. rebuild a results block (`common`, `players`, `vehicles`) for replays without one.
//! Nothing is hard-coded, so new game versions are learned the same way.
//!
//! Layouts computed from the game's own scripts (`gamedata::battle_layouts`, R9) come first: with
//! those, a results file is decoded without any learning; learned layouts are the fallback.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};

use super::pickle::{self, Py};
use crate::gamedata::battle_layouts::Layouts;

/// The game's results cache folders (one per account).
fn game_dirs() -> Vec<PathBuf> {
    let Some(appdata) = std::env::var_os("APPDATA") else { return Vec::new() };
    let root = PathBuf::from(appdata).join("Wargaming.net").join("WorldOfTanks").join("battle_results");
    std::fs::read_dir(root).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.is_dir()).collect()
}

fn archive_dir() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("battle_results"))
}

fn fields_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("results-fields.json"))
}

/// Copy result files the archive doesn't have yet (named `<arenaUniqueID>.dat`); returns how many.
pub fn archive_new() -> usize {
    let mut n = 0;
    let Some(dst) = archive_dir() else { return 0 };
    let _ = std::fs::create_dir_all(&dst);
    for dir in game_dirs() {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "dat") {
                if let Some(name) = p.file_name() {
                    let to = dst.join(name);
                    if !to.exists() && std::fs::copy(&p, &to).is_ok() {
                        n += 1;
                    }
                }
            }
        }
    }
    n
}

/// Learn from the replays in `dir` that may belong to archived results not learned from yet
/// (replays written around the same time).
pub fn learn_from_folder(dir: &Path) {
    let Some(archive) = archive_dir() else { return };
    let l = load_learned();
    let pending: Vec<std::time::SystemTime> = std::fs::read_dir(&archive)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().file_stem().and_then(|s| s.to_str()).and_then(|s| s.parse::<i64>().ok()).is_some_and(|a| !l.used.contains(&a)))
        .filter_map(|e| e.metadata().ok()?.modified().ok())
        .collect();
    let Some(oldest) = pending.iter().min().copied() else { return };
    let since = oldest - std::time::Duration::from_secs(6 * 3600);
    let results: Vec<Value> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "wotreplay"))
        .filter(|e| e.metadata().ok().and_then(|m| m.modified().ok()).is_some_and(|m| m >= since))
        .filter_map(|e| super::file::ReplayFile::open(&e.path()).ok()?.results()?.get(0).cloned())
        .collect();
    learn(&results);
}

/// One cached results file, split into its positional sections.
struct Dat {
    arena: i64,
    common: Vec<Py>,
    /// account id -> list
    players: Vec<(i64, Vec<Py>)>,
    /// vehicle id -> list
    vehicles: Vec<(i64, Vec<Py>)>,
}

fn inflate(b: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    flate2::read::ZlibDecoder::new(b).read_to_end(&mut out).ok()?;
    Some(out)
}

fn list(p: &Py) -> Vec<Py> {
    match p {
        Py::List(l) => l.clone(),
        _ => Vec::new(),
    }
}

fn parse_dat(bytes: &[u8]) -> Option<Dat> {
    // (version, (arenaUniqueID, zlib(personal common), zlib(personal), zlib((common, players, vehicles, avatars))))
    let outer = pickle::loads(bytes)?;
    let inner = outer.items().get(1)?;
    let arena = inner.items().first()?.int();
    let raw = match inner.items().get(3)? {
        Py::Bytes(b) => b.clone(),
        Py::Str(s) => s.as_bytes().to_vec(),
        _ => return None,
    };
    let main = pickle::loads(&inflate(&raw)?)?;
    let parts = main.items();
    let common = list(parts.first()?);
    let dict = |p: &Py| match p {
        Py::Dict(d) => d.clone(),
        _ => Vec::new(),
    };
    let players = dict(parts.get(1)?).into_iter().map(|(k, v)| (k.int(), list(&v))).collect();
    let vehicles = dict(parts.get(2)?)
        .into_iter()
        .filter_map(|(k, v)| {
            // vehicle id -> {typeCompDescr: list}
            let first = dict(&v).into_iter().next()?.1;
            Some((k.int(), list(&first)))
        })
        .collect();
    Some(Dat { arena, common, players, vehicles })
}

fn read_dat(p: &Path) -> Option<Dat> {
    parse_dat(&std::fs::read(p).ok()?)
}

/// checksum -> field name per position (None = not known).
type Fields = HashMap<String, Vec<Option<String>>>;

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Learned {
    fields: Fields,
    /// layout -> field -> value an empty (None) entry stands for (e.g. deathReason -1 = alive).
    defaults: HashMap<String, HashMap<String, Value>>,
    /// Battles already used for learning.
    used: HashSet<i64>,
}

fn load_learned() -> Learned {
    fields_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_learned(l: &Learned) {
    if let (Some(p), Ok(b)) = (fields_path(), serde_json::to_vec(l)) {
        let _ = std::fs::write(p, b);
    }
}

fn is_default(v: &Value) -> bool {
    match v {
        Value::Null => true,
        Value::Bool(b) => !b,
        Value::Number(n) => n.as_f64() == Some(0.0),
        Value::String(s) => s.is_empty(),
        Value::Array(a) => a.is_empty(),
        Value::Object(o) => o.is_empty(),
    }
}

/// Could the (non-empty) pickled value `p` be the JSON value `v`?
/// Returns Some(informative) or None for a mismatch.
fn matches(p: &Py, v: &Value) -> Option<bool> {
    match p {
        Py::None => is_default(v).then_some(false),
        Py::Bool(b) => (v.as_bool() == Some(*b) || v.as_i64() == Some(*b as i64)).then_some(true),
        Py::Int(i) => (v.as_i64() == Some(*i) || v.as_bool().map(|b| b as i64) == Some(*i) || v.as_f64() == Some(*i as f64)).then_some(*i != 0),
        Py::Float(f) => v.as_f64().filter(|x| (x - f).abs() < 1e-6 * f.abs().max(1.0)).map(|_| *f != 0.0),
        Py::Str(s) => (v.as_str() == Some(s.as_str())).then_some(!s.is_empty()),
        Py::List(l) => (v.as_array().map(|a| a.len()) == Some(l.len()) || v.as_object().map(|o| o.len()) == Some(l.len())).then_some(false),
        Py::Dict(d) => (v.as_object().map(|o| o.len()) == Some(d.len())).then_some(false),
        Py::Opaque | Py::Bytes(_) => Some(false),
    }
}

/// Name each position from (list, object) samples of one layout.
fn learn_layout(samples: &[(&[Py], &Map<String, Value>)], known: &mut Vec<Option<String>>, defaults: &mut HashMap<String, Value>) {
    let Some(len) = samples.iter().map(|s| s.0.len()).max() else { return };
    known.resize(len, None);
    let keys: Vec<&String> = samples[0].1.keys().collect();
    let mut cands: Vec<Vec<&String>> = vec![Vec::new(); len];
    for i in 1..len {
        if known[i].is_some() {
            continue;
        }
        cands[i] = keys
            .iter()
            .copied()
            .filter(|k| {
                let mut informative = false;
                // An empty entry is the field's default: whatever value, but always the same one.
                let mut default: Option<&Value> = None;
                for (l, o) in samples {
                    match (l.get(i), o.get(k.as_str())) {
                        (Some(Py::None), Some(v)) => match default {
                            Some(d) if d != v => return false,
                            _ => default = Some(v),
                        },
                        (Some(p), Some(v)) => match matches(p, v) {
                            Some(inf) => informative |= inf || default.is_some_and(|d| d != v),
                            None => return false,
                        },
                        (Some(Py::None), None) | (None, _) => {}
                        _ => return false,
                    }
                }
                informative
            })
            .collect();
    }
    let taken: HashSet<String> = known.iter().flatten().cloned().collect();
    for c in cands.iter_mut() {
        c.retain(|k| !taken.contains(*k));
    }
    // Positions with exactly one candidate fix that name; repeat until nothing changes.
    loop {
        let mut changed = false;
        for i in 0..len {
            if cands[i].len() == 1 {
                let k = cands[i][0].clone();
                // Remember what an empty entry means for this field.
                if let Some(v) = samples.iter().find(|(l, _)| matches!(l.get(i), Some(Py::None))).and_then(|(_, o)| o.get(k.as_str())) {
                    defaults.insert(k.clone(), v.clone());
                }
                known[i] = Some(k.clone());
                cands[i].clear();
                for c in cands.iter_mut() {
                    c.retain(|x| **x != k);
                }
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
}

fn checksum(l: &[Py]) -> String {
    l.first().map(|c| c.int()).unwrap_or(0).to_string()
}

/// Learn field names from replays that have a results block and an archived results file.
/// `results` are the replays' results blocks (first element of block 2).
pub fn learn(results: &[Value]) {
    let Some(dir) = archive_dir() else { return };
    let mut l = load_learned();
    let mut groups: BTreeMap<(&'static str, String), Vec<(Vec<Py>, Map<String, Value>)>> = BTreeMap::new();
    let mut used = Vec::new();
    for r in results {
        let Some(arena) = r.get("arenaUniqueID").and_then(|a| a.as_i64()) else { continue };
        if l.used.contains(&arena) {
            continue;
        }
        let Some(d) = read_dat(&dir.join(format!("{arena}.dat"))) else { continue };
        used.push(arena);
        if let Some(c) = r.get("common").and_then(|c| c.as_object()) {
            groups.entry(("common", checksum(&d.common))).or_default().push((d.common.clone(), c.clone()));
        }
        for (acc, pl) in &d.players {
            if let Some(o) = r.get("players").and_then(|p| p.get(acc.to_string())).and_then(|o| o.as_object()) {
                groups.entry(("players", checksum(pl))).or_default().push((pl.clone(), o.clone()));
            }
        }
        for (vid, vl) in &d.vehicles {
            if let Some(o) = r.get("vehicles").and_then(|v| v.get(vid.to_string())).and_then(|a| a.get(0)).and_then(|o| o.as_object()) {
                groups.entry(("vehicles", checksum(vl))).or_default().push((vl.clone(), o.clone()));
            }
        }
    }
    if used.is_empty() {
        return;
    }
    for ((section, sum), samples) in &groups {
        let key = format!("{section}:{sum}");
        let s: Vec<(&[Py], &Map<String, Value>)> = samples.iter().map(|(a, b)| (a.as_slice(), b)).collect();
        let known = l.fields.entry(key.clone()).or_default();
        learn_layout(&s, known, l.defaults.entry(key).or_default());
    }
    l.used.extend(used);
    save_learned(&l);
}


/// The game install whose scripts define the layouts (settings' `game_dir`, else the detected one).
fn game_root() -> Option<PathBuf> {
    let saved = crate::dirs::config_dir()
        .and_then(|d| std::fs::read(d.join("config.json")).ok())
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .and_then(|c| c.get("game_dir").and_then(|g| g.as_str()).map(str::to_string))
        .unwrap_or_default();
    crate::gamedata::find_game_dir(&saved)
}

/// Layouts computed from the game's own scripts (computed once per game version, then cached).
fn computed() -> Option<Arc<Layouts>> {
    crate::gamedata::battle_layouts::for_game(&game_root()?)
}

/// Which results section a computed layout's entry type fills.
fn section_of(entry: &str) -> &'static str {
    match entry {
        "COMMON" => "common",
        "PLAYER_INFO" => "players",
        "VEHICLE_ALL" | "VEHICLE_SELF" => "vehicles",
        _ => "",
    }
}

/// Name a packed list: by the layout computed from the game files for its checksum, else by the
/// learned one. Position 0 is the checksum; names apply from position 1.
fn named(section: &str, l: &[Py], learned: &Learned, computed: Option<&Layouts>) -> Option<Map<String, Value>> {
    let key = format!("{section}:{}", checksum(l));
    let learned_defaults = learned.defaults.get(&key);
    let sum = l.first().map(|c| c.int()).unwrap_or(0);
    let (names, defaults): (Vec<Option<String>>, Vec<Option<Value>>) = match computed.and_then(|c| c.get(sum)).filter(|c| section_of(&c.entry) == section) {
        Some(c) => (std::iter::once(None).chain(c.names.iter().cloned().map(Some)).collect(), std::iter::once(None).chain(c.defaults.iter().cloned()).collect()),
        None => (learned.fields.get(&key)?.clone(), Vec::new()),
    };
    Some(
        l.iter()
            .zip(&names)
            .enumerate()
            .skip(1)
            .filter_map(|(i, (p, n))| {
                let n = n.clone()?;
                let v = match p {
                    // An empty entry is the field's default: from the game files, else as learned.
                    Py::None => defaults
                        .get(i)
                        .cloned()
                        .flatten()
                        .or_else(|| learned_defaults.and_then(|d| d.get(&n)).cloned())
                        .unwrap_or(Value::Null),
                    p => pickle::to_json(p),
                };
                Some((n, v))
            })
            .filter(|(_, v)| !v.is_null())
            .collect(),
    )
}

/// A results block (`{common, players, vehicles, arenaUniqueID}`) for a battle with these
/// vehicle ids, rebuilt from an archived results file, if one matches and its layout is known.
pub fn results_for(vehicle_ids: &[i32]) -> Option<Value> {
    if vehicle_ids.len() < 2 {
        return None;
    }
    archive_new();
    let l = load_learned();
    let comp = computed();
    let comp = comp.as_deref();
    let dir = archive_dir()?;
    for e in std::fs::read_dir(dir).ok()?.flatten() {
        let Some(d) = read_dat(&e.path()) else { continue };
        let shared = d.vehicles.iter().filter(|(v, _)| vehicle_ids.contains(&(*v as i32))).count();
        if shared * 2 < vehicle_ids.len().min(d.vehicles.len()) || shared < 2 {
            continue;
        }
        let vehicles: Map<String, Value> = d
            .vehicles
            .iter()
            .filter_map(|(vid, vl)| Some((vid.to_string(), Value::Array(vec![Value::Object(named("vehicles", vl, &l, comp)?)]))))
            .collect();
        if vehicles.is_empty() {
            return None;
        }
        let players: Map<String, Value> = d.players.iter().filter_map(|(a, pl)| Some((a.to_string(), Value::Object(named("players", pl, &l, comp)?)))).collect();
        let mut r = Map::new();
        r.insert("arenaUniqueID".into(), Value::from(d.arena));
        r.insert("common".into(), Value::Object(named("common", &d.common, &l, comp).unwrap_or_default()));
        r.insert("players".into(), Value::Object(players));
        r.insert("vehicles".into(), Value::Object(vehicles));
        return Some(Value::Array(vec![Value::Object(r)]));
    }
    None
}

/// Plain-text diagnosis of the results cache (`livereplay --results-info [replays folder]`): where the
/// game keeps its results, what was archived, which layouts are known, and which replays of the folder
/// could be matched. For "why does this replay have no results?".
pub fn report(replays: Option<&Path>) -> String {
    use std::fmt::Write;
    let mut o = String::new();
    let dirs = game_dirs();
    let _ = writeln!(o, "Game results folders ({}):", dirs.len());
    for d in &dirs {
        let n = std::fs::read_dir(d).map(|r| r.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "dat")).count()).unwrap_or(0);
        let _ = writeln!(o, "  {} : {n} .dat files", d.display());
    }
    if dirs.is_empty() {
        let _ = writeln!(o, "  none found (APPDATA unset or no %APPDATA%\\Wargaming.net\\WorldOfTanks\\battle_results\\<account> folder)");
    }
    let archived = archive_dir().map(|d| std::fs::read_dir(d).map(|r| r.flatten().filter(|e| e.path().extension().is_some_and(|x| x == "dat")).collect::<Vec<_>>()).unwrap_or_default()).unwrap_or_default();
    let parsed = archived.iter().filter(|e| read_dat(&e.path()).is_some()).count();
    let _ = writeln!(o, "Archive: {} .dat files, {parsed} readable", archived.len());
    let root = game_root();
    let comp = computed();
    let computed_known = |vl: &[Py]| comp.as_ref().and_then(|c| c.get(vl.first().map(|x| x.int()).unwrap_or(0))).is_some_and(|c| section_of(&c.entry) == "vehicles");
    match (&root, &comp) {
        (Some(r), Some(c)) => {
            let decodable = archived.iter().filter_map(|e| read_dat(&e.path())).filter(|d| d.vehicles.first().is_some_and(|(_, vl)| computed_known(vl))).count();
            let errors = if c.errors.is_empty() { String::new() } else { format!(", {} not computable ({})", c.errors.len(), c.errors.join(", ")) };
            let _ = writeln!(o, "Computed from the game files ({}): {} layouts{errors}; {decodable} archived .dat files decodable with them", r.display(), c.layouts.len());
            for (sum, lay) in &c.layouts {
                let _ = writeln!(o, "  {sum}: {} ({}), {} fields", lay.entry, lay.mode, lay.names.len());
            }
        }
        (Some(r), None) => {
            let _ = writeln!(o, "Computed from the game files: none (could not read the layouts from {})", r.display());
        }
        (None, _) => {
            let _ = writeln!(o, "Computed from the game files: none (game folder not found; set it in Settings)");
        }
    }
    let l = load_learned();
    let _ = writeln!(o, "Learned from {} battles; layouts:", l.used.len());
    for (k, names) in &l.fields {
        let _ = writeln!(o, "  {k}: {} of {} positions named", names.iter().filter(|n| n.is_some()).count(), names.len());
    }
    if l.fields.is_empty() && comp.is_none() {
        let _ = writeln!(o, "  none: names are learned by pairing an archived .dat with a replay of the same battle that has results; without such a pair nothing can be decoded");
    }
    if let Some(dir) = replays {
        let (mut full, mut early, mut matched, mut paired) = (0, 0, 0, 0);
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let Ok(f) = super::file::ReplayFile::open(&e.path()) else { continue };
            if let Some(a) = f.results().and_then(|r| r.get(0)).and_then(|r| r.get("arenaUniqueID")).and_then(|a| a.as_i64()) {
                full += 1;
                paired += usize::from(archived.iter().any(|x| x.path().file_stem().and_then(|s| s.to_str()) == Some(&a.to_string())));
            } else {
                early += 1;
                let ids: Vec<i32> = f.start_info().get("vehicles").and_then(|v| v.as_object()).map(|v| v.keys().filter_map(|k| k.parse().ok()).collect()).unwrap_or_default();
                let ok = results_for(&ids).is_some();
                matched += usize::from(ok);
                if !ok {
                    // Why not: the archived file sharing the most vehicle ids, and whether its layout is known.
                    let l = load_learned();
                    let best = archived
                        .iter()
                        .filter_map(|x| read_dat(&x.path()).map(|d| (x.file_name(), d)))
                        .map(|(n, d)| {
                            let shared = d.vehicles.iter().filter(|(v, _)| ids.contains(&(*v as i32))).count();
                            let known = d.vehicles.first().map(|(_, vl)| computed_known(vl) || l.fields.contains_key(&format!("vehicles:{}", checksum(vl)))).unwrap_or(false);
                            (shared, n, d.vehicles.len(), known, d.vehicles.first().map(|(_, vl)| checksum(vl)).unwrap_or_default())
                        })
                        .max_by_key(|b| b.0);
                    let name = e.file_name();
                    match best {
                        Some((s, n, total, known, sum)) if s > 0 => {
                            let _ = writeln!(o, "  no results: {} ({} tanks): best archived {} shares {s} of {total} tanks, layout vehicles:{sum} {}", name.to_string_lossy(), ids.len(), n.to_string_lossy(), if known { "known" } else { "NOT known (not in the game files, not learned)" });
                        }
                        _ => {
                            let _ = writeln!(o, "  no results: {} ({} tanks): no archived results of this battle", name.to_string_lossy(), ids.len());
                        }
                    }
                }
            }
        }
        let _ = writeln!(o, "Replays: {full} with results ({paired} of them with an archived .dat of the same battle), {early} without ({matched} matched to cached results)");
    }
    o
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decode archived results with the layouts computed from the installed game and compare every
    /// named value with the replays of the same battles that have a results block.
    /// Needs the game, the archive and the replays folder of this PC.
    #[test]
    #[ignore]
    fn computed_layouts_match_replay_results() {
        let comp = computed().expect("layouts from the game files");
        let archive = archive_dir().unwrap();
        let replays = game_root().unwrap().join("replays");
        let (mut battles, mut values, mut diffs) = (0, 0, 0);
        let empty = Learned::default();
        for e in std::fs::read_dir(&replays).unwrap().flatten() {
            let Ok(f) = super::super::file::ReplayFile::open(&e.path()) else { continue };
            let Some(r) = f.results().and_then(|r| r.get(0)).cloned() else { continue };
            let Some(a) = r.get("arenaUniqueID").and_then(|a| a.as_i64()) else { continue };
            let Some(d) = read_dat(&archive.join(format!("{a}.dat"))) else { continue };
            let mut sections: Vec<(Map<String, Value>, &Value)> = Vec::new();
            if let Some(c) = named("common", &d.common, &empty, Some(&comp)) {
                sections.push((c, &r["common"]));
            }
            for (acc, pl) in &d.players {
                if let Some(p) = named("players", pl, &empty, Some(&comp)) {
                    sections.push((p, &r["players"][acc.to_string()]));
                }
            }
            for (vid, vl) in &d.vehicles {
                if let Some(v) = named("vehicles", vl, &empty, Some(&comp)) {
                    sections.push((v, &r["vehicles"][vid.to_string()][0]));
                }
            }
            if sections.is_empty() {
                continue;
            }
            battles += 1;
            for (got, want) in &sections {
                for (k, v) in got {
                    let Some(w) = want.get(k) else { continue };
                    values += 1;
                    let close = v.as_f64().zip(w.as_f64()).is_some_and(|(a, b)| (a - b).abs() < 1e-6 * a.abs().max(1.0));
                    if v != w && !close {
                        diffs += 1;
                        if diffs <= 20 {
                            println!("{a} {k}: decoded {v} replay {w}");
                        }
                    }
                }
            }
        }
        println!("{battles} battles, {values} values compared, {diffs} differ");
        assert!(battles > 0);
        assert!(diffs * 100 <= values, "too many differences");
    }
}
