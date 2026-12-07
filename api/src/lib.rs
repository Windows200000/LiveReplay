//! The LiveReplay HTTP API: types shared by the desktop client, the server and the web viewer.
//!
//! Endpoints (JSON unless noted; `K` = needs the uploader's key in [`KEY_HEADER`]):
//! - `POST /api/battles` K: [`NewBattle`] -> [`BattleInfo`]
//! - `POST /api/battles/{id}/frames?reset=1&finish=1&damage=N&outcome=O&stats=a,b,..` K: body =
//!   battle frames (binary), appended (or replacing everything with `reset`) -> [`BattleInfo`].
//!   `damage`, `outcome` and `stats` set the uploader's results ([`BattleInfo::outcome`],
//!   [`BattleInfo::stats`]; at most [`MAX_STATS`] numbers, each clamped to -1..=[`MAX_STAT_VALUE`])
//! - `GET /api/battles?player=&page=&group=` -> [`BattleList`] (finished battles, newest first;
//!   `group`: every upload of one battle)
//! - `GET /api/battles/{id}` -> [`BattleInfo`]
//! - `GET /api/analysis?player=NAME&days=N` -> list of [`AnalysisBattle`]: the finished battles (one per battle)
//!   whose team lists include that player (any uploader), of the last N days (0 = all), newest first
//! - `GET /api/battles/{id}/data?gen=G&from=N` -> frames from byte N (binary). Live battles need a
//!   viewing code ([`CODES_HEADER`]) or the owner's key, of that player or of a teammate who
//!   uploads the same battle (both uploads listing each other in [`NewBattle::allies`]). If `gen` is not current, everything is
//!   sent again; the current generation is in [`GEN_HEADER`].
//! - `GET /api/live` with [`CODES_HEADER`] and/or [`SESSION_HEADER`] -> [`LiveList`]
//! - `POST /api/auth/wg/start?realm=EU` K -> [`WgLogin`]; `GET /api/auth/wg/web?realm=EU`: website sign-in
//!   (redirects to Wargaming, back to `/#wg-session=TOKEN`); `GET|DELETE /api/auth/session` with [`SESSION_HEADER`]
//! - `POST /api/codes` K: [`NewCode`] -> [`CodeInfo`];  `DELETE /api/codes/{code}` K
//!   A code shows the live battles uploaded with the key that created it. The server stores only
//!   a hash of each code, so the code itself says nothing about whose it is.
//! - `PUT /api/battles/{id}/replay` K: the original .wotreplay file (kept private: never served to
//!   others; `GET` with the owner's key downloads it)
//! - `GET /api/me` K -> [`MyData`];  `DELETE /api/me` K: delete everything of this uploader;
//!   `DELETE /api/battles/{id}` K: delete one battle (GDPR access / erasure). Deleted battles are
//!   hidden at once and erased after 30 days (the operator can undo a deletion meanwhile:
//!   `POST /api/admin/battles/{id}/restore`)
//! - `POST /api/asset-expect` K, body: JSON list of asset names about to be uploaded (shown as
//!   "expected" for 10 minutes); `GET /api/asset-status?names=a,b` -> name -> [`AssetStatus`]
//! - `GET /privacy`: privacy policy;  `GET /api/info` -> [`ServerInfo`]
//! - `GET /api/assets/{name}` / `PUT /api/assets/{name}?version=V` K: game data the web viewer
//!   needs (map packs, icons), uploaded by clients — never part of the repository. The served
//!   copy's SHA-256 is in [`HASH_HEADER`]. Different uploads of one asset are votes: each key has
//!   one vote per asset (its latest), and the copy with the most votes is served.
//! - `POST /api/assets/{name}/vote?version=V&hash=H` K -> [`AssetVote`]: vote for the copy with
//!   this hash without sending it again (`upload`: the server doesn't have it; send it with `PUT`)
//!
//! Operator (with [`ADMIN_HEADER`]; the page `/admin` does all of this):
//! - `GET /api/admin/overview`: counts, biggest uploaders, contested assets, blocked keys
//! - `DELETE /api/admin/battles/{id}`: remove one battle
//! - `DELETE /api/admin/players/{realm:name}`: remove the battles uploaded for this player name
//!   (whatever key sent them) and free the name; `?everywhere=1`: also every battle others
//!   uploaded that the player is in (objection by a player who didn't upload)
//! - `POST /api/battles/{id}/results?damage=N&outcome=0|1|2&stats=a,b,..` K: the uploader's results for
//!   a battle already on the server (no new data)
//! - `POST /api/admin/players/REALM:name/merge`: move every battle uploaded under a proven player name
//!   to the key that owns the name (one-time merge after the Wargaming login)
//! - `POST /api/admin/block?battle=ID` / `?player=REALM:name` / `?key=HASHPREFIX`: block the
//!   uploader key and remove everything it uploaded;  `DELETE /api/admin/block/{hashprefix}`
//! - `DELETE /api/admin/assets/{name}`, `DELETE /api/admin/assets`: remove shared game data
//!   (clients upload it again)
//! - `POST /api/admin/assets/{name}/pin?hash=PREFIX`: always serve that copy (votes change
//!   nothing);  `DELETE /api/admin/assets/{name}/pin`: let votes decide again

use serde::{Deserialize, Serialize};

/// The uploader's secret key (created by the desktop client, first use claims the player name).
pub const KEY_HEADER: &str = "X-Livereplay-Key";
/// Comma-separated live viewing codes the browser has saved.
pub const CODES_HEADER: &str = "X-Livereplay-Codes";
/// A website visitor's Wargaming sign-in (from `/api/auth/wg/web`): live battles of that player and
/// of their teammates in the same battle can be watched without a viewing code.
pub const SESSION_HEADER: &str = "X-Livereplay-Session";

/// The website visitor's Wargaming sign-in (`GET /api/auth/session` with [`SESSION_HEADER`]).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WebSession {
    /// The server offers the Wargaming sign-in.
    pub enabled: bool,
    /// Signed-in player as `REALM:name` (empty: not signed in).
    pub player: String,
    pub expires: u64,
}
/// Generation of a battle's data (changes when the uploader replaced it).
pub const GEN_HEADER: &str = "X-Livereplay-Gen";
/// Version of an asset (client version it came from).
pub const VERSION_HEADER: &str = "X-Livereplay-Version";
/// SHA-256 (hex) of the asset copy the server serves.
pub const HASH_HEADER: &str = "X-Livereplay-Hash";

/// Answer to an asset vote.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetVote {
    /// The server doesn't have this copy: upload it (`PUT`), which also counts as the vote.
    pub upload: bool,
    /// The vote counts (keys that uploaded no battle yet, and many keys from one place, don't).
    pub counted: bool,
}

/// About this server (`GET /api/info`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ServerInfo {
    /// The operator's contact (e-mail or URL) for data and player-name requests; may be empty.
    pub contact: String,
    /// Players can prove their names with a Wargaming login (`POST /api/auth/wg/start`).
    pub wg_login: bool,
    /// Uploads need a name proven with a Wargaming login.
    pub wg_required: bool,
}

/// Where to send the browser for a Wargaming login (`POST /api/auth/wg/start?realm=EU`, K).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct WgLogin {
    pub url: String,
}

/// Where a shared asset stands (`GET /api/asset-status?names=a,b`): "ready" (with `size`),
/// "uploading" (`received` of `total` bytes so far), "expected" (an app announced it is about to
/// upload it) or "missing".
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AssetStatus {
    pub state: String,
    pub size: u64,
    pub received: u64,
    pub total: u64,
}

/// An asset version as the server keeps it: the client's version text with only letters, digits
/// and ` .#_-` (anything else becomes a space), at most 60 characters. Clients compare with this.
pub fn asset_version(v: &str) -> String {
    let s: String = v.chars().map(|c| if c.is_ascii_alphanumeric() || " .#_-".contains(c) { c } else { ' ' }).take(60).collect();
    s.trim().to_string()
}

/// Longest validity of a live viewing code (days).
pub const MAX_CODE_DAYS: u32 = 31;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewBattle {
    pub player: String,
    /// Server cluster, e.g. "EU".
    pub realm: String,
    /// Map id (e.g. `10_hills`) and display name.
    pub map: String,
    pub map_display: String,
    pub mode: String,
    pub tank: String,
    /// As written by the game: "dd.mm.yyyy hh:mm:ss".
    pub date: String,
    /// Game client version (map assets are keyed by it).
    pub version: String,
    /// In progress (live) or a finished replay.
    pub live: bool,
    /// Original replay file name (finished replays), to avoid duplicates per player.
    pub file_name: String,
    /// The game's arenaUniqueID (the same for every player in the battle; 0 = unknown): the
    /// server recognises the same battle by it (one entry per uploader, viewpoints grouped).
    #[serde(default)]
    pub arena_id: u64,
    /// Names of the players on the uploader's team (the uploader too). While a battle is live,
    /// a viewing code of one player also shows the viewpoints of teammates who uploaded it, when
    /// both uploads list each other as teammates (an enemy can't claim to be on the team).
    #[serde(default)]
    pub allies: Vec<String>,
    /// Tank (entity) ids known at upload: recordings of the same battle share them, so the
    /// server can group several players' uploads of one battle.
    pub vehicle_ids: Vec<i32>,
    /// Names of all players in the battle, so a player can have every battle with their name removed.
    pub players: Vec<String>,
    /// Everyone in the battle with tank and team (win-rate analysis, see [`AnalysisBattle`]).
    #[serde(default)]
    pub roster: Vec<RosterPlayer>,
}

/// Everything the server keeps about one uploader (`GET /api/me`, GDPR access / portability).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct MyData {
    /// Player names this uploader key has claimed.
    pub player_names: Vec<String>,
    pub battles: Vec<BattleInfo>,
    /// Expiry (Unix seconds) of each active viewing code (codes themselves are only stored hashed).
    pub code_expiries: Vec<u64>,
    /// Player names (`REALM:name`) of this key proven with a Wargaming login.
    pub verified: Vec<String>,
}

/// Header with the operator's admin token (`ADMIN_TOKEN` on the server) for removal requests.
pub const ADMIN_HEADER: &str = "X-Livereplay-Admin";

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BattleInfo {
    pub id: String,
    pub player: String,
    pub realm: String,
    pub map: String,
    pub map_display: String,
    pub mode: String,
    pub tank: String,
    pub date: String,
    pub version: String,
    pub file_name: String,
    /// Still being played (only visible with a viewing code until finished).
    pub live: bool,
    /// Damage dealt by the uploader; -1 = unknown (no battle results yet).
    pub damage: i64,
    /// The uploader's result: 1 = win, 0 = loss, 2 = draw; None = unknown (no results, or uploaded
    /// before this field existed).
    #[serde(default)]
    pub outcome: Option<u8>,
    /// The uploader's other result numbers in [`STAT_KEYS`] order; -1 = unknown. Empty (or
    /// shorter than `STAT_KEYS`) = the rest unknown.
    #[serde(default)]
    pub stats: Vec<i64>,
    /// Bytes of battle data.
    pub size: u64,
    pub gen: u32,
    /// Unix seconds of the last upload.
    pub updated: u64,
    /// Size of the stored original replay file (0 = none).
    pub replay_size: u64,
    /// Same battle uploaded by several players: all of them share this group id (empty = alone).
    pub group: String,
    /// In lists: everyone who uploaded this battle (one entry per battle; empty = only `player`).
    #[serde(default)]
    pub uploaders: Vec<String>,
    /// The result numbers (outcome, damage, stats) are estimated from the recording (the game's
    /// battle results never came, e.g. it saves no replays); real results replace them.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub estimated: bool,
    /// The recording stopped before the battle ended (game crash, disconnect, app closed).
    #[serde(default)]
    pub interrupted: bool,
}

/// The result numbers after Damage, in the order of [`BattleInfo::stats`] (the same as the
/// desktop replay list's `ReplayEntry::stats`).
pub const STAT_KEYS: [&str; 11] = ["Assisted", "Blocked", "Kills", "Spotted", "Shots", "Hits", "Pens", "XP", "Credits", "Received", "Lifetime"];
/// Most result numbers a battle keeps (`stats=` on the frames upload), and their bounds.
pub const MAX_STATS: usize = 16;
pub const MAX_STAT_VALUE: i64 = 10_000_000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct BattleList {
    pub battles: Vec<BattleInfo>,
    pub total: usize,
    pub page: usize,
    pub per_page: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveList {
    /// Live battles of the players whose codes were given.
    pub battles: Vec<BattleInfo>,
    /// Which of the given codes are still valid (the browser forgets the others), with the player
    /// name of the code owner's latest battle.
    pub valid: Vec<CodeStatus>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeStatus {
    pub code: String,
    pub player: String,
    pub expires: u64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct NewCode {
    pub days: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct CodeInfo {
    pub code: String,
    /// Unix seconds.
    pub expires: u64,
}

/// Canonical form of a typed code: upper case, only the code alphabet (dashes/spaces dropped).
pub fn normalize_code(c: &str) -> String {
    c.chars().filter(|c| c.is_ascii_alphanumeric()).map(|c| c.to_ascii_uppercase()).collect()
}

/// Asset names: `map-<mapid>` (map pack) and `icons`.
pub fn map_asset(map: &str) -> String {
    format!("map-{map}")
}

pub fn valid_asset_name(n: &str) -> bool {
    !n.is_empty() && n.len() < 80 && n.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
}

/// A player in a battle: name, tank (display name), team (1 or 2) and clan tag ("" = none or
/// not known: uploaded before clan tags were kept).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RosterPlayer {
    pub name: String,
    pub tank: String,
    pub team: u8,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub clan: String,
}

/// One battle for the win-rate analysis (`GET /api/analysis`; the desktop builds the same from its replays).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct AnalysisBattle {
    /// As written by the game: "dd.mm.yyyy hh:mm:ss".
    pub date: String,
    pub map: String,
    pub mode: String,
    /// Winning team (1 or 2), 0 = draw, None = unknown (no results).
    pub winner: Option<u8>,
    pub roster: Vec<RosterPlayer>,
}

/// Most battles `GET /api/analysis` returns.
pub const MAX_ANALYSIS: usize = 3000;
