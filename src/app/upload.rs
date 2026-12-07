//! Uploads to the LiveReplay server: the battle being played (live, a few seconds at a time, only
//! new data), finished replays on request, and the game data the web viewer needs for a map
//! (once per map and client version). Everything is decoded here; the server only stores it.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::config::Config;
use crate::net::api::{self, BattleInfo, CodeInfo, NewBattle, NewCode};
use crate::replay::battle::Battle;
use crate::replay::wire;
use crate::viewer::player::native::{get_engine, Engine};

/// How often the live battle is sent, and how much of the previous part is sent again
/// (shots and hits are completed a little after they start).
const LIVE_EVERY: Duration = Duration::from_secs(2);
const LIVE_OVERLAP: f32 = 2.0;
/// After a live battle the game writes the final replay; wait this long for it.
const FINAL_WAIT: Duration = Duration::from_secs(120);
/// A finished battle's `temp.wotreplay` still there and not growing for this long: the game
/// keeps no other replay of it (replays setting "Last"); a copy is uploaded.
const KEPT_AFTER: Duration = Duration::from_secs(20);
/// Copies of `temp.wotreplay` are kept this long (results are added within a day).
const KEPT_DAYS: u64 = 3;
/// `temp.wotreplay` not growing for this long: the battle was interrupted (game crash,
/// disconnect); what was recorded is uploaded as such.
const INTERRUPTED_AFTER: Duration = Duration::from_secs(300);

/// `KEPT_AFTER`, shorter for tests (`LIVEREPLAY_KEPT_SECS`).
fn kept_after() -> Duration {
    std::env::var("LIVEREPLAY_KEPT_SECS").ok().and_then(|s| s.parse().ok()).map(Duration::from_secs).unwrap_or(KEPT_AFTER)
}

/// `INTERRUPTED_AFTER`, shorter for tests (`LIVEREPLAY_INTERRUPTED_SECS`).
fn interrupted_after() -> Duration {
    std::env::var("LIVEREPLAY_INTERRUPTED_SECS").ok().and_then(|s| s.parse().ok()).map(Duration::from_secs).unwrap_or(INTERRUPTED_AFTER)
}
/// Uploads without battle results are sent again once the game's results show up, for this long.
const RESULTS_WAIT_SECS: u64 = 24 * 3600;

/// An uploaded battle still without results. With no `path`: a live battle whose finished replay
/// never came (only its results are sent, from the game's cache; `me` = the player's vehicle id).
#[derive(serde::Serialize, serde::Deserialize, Clone)]
struct Pending {
    path: PathBuf,
    id: String,
    ids: Vec<i32>,
    interrupted: bool,
    since: u64,
    #[serde(default)]
    me: i32,
}

impl Pending {
    fn results_only(&self) -> bool {
        self.path.as_os_str().is_empty()
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn pending_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("pending_results.json"))
}

fn load_pending() -> Vec<Pending> {
    pending_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_pending(v: &[Pending]) {
    if let (Some(p), Ok(b)) = (pending_path(), serde_json::to_vec(v)) {
        let _ = std::fs::write(p, b);
    }
}

/// A battle being played when the app was last running: (Unix seconds it started).
fn marker_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("battle_in_progress.json"))
}

fn set_marker(started: SystemTime) {
    let secs = started.duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    if let Some(p) = marker_path() {
        let _ = std::fs::write(p, secs.to_string());
    }
}

fn clear_marker() {
    if let Some(p) = marker_path() {
        let _ = std::fs::remove_file(p);
    }
}

fn read_marker() -> Option<u64> {
    std::fs::read_to_string(marker_path()?).ok()?.trim().parse().ok()
}

/// Where recordings of interrupted battles are kept (the game reuses its temp file).
fn interrupted_dir() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("interrupted"))
}

/// A complete .wotreplay (with header), not a recording in progress.
fn full_replay(raw: &[u8]) -> bool {
    raw.len() > 12 && raw[..4] == [0x12, 0x32, 0x34, 0x11]
}

pub fn server_url() -> String {
    std::env::var("LIVEREPLAY_SERVER").ok().filter(|s| !s.is_empty()).unwrap_or_else(|| crate::net::SERVER_URL.to_string()).trim_end_matches('/').to_string()
}

pub fn battle_link(id: &str) -> String {
    format!("{}/b/{id}", server_url())
}

/// New random uploader key (stays on this PC; whoever has it can upload as you).
pub fn new_key() -> String {
    let mut b = [0u8; 32];
    let _ = getrandom::fill(&mut b);
    b.iter().map(|x| format!("{x:02x}")).collect()
}

/// A failed request: the server answered with an error status (and its message), or it could
/// not be reached.
enum NetErr {
    Status(u16, String),
    Transport,
}

type Resp = ureq::http::Response<ureq::Body>;

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_global(Some(Duration::from_secs(60)))
        // Error statuses come back as responses, so the server's message can be shown.
        .http_status_as_error(false)
        .build()
        .into()
}

/// A response with an error status as [`NetErr::Status`].
fn checked(r: Result<Resp, ureq::Error>) -> Result<Resp, NetErr> {
    let mut r = r.map_err(|_| NetErr::Transport)?;
    let code = r.status().as_u16();
    if code >= 400 {
        let msg = r.body_mut().with_config().limit(4096).read_to_string().unwrap_or_default();
        return Err(NetErr::Status(code, msg));
    }
    Ok(r)
}

fn err(e: NetErr) -> String {
    match e {
        NetErr::Status(code, msg) => format!("server error {code}{}", if msg.is_empty() || msg.len() > 300 { String::new() } else { format!(": {msg}") }),
        // Full details in the hover text of the status line; keep the message short.
        NetErr::Transport => "can't reach wot.arne.my (offline, or the server is down)".to_string(),
    }
}

fn json<R: serde::de::DeserializeOwned>(mut r: Resp) -> Result<R, String> {
    r.body_mut().with_config().limit(64 << 20).read_json().map_err(|e| e.to_string())
}

fn header(r: &Resp, name: &str) -> Option<String> {
    r.headers().get(name).and_then(|v| v.to_str().ok()).map(str::to_string)
}

fn post_json<T: serde::Serialize, R: serde::de::DeserializeOwned>(key: &str, path: &str, body: &T) -> Result<R, String> {
    let r = checked(agent().post(&format!("{}{path}", server_url())).header(api::KEY_HEADER, key).send_json(body)).map_err(err)?;
    json(r)
}

fn post_bytes(key: &str, path: &str, body: &[u8]) -> Result<BattleInfo, String> {
    let r = checked(agent().post(&format!("{}{path}", server_url())).header(api::KEY_HEADER, key).header("Content-Type", "application/octet-stream").send(body))
        .map_err(err)?;
    json(r)
}

/// Everything the server keeps about this PC's uploads (GDPR access), as pretty JSON.
pub fn my_data(key: &str) -> Result<String, String> {
    let r = checked(agent().get(&format!("{}/api/me", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    let v: serde_json::Value = json(r)?;
    serde_json::to_string_pretty(&v).map_err(|e| e.to_string())
}

/// Delete everything this PC uploaded (battles, codes, claimed names); returns how many battles.
pub fn delete_my_data(key: &str) -> Result<usize, String> {
    let r = checked(agent().delete(&format!("{}/api/me", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    let n = json(r)?;
    if let Some(p) = uploads_path() {
        let _ = std::fs::remove_file(p);
    }
    Ok(n)
}

/// The battles on the server that belong to this PC's player names (also those an older key of
/// the same player uploaded), newest first.
pub fn my_battles(key: &str) -> Result<Vec<BattleInfo>, String> {
    let r = checked(agent().get(&format!("{}/api/me", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    Ok(json::<api::MyData>(r)?.battles)
}

/// Delete one battle from the server by its id.
pub fn delete_battle(key: &str, id: &str) -> Result<(), String> {
    checked(agent().delete(&format!("{}/api/battles/{id}", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    let mut m = uploaded();
    m.retain(|_, v| v != id);
    if let (Some(p), Ok(b)) = (uploads_path(), serde_json::to_vec(&m)) {
        let _ = std::fs::write(p, b);
    }
    Ok(())
}

/// The server operator's contact (for "this player name belongs to another uploader").
pub fn server_contact() -> Result<String, String> {
    Ok(server_info()?.contact)
}

/// About the server: contact, whether names can be proven with a Wargaming login.
pub fn server_info() -> Result<api::ServerInfo, String> {
    let r = checked(agent().get(&format!("{}/api/info", server_url())).call()).map_err(err)?;
    json(r)
}

/// Start a Wargaming login for this PC's key; returns the page to open in the browser (always one
/// of Wargaming's own https sites). `port`: where this app listens for the result on this PC.
pub fn wg_login(key: &str, realm: &str, port: u16) -> Result<String, String> {
    let r = checked(agent().post(&format!("{}/api/auth/wg/start?realm={realm}&port={port}", server_url())).header(api::KEY_HEADER, key).send_empty()).map_err(err)?;
    let url = json::<api::WgLogin>(r)?.url;
    if !wargaming_url(&url) {
        return Err("the server sent an unexpected sign-in address".into());
    }
    Ok(url)
}

/// Collect the sign-in result with the code the browser brought to this PC; the proven names.
pub fn wg_finish(key: &str, code: &str) -> Result<Vec<String>, String> {
    let code: String = code.chars().filter(|c| c.is_ascii_alphanumeric()).take(64).collect();
    let r = checked(agent().post(&format!("{}/api/auth/wg/finish?code={code}", server_url())).header(api::KEY_HEADER, key).send_empty()).map_err(err)?;
    json(r)
}

/// An https address on one of Wargaming's own sites (strict host check).
pub fn wargaming_url(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    if host.is_empty() || host.contains(['@', '\\', ':', ' ']) || !host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-') {
        return false;
    }
    ["wargaming.net", "worldoftanks.eu", "worldoftanks.com", "worldoftanks.asia"].iter().any(|d| host == *d || host.ends_with(&format!(".{d}")))
}

/// A one-time link (valid a minute) that opens the website signed in as this PC's proven player.
pub fn website_link(key: &str) -> Result<String, String> {
    let r = checked(agent().post(&format!("{}/api/auth/handoff", server_url())).header(api::KEY_HEADER, key).send_empty()).map_err(err)?;
    let url = json::<api::WgLogin>(r)?.url;
    // Only this server's own sign-in link is opened.
    if !url.starts_with(&format!("{}/api/auth/handoff?t=", server_url())) || url.contains(char::is_whitespace) {
        return Err("the server sent an unexpected link".into());
    }
    Ok(url)
}

/// Player names (`REALM:name`) of this PC proven with a Wargaming login.
pub fn verified_names(key: &str) -> Result<Vec<String>, String> {
    let r = checked(agent().get(&format!("{}/api/me", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    Ok(json::<api::MyData>(r)?.verified)
}

/// Delete one uploaded replay from the server.
pub fn delete_upload(key: &str, file_name: &str) -> Result<(), String> {
    let mut m = uploaded();
    let Some(id) = m.remove(file_name) else { return Err("not uploaded".into()) };
    checked(agent().delete(&format!("{}/api/battles/{id}", server_url())).header(api::KEY_HEADER, key).call()).map_err(err)?;
    if let (Some(p), Ok(b)) = (uploads_path(), serde_json::to_vec(&m)) {
        let _ = std::fs::write(p, b);
    }
    Ok(())
}

pub fn privacy_url() -> String {
    format!("{}/privacy", server_url())
}

pub fn create_code(key: &str, days: u32) -> Result<CodeInfo, String> {
    post_json(key, "/api/codes", &NewCode { days })
}

pub fn revoke_code(key: &str, code: &str) -> Result<(), String> {
    checked(agent().delete(&format!("{}/api/codes/{}", server_url(), api::normalize_code(code))).header(api::KEY_HEADER, key).call()).map_err(err)?;
    Ok(())
}

/// Replay file name -> battle id on the server.
/// Shared game data this PC voted for, with a vote that counted: name -> (version, hash). Such
/// an asset isn't looked at again until the game version changes.
fn votes_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("asset-votes.json"))
}

fn load_votes() -> HashMap<String, (String, String)> {
    votes_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn uploads_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("uploads.json"))
}

/// What the app reads from replays, for `Worker::backfill`: raised when uploaded battles should
/// be sent again (2: trees' fall direction).
const BATTLE_DATA: u32 = 2;

/// Battles already brought up to date by `Worker::backfill`, per 3D format.
fn backfill_path() -> Option<PathBuf> {
    crate::dirs::config_dir().map(|d| d.join("backfilled.json"))
}

pub fn uploaded() -> HashMap<String, String> {
    uploads_path().and_then(|p| std::fs::read(p).ok()).and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn remember(file_name: &str, id: &str) {
    let mut m = uploaded();
    m.insert(file_name.to_string(), id.to_string());
    if let (Some(p), Ok(b)) = (uploads_path(), serde_json::to_vec(&m)) {
        let _ = std::fs::write(p, b);
    }
}

#[derive(Default, Clone)]
pub struct Status {
    /// No finished replay came after a live battle although the game should save one: ask the
    /// user where the replays are (the app shows the question and clears this).
    pub ask_replays: bool,
    /// One line for the replay list's status area.
    pub line: String,
    /// Queued past replays still to send.
    pub queued: usize,
}

enum Job {
    Replays(Vec<PathBuf>),
    Config(Config),
}

pub struct Uploader {
    jobs: mpsc::Sender<Job>,
    pub status: Arc<Mutex<Status>>,
    live: Arc<AtomicBool>,
}

impl Uploader {
    pub fn start(cfg: Config) -> Self {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(Status::default()));
        let live = Arc::new(AtomicBool::new(cfg.upload_live));
        let (st, lv) = (status.clone(), live.clone());
        std::thread::spawn(move || Worker { cfg, status: st, live: lv, checked: HashSet::new(), votes: load_votes(), current: None, last_archive: Instant::now(), pending: load_pending() }.run(rx));
        Uploader { jobs: tx, status, live }
    }

    pub fn upload(&self, paths: Vec<PathBuf>) {
        self.status.lock().unwrap().queued += paths.len();
        let _ = self.jobs.send(Job::Replays(paths));
    }

    pub fn set_config(&self, cfg: Config) {
        self.live.store(cfg.upload_live, Ordering::Relaxed);
        let _ = self.jobs.send(Job::Config(cfg));
    }
}

/// Upload replays right now on this thread (command line `--upload`); the web link of each.
pub fn upload_files(cfg: &Config, paths: &[PathBuf]) -> Vec<Result<String, String>> {
    let mut w = Worker { cfg: cfg.clone(), status: Default::default(), live: Default::default(), checked: HashSet::new(), votes: load_votes(), current: None, last_archive: Instant::now(), pending: load_pending() };
    paths.iter().map(|p| w.upload_replay(p, None).map(|id| battle_link(&id))).collect()
}

struct LiveUpload {
    id: Option<String>,
    key: (String, i32),
    sent_until: f32,
    last_len: u64,
    started: SystemTime,
    /// Set when `temp.wotreplay` went away: waiting for the final replay.
    ended: Option<Instant>,
    /// When `temp.wotreplay` last grew.
    changed: Instant,
    /// Already uploaded as interrupted (it stopped growing).
    interrupted: bool,
    /// The battle is over and the server was told (no longer live there).
    finished: bool,
    /// Vehicle ids of the battle and the player's (its results in the game's cache).
    ids: Vec<i32>,
    me: i32,
    /// A copy of the finished `temp.wotreplay` was uploaded (the game keeps no other).
    kept: bool,
    /// The results estimated from the recording so far (sent if no replay and no results come).
    estimate: Option<(i64, Option<u8>, Vec<i64>)>,
}

struct Worker {
    cfg: Config,
    status: Arc<Mutex<Status>>,
    live: Arc<AtomicBool>,
    /// Assets already checked this session.
    checked: HashSet<String>,
    /// Assets voted for with a vote that counted (see [`votes_path`]).
    votes: HashMap<String, (String, String)>,
    current: Option<LiveUpload>,
    last_archive: Instant,
    /// Uploads waiting for their battle results.
    pending: Vec<Pending>,
}

impl Worker {
    fn say(&self, s: impl Into<String>) {
        self.status.lock().unwrap().line = s.into();
    }

    fn run(mut self, rx: mpsc::Receiver<Job>) {
        self.report_replay_saving();
        if self.live.load(Ordering::Relaxed) {
            if let Err(e) = self.catch_up() {
                self.say(format!("Upload: {e}"));
            }
        }
        loop {
            match rx.recv_timeout(LIVE_EVERY) {
                Ok(Job::Config(c)) => {
                    self.cfg = c;
                    self.report_replay_saving();
                }
                Ok(Job::Replays(paths)) => {
                    let n = paths.len();
                    let (mut ok, mut failed) = (0, 0);
                    let mut stopped = None;
                    for (i, p) in paths.iter().enumerate() {
                        if stopped.is_none() {
                            // The server limits how fast one address may send ("too many requests"):
                            // then wait and try the same replay again, a little longer each time.
                            let mut wait = 5;
                            loop {
                                self.say(format!("Uploading {}/{n}", i + 1));
                                match self.upload_replay(p, None) {
                                    Ok(_) => ok += 1,
                                    Err(e) if e.contains("limit reached for today") => {
                                        stopped = Some(e);
                                        failed += 1;
                                    }
                                    Err(e) if e.contains("429") && e.contains("too many requests") && wait <= 120 => {
                                        self.say(format!("Uploading {}/{n}: the server asks to slow down, trying again in {wait} s", i + 1));
                                        std::thread::sleep(Duration::from_secs(wait));
                                        wait *= 2;
                                        continue;
                                    }
                                    Err(e) => {
                                        failed += 1;
                                        self.say(format!("Upload failed: {e}"));
                                    }
                                }
                                break;
                            }
                        } else {
                            failed += 1;
                        }
                        let mut s = self.status.lock().unwrap();
                        s.queued = s.queued.saturating_sub(1);
                    }
                    if let Some(e) = stopped {
                        self.say(format!("Uploaded {ok}; the server's daily limit was reached ({e}): {failed} not uploaded, try those again tomorrow (Upload... skips the ones already uploaded)"));
                    } else if failed == 0 {
                        self.say(format!("Uploaded {ok} replay{}", if ok == 1 { "" } else { "s" }));
                    } else {
                        let last = self.status.lock().unwrap().line.clone();
                        self.say(format!("Uploaded {ok}, {failed} failed ({last})"));
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return,
            }
            // Archive the game's cached battle results before it deletes them (once a minute).
            if self.last_archive.elapsed() > Duration::from_secs(60) {
                self.last_archive = Instant::now();
                self.resync_if_due();
                if crate::replay::cached_results::archive_new() > 0 && !self.cfg.replays_dir.is_empty() {
                    // A complete replay of a battle whose results were just archived teaches the layout.
                    crate::replay::cached_results::learn_from_folder(&self.cfg.finished_dir());
                }
                self.retry_pending();
            }
            if self.live.load(Ordering::Relaxed) {
                if let Err(e) = self.live_tick() {
                    self.say(format!("Live upload: {e}"));
                }
            }
        }
    }

    fn engine(&self) -> Result<Arc<Engine>, String> {
        get_engine(None, &self.cfg.game_dir)
    }

    /// What the server serves for an asset: `None` if it has none, else (version, hash).
    fn asset_head(name: &str) -> Result<Option<(String, String)>, NetErr> {
        match checked(agent().head(&format!("{}/api/assets/{name}", server_url())).call()) {
            Ok(r) => Ok(Some((header(&r, api::VERSION_HEADER).unwrap_or_default(), header(&r, api::HASH_HEADER).unwrap_or_default()))),
            Err(NetErr::Status(404, _)) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// Whether this PC already voted for this asset with this game version.
    fn voted(&self, name: &str, version: &str) -> bool {
        self.votes.get(name).is_some_and(|(v, _)| v == version)
    }

    /// Give the server our copy of an asset (made from this PC's game files): uploaded if the
    /// server lacks it, otherwise just a vote for it. The server serves the copy most apps agree
    /// on, so garbage someone uploaded first doesn't stay.
    fn sync_asset(&mut self, name: &str, version: &str, head: Option<(String, String)>, body: Vec<u8>) -> Result<(), String> {
        // Data from an older game version than the server's: no vote (it would be out of date).
        if let Some((v, _)) = &head {
            if crate::app::update::newer(v, version) {
                return Ok(());
            }
        }
        let hash = crate::net::sha256_hex(&body);
        let url = format!("{}/api/assets/{name}", server_url());
        let put = |url: &str| checked(agent().put(url).query("version", version).header(api::KEY_HEADER, &self.cfg.upload_key).send(&body[..])).map_err(err);
        let mut res: api::AssetVote = if head.is_none() {
            json(put(&url)?)?
        } else {
            let r = checked(agent().post(&format!("{url}/vote")).query("version", version).query("hash", &hash).header(api::KEY_HEADER, &self.cfg.upload_key).send_empty());
            match r {
                Ok(r) => json(r)?,
                // An older server without votes: it takes the upload (or keeps its copy).
                Err(NetErr::Status(404 | 405, _)) => {
                    let _ = put(&url);
                    api::AssetVote::default()
                }
                Err(e) => return Err(err(e)),
            }
        };
        if res.upload {
            res = json(put(&url)?)?;
        }
        if res.counted {
            self.votes.insert(name.to_string(), (version.to_string(), hash));
            if let (Some(p), Ok(b)) = (votes_path(), serde_json::to_vec(&self.votes)) {
                if let Some(d) = p.parent() {
                    let _ = std::fs::create_dir_all(d);
                }
                let _ = std::fs::write(p, b);
            }
        }
        Ok(())
    }

    fn ensure_assets(&mut self, engine: &Engine, map: &str, version: &str) -> Result<(), String> {
        let version = api::asset_version(version);
        let version = version.as_str();
        for name in [api::map_asset(map), crate::net::ICONS_ASSET.to_string()] {
            if !self.checked.insert(name.clone()) {
                continue;
            }
            let head = match Self::asset_head(&name) {
                Ok(h) => h,
                Err(e) => {
                    self.checked.remove(&name);
                    return Err(err(e));
                }
            };
            // Voted for before and still served: nothing to do (a server that lost it gets it again).
            if self.voted(&name, version) && head.is_some() {
                continue;
            }
            let body = if name == crate::net::ICONS_ASSET {
                crate::net::encode_pack(&crate::net::icon_pack(&engine.game))
            } else {
                match crate::net::map_pack(&engine.game, map) {
                    Some(p) => crate::net::encode_pack(&p),
                    None => continue,
                }
            };
            if let Err(e) = self.sync_asset(&name, version, head, body) {
                self.checked.remove(&name);
                return Err(e);
            }
        }
        Ok(())
    }

    fn new_battle(&self, engine: &Engine, path: &Path, b: &Battle, live: bool) -> Result<BattleInfo, String> {
        let e = entry(engine, path, b).ok_or("not a replay")?;
        let nb = NewBattle {
            player: e.player_name,
            realm: b.server_realm.clone(),
            map: b.map.clone(),
            map_display: e.map,
            mode: e.mode,
            tank: e.tank,
            date: e.date,
            version: e.version,
            live,
            file_name: if live { String::new() } else { path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default() },
            arena_id: b.arena_id,
            vehicle_ids: b.vehicles.keys().copied().collect(),
            players: b.vehicles.values().map(|v| v.name.clone()).filter(|n| !n.is_empty()).collect(),
            // Teammates: while live, a viewing code of this player also shows their viewpoints.
            allies: b.vehicles.values().filter(|v| v.team == b.recorder_team).map(|v| v.name.clone()).filter(|n| !n.is_empty()).collect(),
            roster: b
                .vehicles
                .values()
                .filter(|v| !v.name.is_empty())
                .map(|v| crate::net::api::RosterPlayer { name: v.name.clone(), tank: v.tank_name.clone(), team: v.team, clan: v.clan.clone() })
                .collect(),
        };
        post_json(&self.cfg.upload_key, "/api/battles", &nb)
    }

    /// Send a finished replay (complete, replacing whatever the server had for `id`).
    fn upload_replay(&mut self, path: &Path, id: Option<String>) -> Result<String, String> {
        self.upload_replay_as(path, id, false)
    }

    /// `interrupted`: a recording that stopped before the battle ended (shown as such).
    fn upload_replay_as(&mut self, path: &Path, id: Option<String>, interrupted: bool) -> Result<String, String> {
        let engine = self.engine()?;
        let battle = Battle::load(path, &engine.game, &engine.defs).map_err(|e| e.to_string())?;
        let id = match id {
            Some(id) => id,
            None => {
                let info = self.new_battle(&engine, path, &battle, false)?;
                // Complete on the server (the original replay is there): only the 3D data may be missing.
                if info.size > 0 && !info.live && info.replay_size > 0 {
                    remember(&file_name(path), &info.id);
                    let version = super::library::summarize(path, Some(&engine.game)).map(|e| e.version).unwrap_or_default();
                    let _ = self.ensure_assets(&engine, &battle.map, &version);
                    let _ = self.ensure_3d(&engine, &battle, &version);
                    return Ok(info.id);
                }
                info.id
            }
        };
        let summary = super::library::summarize(path, Some(&engine.game));
        let version = summary.as_ref().map(|e| e.version.clone()).unwrap_or_default();
        self.ensure_assets(&engine, &battle.map, &version)?;
        let mut q = String::from("reset=1&finish=1");
        // No battle results (yet): estimated from the recording until the game's come.
        let no_results = battle.vehicles.values().all(|v| v.final_stats.is_none()) && summary.as_ref().is_none_or(|e| e.outcome.is_none());
        match battle.estimate_own_results().filter(|_| no_results) {
            Some(est) => q += &estimate_query(est),
            None => q += &result_query(summary.as_ref()),
        }
        if interrupted {
            q += "&interrupted=1";
        }
        post_bytes(&self.cfg.upload_key, &format!("/api/battles/{id}/frames?{q}"), &wire::encode_frame(&battle, 0.0))?;
        // The original replay file too (kept private on the server, for features that need more of it later).
        if let Ok(raw) = std::fs::read(path) {
            if full_replay(&raw) {
                checked(agent().put(&format!("{}/api/battles/{id}/replay", server_url())).header(api::KEY_HEADER, &self.cfg.upload_key).send(&raw[..])).map_err(err)?;
            }
        }
        remember(&file_name(path), &id);
        // No battle results yet (left early, interrupted): sent again once the game has them.
        self.pending.retain(|p| p.id != id);
        if battle.vehicles.values().all(|v| v.final_stats.is_none()) {
            self.pending.push(Pending { path: path.to_path_buf(), id: id.clone(), ids: battle.vehicles.keys().copied().collect(), interrupted, since: now_secs(), me: battle.recorder_vehicle.unwrap_or(0) });
        }
        save_pending(&self.pending);
        // 3D data for the web viewer (after the battle only: building it is heavy).
        if let Err(e) = self.ensure_3d(&engine, &battle, &version) {
            self.say(format!("3D data upload: {e}"));
        }
        Ok(id)
    }

    /// Bring the server's 3D data for an uploaded battle up to date (the battle itself unchanged).
    fn update_3d(&mut self, path: &Path) -> Result<(), String> {
        let engine = self.engine()?;
        let battle = Battle::load(path, &engine.game, &engine.defs).map_err(|e| e.to_string())?;
        let version = super::library::summarize(path, Some(&engine.game)).map(|e| e.version).unwrap_or_default();
        self.ensure_assets(&engine, &battle.map, &version)?;
        self.ensure_3d(&engine, &battle, &version)
    }

    /// Upload the web 3D packs (terrain, map objects for this mode, tanks, map-event prefabs)
    /// the server doesn't have yet for this client version.
    fn ensure_3d(&mut self, engine: &Engine, b: &Battle, version: &str) -> Result<(), String> {
        let version = api::asset_version(version);
        let version = version.as_str();
        use crate::gamedata::webpack as wp;
        let Some(cache) = engine.cache3d.as_ref() else { return Ok(()) };
        let gd = &engine.game;
        let mut wanted: Vec<(String, Box<dyn Fn() -> Option<Vec<u8>> + '_>)> = vec![
            (wp::terrain_asset(&b.map), Box::new(|| cache.terrain(gd, &b.map).map(|t| wp::terrain_pack(&t)))),
            (wp::scene_asset(&b.map, b.scene_mask()), Box::new(|| cache.scene(gd, &b.map, b.scene_mask()).map(|s| wp::scene_pack(&s)))),
        ];
        let mut types: Vec<&String> = b.vehicles.values().map(|v| &v.vehicle_type).filter(|t| !t.is_empty()).collect();
        types.sort();
        types.dedup();
        for vt in types {
            wanted.push((wp::tank_asset(vt), Box::new(move || cache.tank(gd, vt).map(|t| wp::tank_pack(&t)))));
        }
        let mut prefabs: Vec<&String> = b.scenario.iter().map(|s| &s.prefab).collect();
        prefabs.sort();
        prefabs.dedup();
        for pf in prefabs {
            wanted.push((wp::prefab_asset(pf), Box::new(move || cache.prefab(gd, pf).map(|m| wp::mesh_pack(&m)))));
        }
        // What the server lacks; announced first, so web viewers waiting for it show progress.
        // A vote with this game version is not enough here: what the app builds changes with app
        // updates (e.g. trees added), so the content is compared below.
        let mut todo = Vec::new();
        for (name, make) in wanted {
            if self.checked.contains(&name) {
                continue;
            }
            let head = Self::asset_head(&name).map_err(err)?;
            todo.push((name, make, head));
        }
        // The ones the server lacks are announced first (web viewers waiting for them show it).
        let missing: Vec<&String> = todo.iter().filter(|t| t.2.is_none()).map(|t| &t.0).collect();
        if !missing.is_empty() {
            let _ = agent().post(&format!("{}/api/asset-expect", server_url())).header(api::KEY_HEADER, &self.cfg.upload_key).send_json(&missing);
        }
        // Missing ones first: viewers may be waiting for them.
        todo.sort_by_key(|t| t.2.is_some());
        for (name, make, head) in todo {
            if let Some(body) = make() {
                // Already voted for exactly this content, and the server serves it: nothing to do.
                let hash = crate::net::sha256_hex(&body);
                let same = self.votes.get(&name).is_some_and(|(v, h)| v == version && *h == hash);
                let served = head.as_ref().is_some_and(|(_, h)| *h == hash);
                if !(same && served) {
                    self.sync_asset(&name, version, head, body)?;
                }
            }
            self.checked.insert(name);
        }
        Ok(())
    }

    /// Battles uploaded before the current 3D format (or before rosters were sent): sent again
    /// through the "already on the server" path, which adds the roster and the current 3D data
    /// (e.g. a scene the web viewer lacks for that battle's map objects). Once per battle and
    /// format; stops when a battle starts.
    fn backfill(&mut self, mine: &[BattleInfo]) {
        let Some(path) = backfill_path() else { return };
        // Also when what the app reads from replays grows (BATTLE_DATA): then the battle itself
        // is sent again too.
        let key = format!("{}-{BATTLE_DATA}", crate::gamedata::cache3d::FORMAT);
        let mut done: HashMap<String, Vec<String>> = std::fs::read(&path).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
        // Battles already sent again for this BATTLE_DATA (under an older 3D format): only
        // their 3D data is brought up to date.
        let suffix = format!("-{BATTLE_DATA}");
        let sent: HashSet<String> = done.iter().filter(|(k, _)| **k != key && k.ends_with(&suffix)).flat_map(|(_, v)| v.iter().cloned()).collect();
        done.retain(|k, _| *k == key);
        let mut list = done.remove(&key).unwrap_or_default();
        let dir = PathBuf::from(&self.cfg.replays_dir);
        let on_server: HashSet<&str> = mine.iter().filter(|b| !b.live && b.size > 0).map(|b| b.file_name.as_str()).collect();
        let todo: Vec<(PathBuf, String)> = uploaded()
            .into_iter()
            .filter(|(f, _)| on_server.contains(f.as_str()) && !list.contains(f))
            .map(|(f, id)| (dir.join(f), id))
            .filter(|(p, _)| p.is_file())
            .collect();
        let n = todo.len();
        for (i, (p, id)) in todo.into_iter().enumerate() {
            // A battle is being recorded: the live upload comes first.
            if std::fs::metadata(dir.join("temp.wotreplay")).is_ok_and(|m| m.len() > 0) {
                break;
            }
            self.say(format!("Updating the website's data for uploaded battles ({}/{n})", i + 1));
            // Sent in full (battle data and 3D) under its id, or only the 3D data.
            let r = if sent.contains(&file_name(&p)) { self.update_3d(&p) } else { self.upload_replay(&p, Some(id)).map(|_| ()) };
            if r.is_ok() {
                list.push(file_name(&p));
                done.insert(key.clone(), list.clone());
                if let Ok(b) = serde_json::to_vec(&done) {
                    let _ = std::fs::write(&path, b);
                }
            }
        }
        if n > 0 {
            self.say("Website data of uploaded battles is up to date");
        }
    }

    fn live_tick(&mut self) -> Result<(), String> {
        let dir = PathBuf::from(&self.cfg.replays_dir);
        let temp = dir.join("temp.wotreplay");
        // After a battle the game leaves the file in place, empty: that counts as no battle.
        match std::fs::metadata(&temp).ok().map(|m| m.len()).filter(|&l| l > 0) {
            Some(len) => {
                if let Some(c) = self.current.as_mut().filter(|c| c.last_len == len && c.ended.is_none()) {
                    // Over and no longer growing, but still there: the game keeps only this file
                    // (replays setting "Last"), no finished replay will come. A copy of it is the
                    // finished battle (a finished replay that still comes replaces it).
                    if c.finished && !c.kept && c.changed.elapsed() > kept_after() {
                        c.kept = true;
                        let id = c.id.clone();
                        return self.upload_kept(&temp, id);
                    }
                    // Not growing any more: the game crashed or lost the connection.
                    if !c.kept && !c.interrupted && c.changed.elapsed() > interrupted_after() {
                        c.interrupted = true;
                        let id = c.id.clone();
                        return self.upload_interrupted(&temp, id);
                    }
                    return Ok(());
                }
                let engine = self.engine()?;
                let Ok(battle) = Battle::load(&temp, &engine.game, &engine.defs) else { return Ok(()) };
                let key = (battle.map.clone(), battle.recorder_vehicle.unwrap_or(0));
                if self.current.as_ref().map_or(true, |c| c.key != key || len < c.last_len) {
                    self.finish_previous();
                    self.report_replay_saving();
                    let (ids, me) = (battle.vehicles.keys().copied().collect(), battle.recorder_vehicle.unwrap_or(0));
                    self.current = Some(LiveUpload { id: None, key, sent_until: 0.0, last_len: 0, started: SystemTime::now(), ended: None, changed: Instant::now(), interrupted: false, finished: false, ids, me, kept: false, estimate: None });
                    set_marker(SystemTime::now());
                }
                if self.current.as_ref().unwrap().id.is_none() {
                    let info = self.new_battle(&engine, &temp, &battle, true)?;
                    let version = entry(&engine, &temp, &battle).map(|e| e.version).unwrap_or_default();
                    self.ensure_assets(&engine, &battle.map, &version)?;
                    self.current.as_mut().unwrap().id = Some(info.id);
                    // The map's 3D data now, if wanted (heavy: its own thread, live updates go on);
                    // otherwise after the battle, with the final upload.
                    if self.cfg.upload_3d_during_battle {
                        let mut w = Worker {
                            cfg: self.cfg.clone(),
                            status: self.status.clone(),
                            live: self.live.clone(),
                            checked: HashSet::new(),
                            votes: load_votes(),
                            current: None,
                            last_archive: Instant::now(),
                            pending: Vec::new(),
                        };
                        let (engine, battle) = (engine.clone(), battle.clone());
                        std::thread::spawn(move || {
                            if let Err(e) = w.ensure_3d(&engine, &battle, &version) {
                                w.say(format!("3D data upload: {e}"));
                            }
                        });
                    }
                }
                let c = self.current.as_mut().unwrap();
                c.estimate = battle.estimate_own_results();
                if c.finished {
                    // Over: the full replay follows when the game writes it.
                    c.last_len = len;
                    c.changed = Instant::now();
                    return Ok(());
                }
                let from = if c.sent_until > 0.0 { (c.sent_until - LIVE_OVERLAP).max(0.001) } else { 0.0 };
                let id = c.id.clone().unwrap();
                // The first upload (also after an app restart, onto the same entry) replaces its data.
                let reset = if from == 0.0 { "?reset=1" } else { "" };
                // The battle is over in the recording: no longer live on the website, right away.
                let over = battle.periods.iter().any(|p| p.1 == crate::replay::battle::Period::AfterBattle);
                let finish = if !over { "" } else if reset.is_empty() { "?finish=1" } else { "&finish=1" };
                post_bytes(&self.cfg.upload_key, &format!("/api/battles/{id}/frames{reset}{finish}"), &wire::encode_frame(&battle, from))?;
                c.finished = over;
                c.sent_until = battle.duration;
                c.last_len = len;
                c.changed = Instant::now();
                c.ended = None;
                self.say(format!("Live battle on {} is being uploaded", battle.map_display));
            }
            None => {
                let Some(c) = self.current.as_mut() else { return Ok(()) };
                let ended = *c.ended.get_or_insert_with(Instant::now);
                // The game is back in the garage: the battle is not live any more.
                if let (false, Some(id)) = (c.finished, c.id.clone()) {
                    c.finished = true;
                    let _ = post_bytes(&self.cfg.upload_key, &format!("/api/battles/{id}/frames?finish=1"), &[]);
                }
                // The game writes the replay under its final name when the battle is left.
                let started = c.started;
                let newest = newest_replay(&self.cfg, started);
                if let Some(p) = newest {
                    // Give the game a moment to finish writing it.
                    if ended.elapsed() > Duration::from_secs(5) {
                        let id = c.id.clone();
                        self.current = None;
                        self.say("Uploading the finished battle");
                        self.upload_replay(&p, id)?;
                        clear_marker();
                        self.say("Battle uploaded");
                    }
                } else if ended.elapsed() > FINAL_WAIT {
                    // The game should have saved one: ask where the replays are (unless the user said).
                    let game = super::game_prefs::replay_saving();
                    if self.cfg.replays_saving.is_empty() && !matches!(game, super::game_prefs::ReplaySaving::Last | super::game_prefs::ReplaySaving::Off) {
                        self.status.lock().unwrap().ask_replays = true;
                    }
                    self.finish_previous();
                }
            }
        }
        Ok(())
    }

    /// Tells the server (it logs it) how this PC's replays are saved, when that changed: the game's
    /// setting, or what the user said when no finished replay came.
    fn report_replay_saving(&mut self) {
        if self.cfg.upload_key.is_empty() || !self.cfg.upload_consent {
            return;
        }
        let game = super::game_prefs::replay_saving();
        let (saving, source) = match self.cfg.replays_saving.as_str() {
            "none" => ("last", "user"),
            "folder" => ("all", "user"),
            _ => (game.name(), "game"),
        };
        let folder = if self.cfg.finished_replays_dir.trim().is_empty() { "default" } else { "other" };
        let q = format!("saving={saving}&source={source}&folder={folder}&game={}", game.name());
        let file = crate::dirs::config_dir().map(|d| d.join("replays_reported.txt"));
        if file.as_ref().and_then(|f| std::fs::read_to_string(f).ok()).as_deref() == Some(q.as_str()) {
            return;
        }
        if post_bytes(&self.cfg.upload_key, &format!("/api/me/replays?{q}"), &[]).is_ok() {
            if let Some(f) = file {
                let _ = std::fs::write(f, &q);
            }
        }
        if game == super::game_prefs::ReplaySaving::Off && source == "game" {
            self.say("The game records no battles (its setting \"Battle replays\" is off): turn it on to upload them");
        }
    }

    /// The game keeps only `temp.wotreplay` (and overwrites it with the next battle): upload a
    /// copy of the finished battle; its results follow from the game's cache.
    fn upload_kept(&mut self, temp: &Path, id: Option<String>) -> Result<(), String> {
        let dir = interrupted_dir().ok_or("no app folder")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        // Old copies: their results were added (or never came) long ago.
        let t = SystemTime::now();
        for e in std::fs::read_dir(&dir).into_iter().flatten().flatten() {
            let old = e.metadata().ok().and_then(|m| m.modified().ok()).and_then(|m| t.duration_since(m).ok()).is_some_and(|a| a.as_secs() > KEPT_DAYS * 86400);
            if old && e.file_name().to_string_lossy().starts_with("battle_") {
                let _ = std::fs::remove_file(e.path());
            }
        }
        let copy = dir.join(format!("battle_{}.wotreplay", now_secs()));
        std::fs::copy(temp, &copy).map_err(|e| e.to_string())?;
        self.say("Uploading the finished battle (the game keeps no replay of it: a copy was made)");
        self.upload_replay_as(&copy, id, false)?;
        clear_marker();
        self.say("Battle uploaded");
        Ok(())
    }

    /// The battle stopped without its replay (game crash, disconnect): keep a copy of what the
    /// game recorded (it reuses its temp file) and upload that, marked as interrupted.
    fn upload_interrupted(&mut self, temp: &Path, id: Option<String>) -> Result<(), String> {
        let dir = interrupted_dir().ok_or("no app folder")?;
        std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let copy = dir.join(format!("interrupted_{}.wotreplay", now_secs()));
        std::fs::copy(temp, &copy).map_err(|e| e.to_string())?;
        self.say("The battle stopped (game closed or connection lost): uploading what was recorded");
        self.upload_replay_as(&copy, id, true)?;
        clear_marker();
        self.say("Interrupted battle uploaded");
        Ok(())
    }

    /// The app was closed during a battle: upload that battle now (its replay, or what the game
    /// recorded if the game stopped too).
    fn catch_up(&mut self) -> Result<(), String> {
        let Some(started) = read_marker() else { return Ok(()) };
        let dir = PathBuf::from(&self.cfg.replays_dir);
        let since = std::time::UNIX_EPOCH + Duration::from_secs(started.saturating_sub(60));
        let replay = newest_replay(&self.cfg, since);
        if let Some(p) = replay {
            if !uploaded().contains_key(&file_name(&p)) {
                self.say("Uploading the battle played while LiveReplay was closed");
                self.upload_replay(&p, None)?;
            }
            clear_marker();
            return Ok(());
        }
        let temp = dir.join("temp.wotreplay");
        let stale = std::fs::metadata(&temp)
            .ok()
            .filter(|m| m.len() > 0)
            .and_then(|m| m.modified().ok())
            .is_some_and(|m| m >= since && m.elapsed().is_ok_and(|e| e > interrupted_after()));
        if stale {
            self.upload_interrupted(&temp, None)?;
        } else if std::fs::metadata(&temp).map_or(true, |m| m.len() == 0) {
            // Nothing left of it.
            clear_marker();
        }
        // Otherwise the battle is still running: the live tick takes it from here.
        Ok(())
    }

    /// Every few hours (and soon after start): battles on the server without results whose
    /// replay with results is here (a live upload whose finished replay never followed: app
    /// closed, upload failed, next battle started first) are uploaded again with the replay.
    fn resync_if_due(&mut self) {
        static LAST: Mutex<Option<Instant>> = Mutex::new(None);
        {
            let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
            if last.is_some_and(|t| t.elapsed() < RESYNC_EVERY) || self.current.is_some() || self.cfg.upload_key.is_empty() || !self.cfg.upload_consent {
                return;
            }
            *last = Some(Instant::now());
        }
        let Ok(mine) = my_battles(&self.cfg.upload_key) else { return };
        let local = super::library::cached();
        // Battles that have data but no result yet on the server (uploaded before results were
        // sent): only the result numbers are sent, no new upload.
        let mut added = 0;
        for (id, e) in result_matches(&mine, &local) {
            // `damage=..&outcome=..&stats=..` (the query starts with '&').
            let q = format!("/api/battles/{id}/results?{}", result_query(Some(e)).trim_start_matches('&'));
            match post_bytes(&self.cfg.upload_key, &q, &[]) {
                Ok(_) => added += 1,
                Err(e) => {
                    self.say(format!("Adding results to a battle on the server failed: {e}"));
                    break;
                }
            }
        }
        if added > 0 {
            self.say(format!("Added win/loss and stats to {added} battles on the server"));
        }
        let todo = resync_matches(&mine, &local);
        if !todo.is_empty() {
            let n = todo.len();
            let mut ok = 0;
            for p in todo {
                if self.upload_replay(&p, None).is_ok() {
                    ok += 1;
                }
            }
            self.say(format!("Added the results of {ok} of {n} battles on the server that had none"));
        }
        self.backfill(&mine);
    }

    /// Battles uploaded without results: once the game has them (it writes them a while after
    /// the battle, also when it was left early), send the battle again with them.
    fn retry_pending(&mut self) {
        let t = now_secs();
        self.pending.retain(|p| t.saturating_sub(p.since) < RESULTS_WAIT_SECS && (p.results_only() || p.path.exists()));
        let ready: Vec<Pending> = self.pending.iter().filter(|p| crate::replay::cached_results::results_for(&p.ids).is_some()).cloned().collect();
        for p in ready {
            if p.results_only() {
                // Only the result numbers (no replay here to send).
                let Some((damage, outcome, stats)) = super::library::cached_own_stats(&p.ids, p.me) else {
                    self.pending.retain(|q| q.id != p.id);
                    continue;
                };
                let e = super::library::ReplayEntry { damage, outcome, stats, ..Default::default() };
                let q = format!("/api/battles/{}/results?{}", p.id, result_query(Some(&e)).trim_start_matches('&'));
                if post_bytes(&self.cfg.upload_key, &q, &[]).is_ok() {
                    self.pending.retain(|q| q.id != p.id);
                    self.say("Battle results added to a live battle");
                }
            } else if self.upload_replay_as(&p.path, Some(p.id.clone()), p.interrupted).is_ok() {
                self.say("Battle results added to an uploaded battle");
            }
        }
        save_pending(&self.pending);
    }

    /// Mark the current live upload finished as it is (no final replay came: the game saves none,
    /// or the next battle started first). Its results are sent once the game's cache has them.
    fn finish_previous(&mut self) {
        let Some(c) = self.current.take() else { return };
        let Some(id) = c.id else { return };
        let _ = post_bytes(&self.cfg.upload_key, &format!("/api/battles/{id}/frames?finish=1"), &[]);
        // Until then: the results as far as the recording shows them.
        if let Some(est) = c.estimate.clone().filter(|_| !self.pending.iter().any(|p| p.id == id)) {
            let _ = post_bytes(&self.cfg.upload_key, &format!("/api/battles/{id}/results?{}", estimate_query(est).trim_start_matches('&')), &[]);
        }
        if c.me != 0 && !c.ids.is_empty() && !self.pending.iter().any(|p| p.id == id) {
            self.pending.push(Pending { path: PathBuf::new(), id, ids: c.ids, interrupted: false, since: now_secs(), me: c.me });
            save_pending(&self.pending);
        }
    }
}

/// The newest finished replay written since `since` (not the recording in progress), in the
/// replays folder or the folder for finished replays.
fn newest_replay(cfg: &Config, since: SystemTime) -> Option<PathBuf> {
    let mut dirs = vec![PathBuf::from(&cfg.replays_dir)];
    if cfg.finished_dir() != dirs[0] {
        dirs.push(cfg.finished_dir());
    }
    dirs.iter()
        .flat_map(|d| std::fs::read_dir(d).into_iter().flatten().flatten())
        .filter(|e| e.path().extension().is_some_and(|x| x == "wotreplay") && e.file_name() != "temp.wotreplay")
        .filter_map(|e| Some((e.metadata().ok()?.modified().ok()?, e.path())))
        .filter(|(m, _)| *m >= since)
        .max_by_key(|(m, _)| *m)
        .map(|(_, p)| p)
}

/// How often battles without results on the server are compared with the replays here.
const RESYNC_EVERY: Duration = Duration::from_secs(6 * 3600);

/// A game date ("dd.mm.yyyy hh:mm:ss") in seconds, for comparing two dates.
fn date_secs(d: &str) -> Option<i64> {
    let n: Vec<i64> = d.split(|c: char| !c.is_ascii_digit()).filter(|s| !s.is_empty()).map(|s| s.parse().ok()).collect::<Option<_>>()?;
    let [day, m, y, h, mi, s] = n[..] else { return None };
    if !(1..=12).contains(&m) || !(1..=31).contains(&day) {
        return None;
    }
    let y = y - i64::from(m <= 2);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    Some((era * 146_097 + doe - 719_468) * 86400 + h * 3600 + mi * 60 + s)
}

/// Replays here (with results) of battles that are on the server without results: same player,
/// map and tank, started within 3 minutes of each other (a live upload dates the battle by its
/// start, the replay by when the game wrote its header).
fn resync_matches(mine: &[BattleInfo], local: &[super::library::ReplayEntry]) -> Vec<PathBuf> {
    let mut out = Vec::new();
    // Unknown damage (-1): the battle never got its results; uploaded again with the replay.
    for b in mine.iter().filter(|b| !b.live && b.damage < 0) {
        let Some(t) = date_secs(&b.date) else { continue };
        let found = local.iter().filter(|e| e.damage >= 0 && e.player_name.eq_ignore_ascii_case(&b.player) && e.map == b.map_display && e.tank == b.tank).find(|e| date_secs(&e.date).is_some_and(|u| (u - t).abs() <= 180));
        if let Some(e) = found {
            let p = PathBuf::from(&e.path);
            if p.exists() && !out.contains(&p) {
                out.push(p);
            }
        }
    }
    out
}

/// The web link of a replay here that is on the server (also when it was uploaded live, or from
/// another install of this player, so it is not in this PC's upload list): found among this PC's
/// battles by player, map, tank and start time (within 3 minutes), then remembered.
pub fn find_battle_link(key: &str, e: &super::library::ReplayEntry) -> Option<String> {
    let mine = my_battles(key).ok()?;
    let t = date_secs(&e.date)?;
    let b = mine.iter().find(|b| b.player.eq_ignore_ascii_case(&e.player_name) && b.map_display == e.map && b.tank == e.tank && date_secs(&b.date).is_some_and(|u| (u - t).abs() <= 180))?;
    remember(&file_name(Path::new(&e.path)), &b.id);
    Some(battle_link(&b.id))
}

/// Battles on the server with known damage but no result (win/loss, stats), matched with the replays
/// here that have them (same player, map, tank, start within 3 minutes).
fn result_matches<'a>(mine: &[BattleInfo], local: &'a [super::library::ReplayEntry]) -> Vec<(String, &'a super::library::ReplayEntry)> {
    let mut out = Vec::new();
    // Also battles with 0 damage (a real 0: the result is just as known).
    for b in mine.iter().filter(|b| !b.live && b.damage >= 0 && b.outcome.is_none()) {
        let Some(t) = date_secs(&b.date) else { continue };
        if let Some(e) = local.iter().filter(|e| e.outcome.is_some() && e.player_name.eq_ignore_ascii_case(&b.player) && e.map == b.map_display && e.tank == b.tank).find(|e| date_secs(&e.date).is_some_and(|u| (u - t).abs() <= 180)) {
            out.push((b.id.clone(), e));
        }
    }
    out
}

fn file_name(p: &Path) -> String {
    p.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

/// Results estimated from the recording, for the frames or results upload (marked `estimated`).
fn estimate_query((damage, outcome, stats): (i64, Option<u8>, Vec<i64>)) -> String {
    let e = super::library::ReplayEntry { damage, outcome, stats, ..Default::default() };
    format!("{}&estimated=1", result_query(Some(&e)))
}

/// The uploader's results for the frames upload (`&damage=..&outcome=..&stats=..`). Unknown stays
/// unknown (-1 / no outcome, shown as "-") until the game has the results of a battle that was left
/// early or interrupted.
fn result_query(e: Option<&super::library::ReplayEntry>) -> String {
    let damage = e.map(|e| e.damage).filter(|&d| d >= 0).unwrap_or(-1);
    let mut q = format!("&damage={damage}");
    if let Some(o) = e.and_then(|e| e.outcome) {
        q += &format!("&outcome={o}");
    }
    if let Some(e) = e.filter(|e| e.stats.iter().any(|&v| v >= 0)) {
        q += "&stats=";
        q += &e.stats.iter().take(api::MAX_STATS).map(|v| (*v).max(-1).to_string()).collect::<Vec<_>>().join(",");
    }
    q
}

/// The list summary of a replay, or of the battle in progress (no header yet).
fn entry(engine: &Engine, path: &Path, b: &Battle) -> Option<super::library::ReplayEntry> {
    super::library::summarize(path, Some(&engine.game)).or_else(|| b.live.then(|| super::library::live_entry(path, b, &engine.game)))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against a running server (`LIVEREPLAY_SERVER`, with `LIVEREPLAY_HOME` set to a scratch
    /// folder): garbage uploaded first is replaced once a real app votes for its own copy, and
    /// its counted vote is remembered.
    #[test]
    #[ignore]
    fn asset_votes_against_server() {
        let worker = |key: &str| Worker {
            cfg: Config { upload_key: key.into(), ..Default::default() },
            status: Default::default(),
            live: Default::default(),
            checked: HashSet::new(),
            votes: HashMap::new(),
            current: None,
            last_archive: Instant::now(),
            pending: Vec::new(),
        };
        let (a, c) = ("a".repeat(40), "c".repeat(40));
        // A has a real battle with data (so its vote counts); C has none.
        let nb = NewBattle { player: "Alice".into(), realm: "EU".into(), map: "m".into(), arena_id: 5, live: true, ..Default::default() };
        let info: BattleInfo = post_json(&a, "/api/battles", &nb).unwrap();
        post_bytes(&a, &format!("/api/battles/{}/frames", info.id), &[1, 0, 0, 0, 7]).unwrap();
        let (garbage, good) = (b"garbage".to_vec(), b"the real map".to_vec());
        let mut wc = worker(&c);
        wc.sync_asset("map-m", "1.0", Worker::asset_head("map-m").unwrap_or(None), garbage).unwrap();
        assert!(wc.votes.is_empty(), "C's vote doesn't count");
        let mut wa = worker(&a);
        let head = Worker::asset_head("map-m").unwrap_or(None);
        assert!(head.is_some());
        wa.sync_asset("map-m", "1.0", head, good.clone()).unwrap();
        assert!(wa.voted("map-m", "1.0"));
        let (_, hash) = Worker::asset_head("map-m").unwrap_or(None).unwrap();
        assert_eq!(hash, crate::net::sha256_hex(&good), "A's copy is served now");
        assert!(load_votes().contains_key("map-m"));
        // Single battles: listed and deleted by id.
        assert_eq!(my_battles(&a).unwrap().len(), 1);
        delete_battle(&a, &info.id).unwrap();
        assert!(my_battles(&a).unwrap().is_empty());
        assert!(server_contact().is_ok());
    }

    /// The results estimated from a recording next to the game's own (`LIVEREPLAY_TEST_REPLAYS`:
    /// replays with results, separated by `;`): printed side by side.
    #[test]
    #[ignore]
    fn estimate_vs_real_results() {
        let engine = get_engine(None, &Config::load().game_dir).unwrap();
        for p in std::env::var("LIVEREPLAY_TEST_REPLAYS").unwrap().split(';').filter(|p| !p.is_empty()) {
            let b = Battle::load(Path::new(p), &engine.game, &engine.defs).unwrap();
            let est = b.estimate_own_results();
            let real = super::super::library::summarize(Path::new(p), Some(&engine.game)).map(|e| (e.damage, e.outcome, e.stats));
            println!("{}
  est  {:?}
  real {:?}", Path::new(p).file_name().unwrap().to_string_lossy(), est, real);
        }
    }

    /// This PC's real settings against the server: the replay setting is reported (and remembered).
    #[test]
    #[ignore]
    fn reports_replay_saving() {
        let cfg = Config::load();
        println!("key {} consent {} game {:?}", cfg.upload_key.len(), cfg.upload_consent, super::super::game_prefs::replay_saving());
        let mut w = Worker { cfg, status: Default::default(), live: Default::default(), checked: HashSet::new(), votes: HashMap::new(), current: None, last_archive: Instant::now(), pending: Vec::new() };
        w.report_replay_saving();
        println!("status {:?}", w.status.lock().unwrap().line);
        println!("reported {:?}", crate::dirs::config_dir().map(|d| std::fs::read_to_string(d.join("replays_reported.txt"))));
    }

    /// Against a running server, as above, with `LIVEREPLAY_KEPT_SECS=1` and `LIVEREPLAY_TEST_REPLAY`
    /// (a finished replay): the game keeps only `temp.wotreplay` (replays setting "Last"), so the
    /// finished battle is uploaded from a copy of it once it stops growing, onto its live entry.
    #[test]
    #[ignore]
    fn last_replay_only_is_uploaded() {
        let src = PathBuf::from(std::env::var("LIVEREPLAY_TEST_REPLAY").expect("LIVEREPLAY_TEST_REPLAY"));
        let dir = std::env::temp_dir().join(format!("lr_last_{}", now_secs()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::copy(&src, dir.join("temp.wotreplay")).unwrap();
        let key = "k".repeat(40);
        let mut w = Worker {
            cfg: Config { upload_key: key.clone(), upload_consent: true, replays_dir: dir.to_string_lossy().into_owned(), ..Default::default() },
            status: Default::default(),
            live: Default::default(),
            checked: HashSet::new(),
            votes: HashMap::new(),
            current: None,
            last_archive: Instant::now(),
            pending: Vec::new(),
        };
        // Live: the recording is already over, so the entry is finished right away.
        w.live_tick().unwrap();
        let c = w.current.as_ref().expect("live upload");
        assert!(c.finished && !c.kept);
        let id = c.id.clone().unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        // Unchanged since: the copy is uploaded as the finished battle, onto the same entry.
        w.live_tick().unwrap();
        assert!(w.current.as_ref().unwrap().kept);
        let mine = my_battles(&key).unwrap();
        let b = mine.iter().find(|b| b.id == id).expect("same entry");
        assert!(b.replay_size > 0, "the replay was uploaded");
        assert_eq!(mine.len(), 1, "no second entry");
        // Still there next time: nothing more is uploaded.
        w.live_tick().unwrap();
        assert_eq!(my_battles(&key).unwrap().len(), 1);
        delete_battle(&key, &id).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}

#[cfg(test)]
mod resync_tests {
    use super::*;

    #[test]
    fn matches_live_upload_to_replay() {
        let b = |date: &str, dmg: i64| BattleInfo { player: "Me".into(), map_display: "Ensk".into(), tank: "Maus".into(), date: date.into(), damage: dmg, ..Default::default() };
        let e = |date: &str, dmg: i64, path: &str| super::super::library::ReplayEntry { player_name: "me".into(), map: "Ensk".into(), tank: "Maus".into(), date: date.into(), damage: dmg, path: path.into(), ..Default::default() };
        let dir = std::env::temp_dir();
        let f = dir.join("resync_test.wotreplay");
        std::fs::write(&f, b"x").unwrap();
        let fp = f.to_string_lossy().into_owned();
        let server = vec![b("23.11.2026 21:45:59", -1), b("23.11.2026 22:00:00", 1500)];
        // Within 3 minutes and with results: matched; the one with results on the server is not looked at.
        assert_eq!(resync_matches(&server, &[e("23.11.2026 21:46:40", 900, &fp)]), vec![f.clone()]);
        // Too far apart, or no results here either: nothing.
        assert!(resync_matches(&server, &[e("23.11.2026 21:55:00", 900, &fp)]).is_empty());
        assert!(resync_matches(&server, &[e("23.11.2026 21:46:40", -1, &fp)]).is_empty());
        let _ = std::fs::remove_file(f);
    }

    #[test]
    fn results_in_upload_query() {
        let e = super::super::library::ReplayEntry { damage: 1200, outcome: Some(1), stats: vec![150, -1, 2], ..Default::default() };
        assert_eq!(result_query(Some(&e)), "&damage=1200&outcome=1&stats=150,-1,2");
        let unknown = super::super::library::ReplayEntry { damage: -1, ..Default::default() };
        assert_eq!(result_query(Some(&unknown)), "&damage=-1");
        assert_eq!(result_query(None), "&damage=-1");
    }
}
