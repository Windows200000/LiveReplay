//! The web app: battle list, live battles (viewing codes), and the viewer.

use std::collections::HashMap;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::Arc;

use egui::{Color32, RichText};
use livereplay::gamedata::dds;
use livereplay::net::{decode_pack, IconPack, MapPack};
use livereplay::replay::battle::Battle;
use livereplay::replay::wire;
use livereplay::viewer::battle_table::{self, Table};
use livereplay::viewer::minimap2d::Minimap2D;
use livereplay::viewer::player::{Assets, Load3D, Loaded, Msg, ReplayViewer, Request3D};
use livereplay::viewer::view3d::Scene3D;
use livereplay_api::*;

use crate::fetch::{self, Reply};

const CODES_KEY: &str = "livereplay.codes";
/// The battle list's chosen columns (comma-separated names; missing = the defaults).
const COLUMNS_KEY: &str = "livereplay.columns";
/// Live battles: how often new data is fetched (only what is new: small), and the live list
/// refreshed. Fetching often keeps the delay the viewer needs (see `live_pace`) small.
const POLL_SECS: f64 = 1.0;
const LIVE_LIST_SECS: f64 = 5.0;
/// The battle list refreshes itself this often while it is shown (and at once when a live
/// battle ends, so it appears there).
const LIST_SECS: f64 = 10.0;

fn storage() -> Option<web_sys::Storage> {
    web_sys::window()?.local_storage().ok()?
}

fn location() -> (String, String) {
    let l = web_sys::window().map(|w| w.location());
    let path = l.as_ref().and_then(|l| l.pathname().ok()).unwrap_or_default();
    let search = l.as_ref().and_then(|l| l.search().ok()).unwrap_or_default();
    (path, search)
}

fn go(path: &str) {
    if let Some(h) = web_sys::window().and_then(|w| w.history().ok()) {
        let _ = h.push_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(path));
    }
}

fn origin() -> String {
    web_sys::window().and_then(|w| w.location().origin().ok()).unwrap_or_default()
}

fn pretty_code(c: &str) -> String {
    if c.len() > 4 {
        format!("{}-{}", &c[..c.len() / 2], &c[c.len() / 2..])
    } else {
        c.to_string()
    }
}

/// Game files the viewer needs, from the server.
struct WebAssets {
    icons: Option<Arc<IconPack>>,
    /// Map definition and minimap picture (the 3D view's corner minimap).
    map: Arc<(livereplay::gamedata::ArenaDef, Option<dds::Image>)>,
    ctx: egui::Context,
}

impl Assets for WebAssets {
    /// 3D packs from the server (uploaded by players' desktop apps after their battles). If some
    /// are being uploaded right now (or an app announced them), waits and reports the progress;
    /// if the map's own data is simply not there, says so (the viewer goes back to 2D). Stops
    /// when the viewer no longer waits (the user went back to 2D).
    fn request_3d(&self, req: Request3D, tx: Sender<Load3D>) {
        use livereplay::gamedata::webpack as wp;
        let (map, ctx) = (self.map.clone(), self.ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            async fn get(name: &str) -> Option<Vec<u8>> {
                fetch::get_async(&format!("/api/assets/{name}"), "").await.ok().filter(|r| r.ok()).map(|r| r.body)
            }
            async fn sleep(ms: i32) {
                let p = js_sys::Promise::new(&mut |resolve, _| {
                    if let Some(w) = web_sys::window() {
                        let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, ms);
                    }
                });
                let _ = wasm_bindgen_futures::JsFuture::from(p).await;
            }
            let (terrain_name, scene_name) = (wp::terrain_asset(&req.map), wp::scene_asset(&req.map, req.mask));
            let mut names = vec![terrain_name.clone(), scene_name.clone()];
            names.extend(req.vehicle_types.iter().map(|vt| wp::tank_asset(vt)));
            names.extend(req.prefabs.iter().map(|pf| wp::prefab_asset(pf)));
            let mut got: HashMap<String, Vec<u8>> = HashMap::new();
            loop {
                // The map's own data first; tanks and objects only once it is there.
                for n in &names[..2] {
                    if !got.contains_key(n) {
                        if let Some(b) = get(n).await {
                            got.insert(n.clone(), b);
                        }
                    }
                }
                // Scene data from before it was keyed by visibility mask (until an app uploads the new one).
                if !got.contains_key(&scene_name) {
                    if let Some(b) = get(&wp::legacy_scene_asset(&req.map, req.gameplay_id)).await {
                        got.insert(scene_name.clone(), b);
                    }
                }
                let map_there = got.contains_key(&terrain_name) && got.contains_key(&scene_name);
                for n in names[2..].iter().filter(|_| map_there) {
                    if !got.contains_key(n) {
                        if let Some(b) = get(n).await {
                            got.insert(n.clone(), b);
                        }
                    }
                }
                let wanted = if map_there { &names[..] } else { &names[..2] };
                let missing: Vec<&String> = wanted.iter().filter(|n| !got.contains_key(*n)).collect();
                if missing.is_empty() && map_there {
                    break;
                }
                let list = missing.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(",");
                let status: HashMap<String, AssetStatus> = fetch::get_async(&format!("/api/asset-status?names={list}"), "")
                    .await
                    .ok()
                    .filter(|r| r.ok())
                    .and_then(|r| serde_json::from_slice(&r.body).ok())
                    .unwrap_or_default();
                let coming: Vec<&AssetStatus> = missing.iter().filter_map(|n| status.get(*n)).filter(|s| s.state == "uploading" || s.state == "expected").collect();
                if coming.is_empty() {
                    if !got.contains_key(&terrain_name) || !got.contains_key(&scene_name) {
                        let _ = tx.send(Load3D::Missing(
                            "There is no 3D data for this map on the server yet. It is added when someone with the LiveReplay app \
                             uploads a battle on this map. Showing the map in 2D."
                                .into(),
                        ));
                        ctx.request_repaint();
                        return;
                    }
                    // Only some tanks or map-event objects are missing and nobody is sending them.
                    break;
                }
                let have: u64 = got.values().map(|b| b.len() as u64).sum();
                let (received, total) = coming.iter().fold((0, 0), |(r, t), s| (r + s.received, t + s.total));
                let text = if received == 0 && coming.iter().all(|s| s.state == "expected") {
                    "The 3D data for this map is about to be uploaded by a player's LiveReplay app. Waiting...".to_string()
                } else {
                    format!("The 3D data for this map is being uploaded right now: {}%", (have + received) * 100 / (have + total).max(1))
                };
                if tx.send(Load3D::Progress(text)).is_err() {
                    return;
                }
                ctx.request_repaint();
                sleep(2000).await;
            }
            let terrain = got.get(&terrain_name).and_then(|b| wp::decode_terrain_pack(b));
            let scene = got.get(&scene_name).and_then(|b| wp::decode_scene_pack(b));
            let (Some(terrain), Some(scene)) = (terrain, scene) else {
                let _ = tx.send(Load3D::Failed("The 3D data for this map on the server is unreadable".into()));
                ctx.request_repaint();
                return;
            };
            let mut tanks = HashMap::new();
            for vt in &req.vehicle_types {
                if let Some(t) = got.get(&wp::tank_asset(vt)).and_then(|b| wp::decode_tank_pack(b)) {
                    tanks.insert(vt.clone(), t);
                }
            }
            let mut prefabs = HashMap::new();
            for pf in &req.prefabs {
                if let Some(m) = got.get(&wp::prefab_asset(pf)).and_then(|b| wp::decode_mesh_pack(b)) {
                    prefabs.insert(pf.clone(), m);
                }
            }
            let _ = tx.send(Load3D::Ready(Scene3D { arena: map.0.clone(), terrain, minimap: map.1.clone(), map: scene, tanks, prefabs }));
            ctx.request_repaint();
        });
    }
    fn icon(&self, icon: livereplay::viewer::theme::Icon) -> Option<dds::Image> {
        self.icons.as_ref()?.get(icon)
    }
    fn crit_icon(&self, kind: &str, state: u8) -> Option<dds::Image> {
        self.icons.as_ref()?.crit(kind, state)
    }
}

enum Ev {
    List(Result<BattleList, String>),
    Live(Result<LiveList, String>),
    Icons(Option<IconPack>),
    /// For the open battle with this serial number.
    Info(u64, Result<BattleInfo, String>),
    Map(u64, Result<MapPack, String>),
    Data(u64, Result<Reply, String>),
    /// Other uploads of the same battle.
    Group(u64, Result<BattleList, String>),
    /// Data of another player's upload of the same battle (battle id).
    Other(u64, String, Result<Reply, String>),
    /// The Wargaming sign-in of this browser.
    Session(Result<WebSession, String>),
    /// Battles for the win-rate analysis (asked for this player and period).
    Analysis(String, u32, Result<Vec<livereplay_api::AnalysisBattle>, String>),
}

/// A battle being watched: loads info, map and data, then keeps a live battle up to date.
struct Open {
    id: String,
    serial: u64,
    viewer: ReplayViewer,
    vtx: Sender<Msg>,
    _alive: Arc<()>,
    info: Option<BattleInfo>,
    map: Option<MapPack>,
    battle: Option<Battle>,
    data_done: bool,
    offset: u64,
    gen: u32,
    live: bool,
    loaded: bool,
    polling: bool,
    next_poll: f64,
    error: Option<String>,
    /// Other players' uploads of this battle, which of them are merged in, and their data.
    members: Vec<BattleInfo>,
    shown: Vec<String>,
    others: HashMap<String, Battle>,
    /// Per other viewpoint: (generation, bytes read), for fetching only what is new while live.
    other_pos: HashMap<String, (u32, u64)>,
    other_polling: std::collections::HashSet<String>,
    /// Viewpoints the user turned off (every viewpoint that may be shown is merged in).
    turned_off: std::collections::HashSet<String>,
    /// After a live battle ended: other viewpoints are still fetched until then (their last
    /// part, and the other team's, which are public now).
    tail_until: f64,
    /// While live: look again for players who recorded this battle too.
    next_group: f64,
}

impl Open {
    /// The battle with the chosen other viewpoints merged in.
    fn merged(&self) -> Option<Battle> {
        let mut b = self.battle.clone()?;
        for id in &self.shown {
            if let Some(o) = self.others.get(id) {
                livereplay::replay::merge::add_viewpoint(&mut b, o.clone());
            }
        }
        Some(b)
    }

    fn push_update(&mut self) {
        if self.loaded {
            if let Some(b) = self.merged() {
                let _ = self.vtx.send(Msg::Update(b));
            }
        }
        let vp = if self.shown.is_empty() { String::new() } else { format!("?vp={}", self.shown.join(",")) };
        self.viewer.share_base = Some(format!("{}/b/{}{vp}", origin(), self.id));
    }
}

pub struct WebApp {
    tx: Sender<Ev>,
    rx: Receiver<Ev>,
    codes: Vec<String>,
    /// Wargaming sign-in (None until the server answered).
    wg: Option<WebSession>,
    wg_realm: String,
    code_names: HashMap<String, String>,
    code_input: String,
    code_msg: String,
    live: Vec<BattleInfo>,
    live_loading: bool,
    next_live: f64,
    list: Option<BattleList>,
    list_loading: bool,
    /// The list being loaded is an automatic refresh: no spinner, and a failure keeps the old list.
    list_quiet: bool,
    next_list: f64,
    list_error: Option<String>,
    player: String,
    page: usize,
    /// The battle list (shared with the desktop replay list): filters and sorting work on the
    /// page loaded; the column choice is kept in local storage.
    table: Table,
    sort: (usize, bool),
    /// Player filter edited: reload when typing pauses.
    filter_changed_at: Option<f64>,
    icons: Option<Arc<IconPack>>,
    icons_state: u8, // 0 = not asked, 1 = loading, 2 = done
    /// UI scale on the battle list (shared with the viewer's setting).
    ui_scale: f32,
    /// The game's stat icons (from the icon pack the apps upload) for the battle list, as in the app.
    list_icons: livereplay::viewer::theme::IconTextures,
    open: Option<Open>,
    serial: u64,
    route: String,
    ctx: egui::Context,
    /// Win-rate analysis (shared with the app): its window, the battles the server sent for
    /// (player, days), loading, error.
    analysis: livereplay::viewer::analysis::Analysis,
    analysis_data: Vec<livereplay_api::AnalysisBattle>,
    analysis_for: Option<(String, u32)>,
    /// What to ask for (set when the player is confirmed or the period changes, not per keystroke).
    analysis_want: Option<(String, u32)>,
    analysis_loading: bool,
    analysis_error: String,
}

impl WebApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        // No colour emoji: eframe lets the browser draw symbols egui's fonts lack (in colour);
        // egui's own monochrome emoji fonts cover ours, anything else gets egui's placeholder.
        cc.egui_ctx.set_glyph_rasterizers(Vec::new());
        livereplay::viewer::theme::apply(&cc.egui_ctx);
        livereplay::viewer::player::apply_ui_scale(&cc.egui_ctx, livereplay::viewer::settings::ViewerSettings::load().ui_scale);
        let (tx, rx) = channel();
        // Back from Wargaming's login: the sign-in arrives in the address's fragment.
        if let Some(w) = web_sys::window() {
            let hash = w.location().hash().unwrap_or_default();
            if let Some(tok) = hash.strip_prefix("#wg-session=") {
                if let Some(s) = storage() {
                    let _ = s.set_item(fetch::SESSION_KEY, tok);
                }
                if let Ok(h) = w.history() {
                    let path = w.location().pathname().unwrap_or_else(|_| "/".into());
                    let _ = h.replace_state_with_url(&wasm_bindgen::JsValue::NULL, "", Some(&path));
                }
            }
        }
        fetch::get(&cc.egui_ctx, "/api/auth/session".into(), String::new(), tx.clone(), |r| {
            Ev::Session(r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
        });
        let codes = storage()
            .and_then(|s| s.get_item(CODES_KEY).ok().flatten())
            .map(|v| v.split(',').map(normalize_code).filter(|c| !c.is_empty()).collect())
            .unwrap_or_default();
        Self {
            tx,
            rx,
            codes,
            wg: None,
            wg_realm: "EU".into(),
            code_names: HashMap::new(),
            code_input: String::new(),
            code_msg: String::new(),
            live: Vec::new(),
            live_loading: false,
            next_live: 0.0,
            list: None,
            list_loading: false,
            list_quiet: false,
            next_list: 0.0,
            list_error: None,
            player: String::new(),
            page: 0,
            table: {
                let mut t = Table::default();
                (t.player_label, t.noun, t.click_opens, t.scroll_rows) = ("Uploaders", "battles on this page", true, true);
                let names: Vec<String> = storage()
                    .and_then(|s| s.get_item(COLUMNS_KEY).ok().flatten())
                    .map(|v| v.split(',').filter(|n| !n.is_empty()).map(String::from).collect())
                    .unwrap_or_default();
                t.set_shown_names(&names);
                t
            },
            sort: (battle_table::DATE, true),
            filter_changed_at: None,
            icons: None,
            icons_state: 0,
            list_icons: Default::default(),
            ui_scale: livereplay::viewer::settings::ViewerSettings::load().ui_scale,
            open: None,
            serial: 0,
            route: String::new(),
            ctx: cc.egui_ctx.clone(),
            analysis: Default::default(),
            analysis_data: Vec::new(),
            analysis_for: None,
            analysis_want: None,
            analysis_loading: false,
            analysis_error: String::new(),
        }
    }

    fn codes_header(&self) -> String {
        self.codes.join(",")
    }

    fn save_codes(&self) {
        if let Some(s) = storage() {
            let _ = s.set_item(CODES_KEY, &self.codes.join(","));
        }
    }

    fn load_list(&mut self, ctx: &egui::Context) {
        self.list_loading = true;
        self.list_quiet = false;
        self.next_list = ctx.input(|i| i.time) + LIST_SECS;
        let url = format!("/api/battles?page={}&player={}", self.page, js_sys::encode_uri_component(&self.player));
        fetch::get(ctx, url, String::new(), self.tx.clone(), |r| {
            Ev::List(r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
        });
    }

    fn load_live(&mut self, ctx: &egui::Context) {
        self.live_loading = true;
        fetch::get(ctx, "/api/live".into(), self.codes_header(), self.tx.clone(), |r| {
            Ev::Live(r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
        });
    }

    /// Open a battle; `query` is a share link's options (`t=..&v=3d&...`).
    fn open_battle(&mut self, ctx: &egui::Context, id: &str, query: &str) {
        self.serial += 1;
        let serial = self.serial;
        let (vtx, vrx) = channel();
        let alive = Arc::new(());
        let mut viewer = ReplayViewer::remote(String::new(), vrx, alive.clone(), false);
        viewer.share_base = Some(format!("{}/b/{id}", origin()));
        viewer.apply_link(query);
        self.open = Some(Open {
            id: id.to_string(),
            serial,
            viewer,
            vtx,
            _alive: alive,
            info: None,
            map: None,
            battle: None,
            data_done: false,
            offset: 0,
            gen: 0,
            live: false,
            loaded: false,
            polling: true,
            next_poll: 0.0,
            error: None,
            members: Vec::new(),
            shown: query
                .trim_start_matches('?')
                .split('&')
                .find_map(|kv| kv.strip_prefix("vp="))
                .map(|v| v.split(',').filter(|s| !s.is_empty()).map(String::from).collect())
                .unwrap_or_default(),
            others: HashMap::new(),
            other_pos: HashMap::new(),
            other_polling: Default::default(),
            next_group: 0.0,
            turned_off: Default::default(),
            tail_until: 0.0,
        });
        for other in self.open.as_ref().map(|o| o.shown.clone()).unwrap_or_default() {
            self.fetch_other(ctx, &other);
        }
        if let Some(o) = self.open.as_mut() {
            o.push_update();
        }
        let codes = self.codes_header();
        fetch::get(ctx, format!("/api/battles/{id}"), codes.clone(), self.tx.clone(), move |r| {
            Ev::Info(serial, r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
        });
        fetch::get(ctx, format!("/api/battles/{id}/data?gen=0&from=0"), codes, self.tx.clone(), move |r| Ev::Data(serial, r));
        if self.icons_state == 0 {
            self.icons_state = 1;
            fetch::get(ctx, format!("/api/assets/{}", livereplay::net::ICONS_ASSET), String::new(), self.tx.clone(), |r| {
                Ev::Icons(r.ok().filter(|r| r.ok()).and_then(|r| decode_pack(&r.body)))
            });
        }
    }

    fn fetch_other(&self, ctx: &egui::Context, id: &str) {
        let Some(o) = &self.open else { return };
        let (serial, other) = (o.serial, id.to_string());
        fetch::get(ctx, format!("/api/battles/{id}/data?gen=0&from=0"), self.codes_header(), self.tx.clone(), move |r| Ev::Other(serial, other, r));
    }

    /// Follow the address bar (also the browser's back/forward buttons).
    fn sync_route(&mut self, ctx: &egui::Context) {
        let (path, search) = location();
        if path == self.route {
            return;
        }
        self.route = path.clone();
        if let Some(id) = path.strip_prefix("/b/").map(|s| s.trim_matches('/').to_string()).filter(|s| !s.is_empty()) {
            if self.open.as_ref().map(|o| o.id.as_str()) != Some(id.as_str()) {
                self.open_battle(ctx, &id, &search);
            }
        } else {
            self.open = None;
            if self.list.is_none() && !self.list_loading {
                self.load_list(ctx);
            }
            self.next_live = 0.0;
        }
    }

    fn handle(&mut self, ctx: &egui::Context, ev: Ev) {
        let codes = self.codes_header();
        match ev {
            Ev::Analysis(player, days, r) => {
                self.analysis_loading = false;
                match r {
                    Ok(v) => {
                        self.analysis_data = v;
                        self.analysis_error.clear();
                    }
                    Err(e) => {
                        self.analysis_data.clear();
                        self.analysis_error = e;
                    }
                }
                self.analysis_for = Some((player, days));
            }
            Ev::Session(r) => {
                let s = r.unwrap_or_default();
                if s.player.is_empty() {
                    // Expired or signed out elsewhere.
                    if let Some(st) = storage() {
                        let _ = st.remove_item(fetch::SESSION_KEY);
                    }
                }
                self.wg = Some(s);
                self.next_live = 0.0;
            }
            Ev::List(r) => {
                self.list_loading = false;
                match r {
                    Ok(mut l) => {
                        battle_table::sort(&mut l.battles, self.sort);
                        // A battle shown as live that is in the list now has ended: the live
                        // list is out of date.
                        if l.battles.iter().any(|b| self.live.iter().any(|x| x.id == b.id)) {
                            self.next_live = 0.0;
                        }
                        self.list = Some(l);
                        self.list_error = None;
                    }
                    // A failed automatic refresh keeps what is shown (tried again soon).
                    Err(_) if self.list_quiet && self.list.is_some() => {}
                    Err(e) => self.list_error = Some(e),
                }
                self.list_quiet = false;
            }
            Ev::Live(r) => {
                self.live_loading = false;
                if let Ok(l) = r {
                    // Forget expired / revoked codes.
                    self.codes.retain(|c| l.valid.iter().any(|v| v.code == *c));
                    self.save_codes();
                    self.code_names = l.valid.iter().map(|v| (v.code.clone(), v.player.clone())).collect();
                    // A live battle that ended is in the battle list now: show it right away.
                    if self.live.iter().any(|old| !l.battles.iter().any(|b| b.id == old.id)) {
                        self.next_list = 0.0;
                    }
                    self.live = l.battles;
                }
            }
            Ev::Icons(p) => {
                self.icons = p.map(Arc::new);
                self.icons_state = 2;
                // The same icons as the desktop list (the client's, without their glow).
                if let Some(pack) = &self.icons {
                    for ic in livereplay::viewer::theme::Icon::ALL {
                        if let Some(img) = pack.get(ic) {
                            self.list_icons.insert(ic, livereplay::viewer::theme::icon_texture_crisp(ctx, ic, img));
                        }
                    }
                }
            }
            Ev::Info(s, r) => {
                let Some(o) = self.open.as_mut().filter(|o| o.serial == s) else { return };
                match r {
                    Ok(info) => {
                        o.live = info.live;
                        o.viewer.title = format!("{} · {} · {}", info.player, info.tank, info.map_display);
                        let serial = o.serial;
                        fetch::get(ctx, format!("/api/assets/{}", map_asset(&info.map)), String::new(), self.tx.clone(), move |r| {
                            Ev::Map(serial, match r {
                                Ok(r) if r.ok() => decode_pack(&r.body).ok_or_else(|| "map data unreadable".to_string()),
                                Ok(r) => Err(format!("map data not on the server ({})", r.status)),
                                Err(e) => Err(e),
                            })
                        });
                        if !info.group.is_empty() {
                            fetch::get(ctx, format!("/api/battles?group={}", info.group), codes, self.tx.clone(), move |r| {
                                Ev::Group(serial, r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
                            });
                        }
                        o.info = Some(info);
                    }
                    Err(e) => o.error = Some(if e.contains("not found") { "Battle not found (live battles need a viewing code)".into() } else { e }),
                }
            }
            Ev::Group(s, r) => {
                let Some(o) = self.open.as_mut().filter(|o| o.serial == s) else { return };
                if let Ok(l) = r {
                    o.members = l.battles.into_iter().filter(|b| b.id != o.id).collect();
                    // Every viewpoint that may be shown is merged in: a finished battle's are all
                    // public; while live the server shows one only with a code of that player or
                    // of a teammate who uploads it too (never with the other team's codes alone),
                    // so with codes from both teams both sides are merged.
                    {
                        let new: Vec<String> = o.members.iter().filter(|m| !o.shown.contains(&m.id) && !o.turned_off.contains(&m.id)).map(|m| m.id.clone()).collect();
                        for id in new {
                            o.shown.push(id.clone());
                            if !o.others.contains_key(&id) {
                                let serial = o.serial;
                                let other = id.clone();
                                fetch::get(ctx, format!("/api/battles/{id}/data?gen=0&from=0"), codes.clone(), self.tx.clone(), move |r| Ev::Other(serial, other, r));
                            }
                        }
                        o.push_update();
                    }
                }
            }
            Ev::Other(s, id, r) => {
                let Some(o) = self.open.as_mut().filter(|o| o.serial == s) else { return };
                o.other_polling.remove(&id);
                let Some(r) = r.ok().filter(|r| r.ok()) else { return };
                let gen = r.header(GEN_HEADER).and_then(|g| g.parse().ok()).unwrap_or(0);
                let (old_gen, offset) = o.other_pos.get(&id).copied().unwrap_or((0, 0));
                if gen != old_gen || !o.others.contains_key(&id) {
                    if let Some(b) = wire::decode_battle(&r.body) {
                        o.others.insert(id.clone(), b);
                    }
                    o.other_pos.insert(id, (gen, r.body.len() as u64));
                } else {
                    let (chunks, used) = wire::decode_frames(&r.body);
                    let mut b = o.others.remove(&id);
                    for c in chunks {
                        b = Some(wire::apply(b, c));
                    }
                    if let Some(b) = b {
                        o.others.insert(id.clone(), b);
                    }
                    o.other_pos.insert(id, (gen, offset + used as u64));
                }
                o.push_update();
            }
            Ev::Map(s, r) => {
                let Some(o) = self.open.as_mut().filter(|o| o.serial == s) else { return };
                match r {
                    Ok(m) => o.map = Some(m),
                    Err(e) => o.error = Some(e),
                }
            }
            Ev::Data(s, r) => {
                let Some(o) = self.open.as_mut().filter(|o| o.serial == s) else { return };
                o.polling = false;
                o.next_poll = ctx.input(|i| i.time) + POLL_SECS;
                let r = match r {
                    Ok(r) if r.ok() => r,
                    Ok(r) => {
                        o.error = Some(r.text());
                        return;
                    }
                    Err(e) => {
                        // Network hiccup: try again at the next poll.
                        if !o.data_done {
                            o.error = Some(e);
                        }
                        return;
                    }
                };
                let gen = r.header(GEN_HEADER).and_then(|g| g.parse().ok()).unwrap_or(0);
                let finished = r.header("X-Livereplay-Finished").as_deref() == Some("1");
                if gen != o.gen {
                    // First load, or the uploader replaced the battle (e.g. the final replay).
                    match wire::decode_battle_checked(&r.body) {
                        Ok(b) => o.battle = Some(b),
                        Err(e) if !r.body.is_empty() => o.error = Some(format!("Can't read this battle: {e}")),
                        Err(_) => o.battle = None,
                    }
                    o.offset = r.body.len() as u64;
                    o.gen = gen;
                } else {
                    let (chunks, used) = wire::decode_frames(&r.body);
                    for c in chunks {
                        o.battle = Some(wire::apply(o.battle.take(), c));
                    }
                    o.offset += used as u64;
                }
                o.data_done = true;
                let was_live = o.live;
                o.live = !finished;
                if o.loaded {
                    o.push_update();
                    if was_live && finished {
                        let _ = o.vtx.send(Msg::Finished);
                    }
                }
                if was_live && finished {
                    // Now every viewpoint is public: look again at once, and keep fetching the
                    // others for a while (they finish a moment later).
                    let t = ctx.input(|i| i.time);
                    o.tail_until = t + 120.0;
                    o.next_group = 0.0;
                    o.next_poll = t;
                }
            }
        }
    }

    /// Hand the battle to the viewer once everything is there.
    fn start_viewer(&mut self) {
        let icons = self.icons.clone();
        let icons_ready = self.icons_state == 2;
        let Some(o) = self.open.as_mut() else { return };
        if o.loaded || !icons_ready || o.map.is_none() || o.battle.is_none() {
            return;
        }
        let (Some(map), Some(mut battle)) = (o.map.as_ref(), o.merged()) else { return };
        if battle.vehicles.is_empty() {
            return;
        }
        battle.live = o.live;
        let gameplay = map.arena.gameplay(&battle.gameplay);
        let image = dds::decode(&map.minimap);
        let map3d = Arc::new((map.arena.clone(), image.clone()));
        let layers = map.layers.iter().filter_map(|(p, b)| Some((p.clone(), dds::decode(b)?))).collect();
        let view = Minimap2D::new(map.arena.clone(), gameplay, image).with_event_layers(layers);
        o.viewer.set_live(o.live);
        let _ = o.vtx.send(Msg::Loaded(Loaded::new(battle, Box::new(view)), Arc::new(WebAssets { icons, map: map3d, ctx: self.ctx.clone() })));
        o.loaded = true;
    }

    fn battles_page(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        // Ctrl + wheel / Ctrl +/- change the UI scale here too (as on the app's replay list).
        if livereplay::viewer::player::ui_scale_input(ctx, &mut self.ui_scale) {
            let mut vs = livereplay::viewer::settings::ViewerSettings::load();
            vs.ui_scale = self.ui_scale;
            vs.save();
        }
        livereplay::viewer::player::apply_ui_scale(ctx, self.ui_scale);
        // The game's stat icons for the list's columns (also before any battle is opened).
        if self.icons_state == 0 {
            self.icons_state = 1;
            fetch::get(ctx, format!("/api/assets/{}", livereplay::net::ICONS_ASSET), String::new(), self.tx.clone(), |r| {
                Ev::Icons(r.ok().filter(|r| r.ok()).and_then(|r| decode_pack(&r.body)))
            });
        }
        let t = ctx.input(|i| i.time);
        let signed_in = self.wg.as_ref().is_some_and(|w| !w.player.is_empty());
        if t >= self.next_live && !self.live_loading && (!self.codes.is_empty() || signed_in) {
            self.next_live = t + LIVE_LIST_SECS;
            self.load_live(ctx);
        }
        // Keep the list current (new and just-ended battles), quietly.
        if t >= self.next_list && !self.list_loading && self.filter_changed_at.is_none() && self.list.is_some() {
            self.load_list(ctx);
            self.list_quiet = true;
        }
        // Wake up for whichever refresh is due next.
        let next = if self.codes.is_empty() && !signed_in { self.next_list } else { self.next_list.min(self.next_live) };
        ctx.request_repaint_after(std::time::Duration::from_secs_f64((next - t).clamp(0.2, LIST_SECS)));
        if let Some(at) = self.filter_changed_at {
            if t - at > 0.4 {
                self.filter_changed_at = None;
                self.page = 0;
                self.load_list(ctx);
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        let mut open: Option<String> = None;
        let mut sort_to: Option<(usize, bool)> = None;
        let columns_before = self.table.shown_names();
        self.table.today = Some(local_today());
        egui::Panel::top("web_top").show(ui, |ui| {
            ui.add_space(6.0);
            let mut links = |ui: &mut egui::Ui| {
                // Each link whole on one row (a link wrapped over two rows takes clicks on both).
                ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
                if ui.selectable_label(self.analysis.open, "Win rates").on_hover_text("Win rate of every tank a player's team played, per teammate, every tank and map, for a player or a clan (default: the last 2 weeks of Skirmishes)").clicked() {
                    self.analysis.open = !self.analysis.open;
                }
                ui.add_space(8.0);
                ui.hyperlink_to("Privacy", "/privacy");
                ui.hyperlink_to("Licences", "/licences");
                ui.add_space(8.0);
                ui.hyperlink_to(RichText::new("Download the app").strong(), "https://github.com/Windows200000/LiveReplay/releases/latest")
                    .on_hover_text("LiveReplay for Windows, Linux and macOS: watch your replays and share your battles live");
            };
            // Narrow screens (phones): the links on a row of their own, without the tagline.
            if ui.available_width() < 720.0 {
                ui.heading(RichText::new("LiveReplay").strong());
                ui.horizontal_wrapped(|ui| links(ui));
            } else {
                ui.horizontal(|ui| {
                    ui.heading(RichText::new("LiveReplay").strong());
                    ui.label(RichText::new("World of Tanks battles on the minimap").color(Color32::from_gray(150)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| links(ui));
                });
            }
            ui.add_space(6.0);
        });
        // Wide but short windows (laptops, phones held sideways): the live part beside the battle
        // list instead of above it, so the list gets the full height.
        let screen = ui.ctx().content_rect();
        let side = screen.width() >= 900.0 && screen.width() > screen.height() * 1.4 && screen.height() < 1000.0;
        if side {
            egui::Panel::left("live_side").resizable(true).default_size((screen.width() * 0.28).clamp(300.0, 460.0)).show(ui, |ui| {
                egui::ScrollArea::vertical().id_salt("live_part").auto_shrink([false, false]).show(ui, |ui| self.live_part(ui, &mut open, signed_in));
            });
        }
        egui::CentralPanel::default().show(ui, |ui| {
            // The live part scrolls on its own (usually short); the battle list below fills the rest
            // and scrolls inside the table, so its header with the column names stays in view.
            if !side {
                let live_h = (ui.available_height() * 0.4).max(120.0);
                egui::ScrollArea::vertical().id_salt("live_part").max_height(live_h).auto_shrink([false, true]).show(ui, |ui| self.live_part(ui, &mut open, signed_in));
            }
            {
                ui.add_space(14.0);
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Battles").size(17.0).strong());
                    ui.add_space(12.0);
                    if ui.add(egui::TextEdit::singleline(&mut self.player).hint_text("Player").desired_width(160.0)).changed() {
                        self.filter_changed_at = Some(ui.input(|i| i.time));
                    }
                    if self.list_loading && !self.list_quiet {
                        ui.spinner();
                    }
                });
                if let Some(e) = &self.list_error {
                    ui.colored_label(Color32::from_rgb(255, 120, 110), e);
                }
                let Some(list) = &self.list else { return };
                let pages = list.total.div_ceil(list.per_page.max(1)).max(1);
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.page > 0, egui::Button::new("\u{2039} Newer")).clicked() {
                        self.page -= 1;
                        self.filter_changed_at = Some(-1.0);
                    }
                    ui.label(format!("Page {} of {pages}  ({} battles)", self.page + 1, list.total));
                    if ui.add_enabled(self.page + 1 < pages, egui::Button::new("Older \u{203A}")).clicked() {
                        self.page += 1;
                        self.filter_changed_at = Some(-1.0);
                    }
                });
                if list.battles.is_empty() {
                    ui.label(RichText::new("No battles uploaded yet.").color(Color32::from_gray(150)));
                }
                // The desktop's table: filters per column (on this page), sorting, result colours,
                // column chooser; flat vector icons (no game textures on the website).
                let battles = &list.battles;
                let mut selected = None;
                let icons = self.list_icons.clone();
                let action = self.table.show(ui, battles, &mut selected, self.sort, &icons, |ui, idx, _| {
                    let id = battles[idx].id.clone();
                    if ui.button("Copy link").clicked() {
                        ui.ctx().copy_text(format!("{}/b/{id}", origin()));
                        ui.close();
                    }
                    ui.button("Open battle").clicked().then_some(id)
                });
                match action {
                    battle_table::Action::Open(i) => open = battles.get(i).map(|b| b.id.clone()),
                    battle_table::Action::Other(id) => open = Some(id),
                    battle_table::Action::Sort(c, desc) => sort_to = Some((c, desc)),
                    battle_table::Action::None => {}
                }
            }
        });
        if let Some(s) = sort_to {
            self.sort = s;
            if let Some(l) = self.list.as_mut() {
                battle_table::sort(&mut l.battles, s);
            }
        }
        let columns_now = self.table.shown_names();
        if columns_now != columns_before {
            if let Some(s) = storage() {
                let _ = if columns_now.is_empty() { s.remove_item(COLUMNS_KEY) } else { s.set_item(COLUMNS_KEY, &columns_now.join(",")) };
            }
        }
        if let Some(id) = open {
            let path = format!("/b/{id}");
            go(&path);
            self.route = path;
            self.open_battle(ctx, &id, "");
        }
        // Page buttons reload at once (the filter box waits for typing to pause).
        if self.filter_changed_at == Some(-1.0) {
            self.filter_changed_at = None;
            self.load_list(ctx);
        }
        self.analysis_window(ctx);
    }

    /// Win-rate analysis: the server sends the battles of the chosen player and period.
    fn analysis_window(&mut self, ctx: &egui::Context) {
        if !self.analysis.open {
            return;
        }
        // First the signed-in player, else the name searched for in the list.
        if self.analysis.player.trim().is_empty() {
            let signed_in = self.wg.as_ref().map(|w| w.player.split_once(':').map(|(_, n)| n.to_string()).unwrap_or_default()).unwrap_or_default();
            self.analysis.player = if signed_in.is_empty() { self.player.trim().to_string() } else { signed_in };
        }
        // Local today: the server counts days back from now; the battles' own dates (and a
        // calendar range) are then checked here.
        let today = local_today();
        if self.analysis_want.is_none() && !self.analysis.who().is_empty() {
            self.analysis_want = Some((self.analysis.who(), self.analysis.server_days(today)));
        }
        if let Some(want) = self.analysis_want.clone().filter(|w| !self.analysis_loading && self.analysis_for.as_ref() != Some(w)) {
            self.analysis_loading = true;
            // A clan is asked for as "[TAG]".
            let url = match want.0.strip_prefix('[') {
                Some(tag) => format!("/api/analysis?clan={}&days={}", js_sys::encode_uri_component(tag.trim_end_matches(']')), want.1),
                None => format!("/api/analysis?player={}&days={}", js_sys::encode_uri_component(&want.0), want.1),
            };
            let (p, d) = want.clone();
            fetch::get(ctx, url, String::new(), self.tx.clone(), move |r| {
                Ev::Analysis(p, d, r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
            });
        }
        let note = if self.analysis_error.is_empty() {
            "Battles uploaded to this site (with LiveReplay 1.3 or newer) that the player (or a clan member: battles uploaded with clan tags) was in, whoever uploaded them. Type a name or clan tag and press Enter.".to_string()
        } else {
            format!("Could not load: {}", self.analysis_error)
        };
        let data = std::mem::take(&mut self.analysis_data);
        let changed = self.analysis.window(ctx, &data, Some(today), &note, self.analysis_loading);
        self.analysis_data = data;
        if (changed.player || changed.days) && !self.analysis.who().is_empty() {
            self.analysis_want = Some((self.analysis.who(), self.analysis.server_days(today)));
        }
    }

    /// Live battles: viewing codes, the Wargaming sign-in, and the live battles to open.
    fn live_part(&mut self, ui: &mut egui::Ui, open: &mut Option<String>, signed_in: bool) {
            ui.add_space(4.0);
            ui.label(RichText::new("Live battles").size(17.0).strong());
            ui.horizontal_wrapped(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.code_input).hint_text("Viewing code from a player").desired_width(200.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if (ui.button("Add").clicked() || enter) && !self.code_input.trim().is_empty() {
                    let c = normalize_code(&self.code_input);
                    if !self.codes.contains(&c) {
                        self.codes.push(c);
                    }
                    self.code_input.clear();
                    // Only codes the server knows are kept (checked on the next refresh).
                    self.code_msg = "Checking code...".into();
                    self.save_codes();
                    self.next_live = 0.0;
                }
                for c in self.codes.clone() {
                    let name = self.code_names.get(&c).cloned().unwrap_or_default();
                    let label = if name.is_empty() { pretty_code(&c) } else { format!("{name} ({})", pretty_code(&c)) };
                    if ui.button(format!("{label}  \u{1F5D9}")).on_hover_text("Forget this code").clicked() {
                        self.codes.retain(|x| *x != c);
                        self.save_codes();
                    }
                }
            });
            if let Some(w) = self.wg.clone().filter(|w| w.enabled) {
                ui.horizontal_wrapped(|ui| {
                    if w.player.is_empty() {
                        egui::ComboBox::from_id_salt("wg_realm").width(70.0).selected_text(self.wg_realm.clone()).show_ui(ui, |ui| {
                            for r in ["EU", "NA", "ASIA"] {
                                ui.selectable_value(&mut self.wg_realm, r.to_string(), r);
                            }
                        });
                        if ui.button("Sign in with Wargaming").on_hover_text("Watch your own live battles and those of your teammates in the same battle, without a code. The login happens on Wargaming's site.").clicked() {
                            if let Some(w) = web_sys::window() {
                                let _ = w.location().set_href(&format!("/api/auth/wg/web?realm={}", self.wg_realm));
                            }
                        }
                    } else {
                        let (realm, name) = w.player.split_once(':').unwrap_or(("", &w.player));
                        ui.label(RichText::new(format!("Signed in with Wargaming: {name} ({realm})")).color(Color32::from_rgb(140, 220, 140)))
                            .on_hover_text("Your live battles and your teammates' live uploads of the same battle are shown below");
                        if ui.small_button("Sign out").clicked() {
                            let ctx = ui.ctx().clone();
                            let tx = self.tx.clone();
                            wasm_bindgen_futures::spawn_local(async move {
                                let _ = fetch::request_async("DELETE", "/api/auth/session", "").await;
                                if let Some(st) = storage() {
                                    let _ = st.remove_item(fetch::SESSION_KEY);
                                }
                                let _ = tx.send(Ev::Session(Ok(WebSession { enabled: true, ..Default::default() })));
                                ctx.request_repaint();
                            });
                        }
                    }
                });
            }
            if !self.code_names.is_empty() || self.codes.is_empty() {
                self.code_msg.clear();
            }
            if !self.code_msg.is_empty() {
                ui.label(RichText::new(&self.code_msg).color(Color32::from_gray(150)));
            }
            if self.live.is_empty() {
                let hint = if self.codes.is_empty() && signed_in {
                    "You and your teammates are not in a battle uploaded live right now."
                } else if self.codes.is_empty() {
                    "To watch someone's battles while they play, ask them for a viewing code (LiveReplay app > Settings)."
                } else {
                    "None of your players is in a battle right now."
                };
                ui.label(RichText::new(hint).color(Color32::from_gray(150)));
            }
            for b in &self.live {
                let text = format!("LIVE   {}   {}   {}   {}", names(b), b.tank, b.map_display, b.mode);
                if ui.add(egui::Button::new(RichText::new(text).color(Color32::from_rgb(255, 120, 110)))).clicked() {
                    *open = Some(b.id.clone());
                }
            }
    }

    fn viewer_page(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let t = ctx.input(|i| i.time);
        let codes = self.codes_header();
        let icons_done = self.icons_state == 2;
        let mut back = false;
        let Some(o) = self.open.as_mut() else { return };
        let tail = !o.live && t < o.tail_until;
        if (o.live || tail) && o.data_done && !o.polling && t >= o.next_poll {
            let serial = o.serial;
            if o.live {
                o.polling = true;
                fetch::get(ctx, format!("/api/battles/{}/data?gen={}&from={}", o.id, o.gen, o.offset), codes.clone(), self.tx.clone(), move |r| Ev::Data(serial, r));
            } else {
                // The battle itself is complete; only the others are still coming in.
                o.next_poll = t + 3.0;
            }
            // The other viewpoints shown: only what is new.
            for id in o.shown.clone() {
                if o.others.contains_key(&id) && o.other_polling.insert(id.clone()) {
                    let (gen, from) = o.other_pos.get(&id).copied().unwrap_or((0, 0));
                    let other = id.clone();
                    fetch::get(ctx, format!("/api/battles/{id}/data?gen={gen}&from={from}"), codes.clone(), self.tx.clone(), move |r| Ev::Other(serial, other, r));
                }
            }
            // Someone else may start uploading this battle while it runs.
            if t >= o.next_group {
                // Teammates who start uploading are merged in within seconds.
                o.next_group = t + 10.0;
                if let Some(group) = o.info.as_ref().map(|i| if i.group.is_empty() { i.id.clone() } else { i.group.clone() }) {
                    fetch::get(ctx, format!("/api/battles?group={group}"), codes.clone(), self.tx.clone(), move |r| {
                        Ev::Group(serial, r.and_then(|r| if r.ok() { serde_json::from_slice(&r.body).map_err(|e| e.to_string()) } else { Err(r.text()) }))
                    });
                }
            }
        }
        if o.live || tail {
            ctx.request_repaint_after(std::time::Duration::from_millis(500));
        }
        egui::Panel::top("viewer_nav").show(ui, |ui| {
            ui.horizontal(|ui| {
                back = ui.button("\u{2B05} Battles").clicked();
                ui.label(&o.viewer.title);
                o.viewer.nav_note(ui);
                if !o.members.is_empty() {
                    ui.separator();
                    ui.label(RichText::new("Also recorded by:").color(Color32::from_gray(150)))
                        .on_hover_text("Merge their view of this battle: tanks they saw appear too, with their view range");
                    let mut changed = None;
                    for m in &o.members {
                        let mut on = o.shown.contains(&m.id);
                        if ui.checkbox(&mut on, &m.player).changed() {
                            changed = Some((m.id.clone(), on));
                        }
                    }
                    if let Some((id, on)) = changed {
                        if on {
                            o.shown.push(id.clone());
                            if !o.others.contains_key(&id) {
                                let serial = o.serial;
                                let other = id.clone();
                                fetch::get(ctx, format!("/api/battles/{id}/data?gen=0&from=0"), codes.clone(), self.tx.clone(), move |r| Ev::Other(serial, other, r));
                            }
                        } else {
                            o.shown.retain(|x| *x != id);
                            o.turned_off.insert(id.clone());
                        }
                        o.push_update();
                    }
                }
            });
        });
        if let Some(e) = &o.error {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| ui.label(RichText::new(e).color(Color32::from_rgb(255, 140, 120))));
            });
        } else if !o.loaded {
            egui::CentralPanel::default().show(ui, |ui| {
                ui.add_space(30.0);
                ui.vertical_centered(|ui| {
                    ui.spinner();
                    ui.label("Loading battle...");
                    let step = |done: bool, what: &str| if done { String::new() } else { format!(" {what}") };
                    let waiting = format!(
                        "{}{}{}{}",
                        step(o.info.is_some(), "details"),
                        step(o.map.is_some(), "map"),
                        step(o.battle.is_some(), "battle data"),
                        step(icons_done, "icons")
                    );
                    if !waiting.is_empty() {
                        ui.label(RichText::new(format!("waiting for:{waiting}")).small().color(Color32::from_gray(130)));
                    }
                });
            });
        } else {
            o.viewer.ui(ui);
        }
        if back {
            go("/");
            self.route = "/".into();
            self.open = None;
            // The viewer may have changed the UI scale.
            self.ui_scale = livereplay::viewer::settings::ViewerSettings::load().ui_scale;
            self.next_live = 0.0;
            if self.list.is_none() {
                self.load_list(ctx);
            }
        }
    }
}

impl eframe::App for WebApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        self.sync_route(ctx);
        while let Ok(ev) = self.rx.try_recv() {
            self.handle(ctx, ev);
        }
        self.start_viewer();
        if self.open.is_some() {
            self.viewer_page(ui);
        } else {
            self.battles_page(ui);
        }
    }
}

/// The player(s) of a battle in a list: everyone who uploaded it.
fn names(b: &BattleInfo) -> String {
    battle_table::BattleRow::player(b).into_owned()
}

/// Today in the browser's local time.
fn local_today() -> livereplay::viewer::battle_table::Day {
    let now = js_sys::Date::new_0();
    (now.get_full_year() as i32, now.get_month() + 1, now.get_date())
}
