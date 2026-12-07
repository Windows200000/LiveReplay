//! The replay library: one summary line per .wotreplay in the replays folder, kept in a small
//! JSON index (keyed by file size + modification time) so only new or changed files are read.

use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc;

use crate::gamedata::GameData;
use crate::replay::file::ReplayFile;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplayEntry {
    pub path: String,
    pub player_name: String,
    pub tank: String,
    pub map: String,
    /// Battle type and game mode, e.g. "Random · Standard".
    pub mode: String,
    /// As written by the game: "dd.mm.yyyy hh:mm:ss".
    pub date: String,
    /// Damage dealt; -1 = unknown (no battle results).
    pub damage: i64,
    /// 1 = win, 0 = loss, 2 = draw; None = unknown (no results).
    pub outcome: Option<u8>,
    /// The other result numbers in `STAT_NAMES` order (after Damage); -1 = unknown. Empty = all unknown.
    pub stats: Vec<i64>,
    pub server: String,
    pub version: String,
    /// Everyone in the battle with tank and team (win-rate analysis).
    pub roster: Vec<crate::net::api::RosterPlayer>,
    /// Winning team (1 or 2), 0 = draw, None = unknown.
    pub winner: Option<u8>,
}

/// Result columns after Damage, in the order of `ReplayEntry::stats` (the same as on the server).
pub use crate::net::api::STAT_KEYS;

/// What the battle results say about the recording player, from either source (the replay's own
/// results block or the game's cached results): (damage, outcome, the other numbers).
/// The player's results from the game's cached battle results (it writes them a while after a
/// battle, also one that was left early): the battle by its vehicle ids, the player by theirs.
pub fn cached_own_stats(ids: &[i32], me: i32) -> Option<(i64, Option<u8>, Vec<i64>)> {
    let cached = crate::replay::cached_results::results_for(ids)?;
    let mine = cached.get(0)?.get("vehicles")?.get(me.to_string())?.get(0)?.clone();
    // Cached battles have no `personal` block: the player's own entry is wrapped as one.
    let wrapped = serde_json::json!([{ "common": cached.get(0)?.get("common").cloned().unwrap_or_default(), "personal": { "me": mine } }]);
    own_stats(&wrapped)
}

pub fn own_stats(results: &serde_json::Value) -> Option<(i64, Option<u8>, Vec<i64>)> {
    let first = results.get(0)?;
    let common = first.get("common");
    // The player's vehicle entry: `personal` of a replay, `vehicles` of the cache (checked by what it holds).
    let veh = first
        .get("personal")
        .and_then(|p| p.as_object())
        .and_then(|p| p.values().find(|v| v.get("damageDealt").is_some()))
        .or_else(|| first.get("vehicles").and_then(|p| p.as_object()).and_then(|p| p.values().filter_map(|l| l.get(0)).find(|v| v.get("damageDealt").is_some() && v.get("xp").is_some())))?;
    let n = |k: &str| veh.get(k).and_then(|x| x.as_i64());
    let damage = n("damageDealt")?;
    let assisted = [n("damageAssistedRadio"), n("damageAssistedTrack"), n("damageAssistedStun")];
    let assisted = if assisted.iter().all(Option::is_none) { -1 } else { assisted.iter().flatten().sum() };
    let stats = vec![
        assisted,
        n("damageBlockedByArmor").unwrap_or(-1),
        n("kills").unwrap_or(-1),
        n("spotted").unwrap_or(-1),
        n("shots").unwrap_or(-1),
        n("directEnemyHits").unwrap_or(-1),
        n("piercingEnemyHits").unwrap_or(-1),
        n("xp").unwrap_or(-1),
        n("credits").unwrap_or(-1),
        n("damageReceived").unwrap_or(-1),
        n("lifeTime").unwrap_or(-1),
    ];
    let outcome = match (common.and_then(|c| c.get("winnerTeam")).and_then(|x| x.as_i64()), n("team")) {
        (Some(0), _) => Some(2),
        (Some(w), Some(t)) => Some(u8::from(w == t)),
        _ => None,
    };
    Some((damage, outcome, stats))
}

impl ReplayEntry {
    /// Sortable form of the date ("yyyymmddhhmmss").
    pub fn date_key(&self) -> String {
        crate::viewer::battle_table::date_key(&self.date)
    }
}

impl crate::viewer::battle_table::BattleRow for ReplayEntry {
    fn player(&self) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.player_name)
    }
    fn tank(&self) -> &str {
        &self.tank
    }
    fn map(&self) -> &str {
        &self.map
    }
    fn mode(&self) -> std::borrow::Cow<'_, str> {
        std::borrow::Cow::Borrowed(&self.mode)
    }
    fn date(&self) -> &str {
        &self.date
    }
    fn outcome(&self) -> Option<u8> {
        self.outcome
    }
    fn damage(&self) -> i64 {
        self.damage
    }
    fn stats(&self) -> &[i64] {
        &self.stats
    }
    fn server(&self) -> &str {
        &self.server
    }
    fn version(&self) -> &str {
        &self.version
    }
}

/// Arena bonus type + gameplay id as shown in the Mode column. Names come from the client's own
/// texts ("Skirmish", "Encounter Battle", ...) when the game is available, else a built-in table.
pub fn mode_label(bonus_type: i64, gameplay: &str, game: Option<&GameData>) -> String {
    let client = |key: String| game.and_then(|g| g.tr(&key)).filter(|v| !v.is_empty() && !v.starts_with('#'));
    if let Some(kind) = client(format!("#menu:bonusType/{bonus_type}")) {
        let kind = kind.trim_end_matches(" Battle").to_string();
        return match (gameplay, client(format!("#arenas:type/{gameplay}/name"))) {
            ("", _) => kind,
            (_, Some(mode)) => format!("{kind} · {}", mode.trim_end_matches(" Battle")),
            (g, None) => format!("{kind} · {g}"),
        };
    }
    let kind: String = match bonus_type {
        1 => "Random".into(),
        2 => "Training".into(),
        3 => "Tank Company".into(),
        4 | 14 => "Tournament".into(),
        5 => "Clan Wars".into(),
        7 => "Team Battle".into(),
        10 | 32 => "Event".into(),
        13 => "Global Map".into(),
        18 => "Skirmish".into(),
        19 => "Advance".into(),
        20 => "Detachments".into(),
        22 => "Ranked".into(),
        24 => "Grand Battle".into(),
        27 => "Frontline".into(),
        29 | 30 => "Steel Hunter".into(),
        43 => "Onslaught".into(),
        n => format!("Type {n}"),
    };
    let mode = match gameplay {
        "" => return kind,
        g if g.starts_with("ctf") => "Standard",
        g if g.starts_with("domination") => "Encounter",
        g if g.starts_with("assault") => "Assault",
        g => g,
    };
    format!("{kind} · {mode}")
}

/// Read the summary of one replay (start block, plus the results block for damage if present).
/// Summary of the battle being played (`temp.wotreplay` has no JSON header yet): taken from the
/// parsed packets; the date is when the game created the file (the battle's start).
pub fn live_entry(path: &Path, b: &crate::replay::battle::Battle, game: &GameData) -> ReplayEntry {
    let me = b.recorder_vehicle.and_then(|id| b.vehicles.get(&id));
    // The battle id's low 32 bits are its start (Unix seconds); else when the file was made.
    let from_id = b.arena_id & 0xffff_ffff;
    let started = if (1_500_000_000..4_000_000_000).contains(&from_id) {
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(from_id)
    } else {
        std::fs::metadata(path).and_then(|m| m.created().or_else(|_| m.modified())).unwrap_or_else(|_| std::time::SystemTime::now())
    };
    ReplayEntry {
        path: path.to_string_lossy().into_owned(),
        player_name: b.player_name.clone(),
        tank: me.map(|v| v.tank_name.clone()).unwrap_or_default(),
        map: b.map_display.clone(),
        mode: mode_label(b.battle_type, &b.gameplay, Some(game)),
        date: local_date(started),
        damage: -1,
        outcome: None,
        stats: Vec::new(),
        server: b.server_realm.clone(),
        version: game.client_version(),
        roster: b.vehicles.values().filter(|v| !v.name.is_empty()).map(|v| crate::net::api::RosterPlayer { name: v.name.clone(), tank: v.tank_name.clone(), team: v.team, clan: v.clan.clone() }).collect(),
        winner: None,
    }
}

/// Today's date (local time).
pub fn today() -> crate::viewer::battle_table::Day {
    crate::viewer::battle_table::day_of(&local_date(std::time::SystemTime::now())).unwrap_or((2026, 1, 1))
}

/// "dd.mm.yyyy hh:mm:ss" in local time, like the game writes it.
fn local_date(t: std::time::SystemTime) -> String {
    let secs = t.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) + local_offset_secs();
    let (days, s) = (secs.div_euclid(86400), secs.rem_euclid(86400));
    // Civil date from days since 1970-01-01 (Howard Hinnant's algorithm).
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}.{m:02}.{y} {:02}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60)
}

#[cfg(windows)]
fn local_offset_secs() -> i64 {
    #[repr(C)]
    struct TimeZoneInformation {
        bias: i32,
        standard_name: [u16; 32],
        standard_date: [u16; 8],
        standard_bias: i32,
        daylight_name: [u16; 32],
        daylight_date: [u16; 8],
        daylight_bias: i32,
    }
    extern "system" {
        fn GetTimeZoneInformation(info: *mut TimeZoneInformation) -> u32;
    }
    // SAFETY: plain C struct filled in by kernel32.
    let mut tz: TimeZoneInformation = unsafe { std::mem::zeroed() };
    let r = unsafe { GetTimeZoneInformation(&mut tz) };
    let bias = tz.bias + if r == 2 { tz.daylight_bias } else { tz.standard_bias };
    -(bias as i64) * 60
}

#[cfg(not(windows))]
fn local_offset_secs() -> i64 {
    0
}

pub fn summarize(path: &Path, game: Option<&GameData>) -> Option<ReplayEntry> {
    let file = ReplayFile::open(path).ok()?;
    let info = file.start_info();
    let text = |k: &str| info.get(k).and_then(|v| v.as_str()).unwrap_or_default().to_string();
    let player_name = text("playerName");
    if player_name.is_empty() {
        return None;
    }
    // "germany-G42_Maus" -> the client's display name when the game files are available.
    let vehicle = text("playerVehicle");
    let tank = vehicle
        .split_once('-')
        .and_then(|(nation, tag)| game?.vehicle(&format!("{nation}:{tag}")))
        .map(|v| v.name)
        .unwrap_or(vehicle);
    // The replay's own results block, else (left before the end) the game's cached results.
    let own = file.results().and_then(own_stats).or_else(|| {
        if file.results().is_some() {
            return None;
        }
        let vehicles = info.get("vehicles")?.as_object()?;
        let ids: Vec<i32> = vehicles.keys().filter_map(|k| k.parse().ok()).collect();
        let me = vehicles.iter().find(|(_, v)| v.get("name").and_then(|n| n.as_str()) == Some(player_name.as_str()))?.0;
        cached_own_stats(&ids, me.parse().ok()?)
    });
    let (damage, outcome, stats) = match own {
        Some((d, o, s)) => (Some(d), o, s),
        None => (info.get("damageDealt").and_then(|v| v.as_i64()).filter(|&d| d > 0), None, Vec::new()),
    };
    // Everyone's tank and team (start block), and the winning team from the player's result.
    let roster: Vec<crate::net::api::RosterPlayer> = info
        .get("vehicles")
        .and_then(|v| v.as_object())
        .map(|vs| {
            vs.values()
                .filter_map(|v| {
                    let name = v.get("name")?.as_str()?.to_string();
                    let vt = v.get("vehicleType").and_then(|x| x.as_str()).unwrap_or_default();
                    let tank = game.and_then(|g| g.vehicle(vt)).map(|x| x.name).unwrap_or_else(|| vt.split(':').next_back().unwrap_or(vt).to_string());
                    let team = v.get("team").and_then(|x| x.as_u64()).filter(|t| (1..=2).contains(t))? as u8;
                    let clan = v.get("clanAbbrev").and_then(|x| x.as_str()).unwrap_or_default().to_string();
                    Some(crate::net::api::RosterPlayer { name, tank, team, clan })
                })
                .collect()
        })
        .unwrap_or_default();
    let my_team = roster.iter().find(|r| r.name == player_name).map(|r| r.team);
    let winner = match (outcome, my_team) {
        (Some(1), Some(t)) => Some(t),
        (Some(0), Some(t)) => Some(3 - t),
        (Some(2), _) => Some(0),
        _ => None,
    };
    Some(ReplayEntry {
        roster,
        winner,
        path: path.to_string_lossy().into_owned(),
        player_name,
        tank,
        map: text("mapDisplayName"),
        mode: mode_label(info.get("battleType").and_then(|v| v.as_i64()).unwrap_or(0), &text("gameplayID"), game),
        date: text("dateTime"),
        // -1 = unknown (no results block and none cached): shown as "-", never as 0.
        damage: damage.unwrap_or(-1),
        outcome,
        stats,
        server: text("serverName"),
        version: text("clientVersionFromXml"),
    })
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    /// file name -> (size, modified seconds, summary)
    files: HashMap<String, (u64, u64, ReplayEntry)>,
}

const INDEX_VERSION: u32 = 6;

fn index_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join(format!("library-v{INDEX_VERSION}.json")))
}

fn load_index() -> Index {
    index_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

/// Entries known from the last scan (instant, before the folder is re-checked).
pub fn cached() -> Vec<ReplayEntry> {
    load_index().files.into_values().map(|(_, _, e)| e).collect()
}

pub enum ScanEvent {
    Progress { done: usize, total: usize },
    Finished(Vec<ReplayEntry>),
}

/// Re-check the replays folder in the background: read new/changed files, forget deleted ones.
pub fn scan(dir: PathBuf, game_dir: String) -> mpsc::Receiver<ScanEvent> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let game = crate::gamedata::find_game_dir(&game_dir).map(GameData::new);
        // Keep the game's cached battle results (it deletes old ones) and learn their layout.
        crate::replay::cached_results::archive_new();
        crate::replay::cached_results::learn_from_folder(&dir);
        let mut old = load_index();
        // Replays without results (left early, interrupted) are read again on every scan: the game may
        // have written the results into the replay since (size and date then change too), or the
        // cached results may have arrived or become decodable.
        old.files.retain(|_, (_, _, e)| e.damage >= 0);
        let mut files: Vec<(String, PathBuf, u64, u64)> = std::fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "wotreplay"))
            // The battle being played (shown separately at the top of the list).
            .filter(|e| e.file_name() != "temp.wotreplay")
            .filter_map(|e| {
                let meta = e.metadata().ok()?;
                let modified = meta.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs();
                Some((e.file_name().to_string_lossy().into_owned(), e.path(), meta.len(), modified))
            })
            .collect();
        files.sort_by(|a, b| a.0.cmp(&b.0));
        let total = files.len();
        let mut index = Index::default();
        for (i, (name, path, size, modified)) in files.into_iter().enumerate() {
            let known = old.files.remove(&name).filter(|(s, m, _)| *s == size && *m == modified);
            let entry = match known {
                Some((_, _, e)) => Some(e),
                None => {
                    let _ = tx.send(ScanEvent::Progress { done: i, total });
                    summarize(&path, game.as_ref())
                }
            };
            if let Some(e) = entry {
                index.files.insert(name, (size, modified, e));
            }
        }
        if let Some(p) = index_path() {
            if let Some(d) = p.parent() {
                let _ = std::fs::create_dir_all(d);
            }
            if let Ok(b) = serde_json::to_vec(&index) {
                let _ = std::fs::write(p, b);
            }
        }
        let _ = tx.send(ScanEvent::Finished(index.files.into_values().map(|(_, _, e)| e).collect()));
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn own_stats_win_loss_unknown() {
        let v = |team| json!({"team": team, "damageDealt": 1200, "damageAssistedRadio": 100, "damageAssistedTrack": 50, "kills": 2, "xp": 900, "lifeTime": 305});
        let win = json!([{ "common": {"winnerTeam": 1}, "personal": { "avatar": {"x": 1}, "1": v(1) } }]);
        let (d, o, st) = own_stats(&win).unwrap();
        assert_eq!((d, o, st[0], st[2], st[10]), (1200, Some(1), 150, 2, 305));
        assert_eq!(st[1], -1); // not in the data: unknown, not 0
        let loss = json!([{ "common": {"winnerTeam": 2}, "personal": { "1": v(1) } }]);
        assert_eq!(own_stats(&loss).unwrap().1, Some(0));
        let draw = json!([{ "common": {"winnerTeam": 0}, "personal": { "1": v(1) } }]);
        assert_eq!(own_stats(&draw).unwrap().1, Some(2));
        assert!(own_stats(&json!([{ "common": {} }])).is_none());
    }
}
