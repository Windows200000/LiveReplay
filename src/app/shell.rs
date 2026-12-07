//! The desktop window: replay library on the start page, the viewer when a replay is open.

use std::path::PathBuf;
use std::sync::{mpsc, Arc};

use eframe::egui::{self, Color32, RichText};

use super::config::Config;
use super::library::{self, ReplayEntry, ScanEvent};
use super::table::{self, Action, Extra, Table};
use super::desktop;
use super::update::{self, Updater};
use super::upload::{self, Uploader};
use crate::viewer::player::native::Engine;
use crate::viewer::player::ReplayViewer;

pub struct App {
    cfg: Config,
    entries: Vec<ReplayEntry>,
    status: String,
    selected: Option<usize>,
    scan: Option<mpsc::Receiver<ScanEvent>>,
    /// Settings window: Some(edited copy) while open.
    editing: Option<Config>,
    /// The question where the replays are (no finished replay came after a live battle): the
    /// folder typed so far.
    replays_ask: Option<String>,
    viewer: Option<ReplayViewer>,
    /// Game data shared between viewers (loaded once).
    engine: Option<Arc<Engine>>,
    first_frame: bool,
    /// Sorted column (see `table::COLUMNS`) and direction; default newest first.
    sort: (usize, bool),
    table: Table,
    uploader: Uploader,
    /// Settings window: chosen validity (days) for a new live viewing code.
    code_days: u32,
    /// Result of a code request running in the background.
    code_rx: Option<mpsc::Receiver<Result<CodeOp, String>>>,
    code_msg: String,
    /// Consent dialog open: replays waiting to be uploaded (empty = for live uploads).
    consent: Option<Vec<PathBuf>>,
    /// UI scale on the replay list (shared with the viewer's setting).
    ui_scale: f32,
    /// The battle being played right now (`temp.wotreplay`): its size when read, and its summary.
    /// Filled by a background thread (reading it needs the game data).
    in_progress: Arc<std::sync::Mutex<Option<(u64, ReplayEntry)>>>,
    in_progress_loading: Arc<std::sync::atomic::AtomicBool>,
    in_progress_checked: f64,
    /// The consent dialog is the first-start question.
    consent_first: bool,
    /// First start: link the Wargaming account before the upload question.
    gate: Gate,
    /// The open replay's web link, looked up on the server (it wasn't in this PC's upload list).
    share_rx: Option<mpsc::Receiver<String>>,
    /// The open replay's file (for "Upload battle" in the viewer) and when that upload was asked for.
    viewer_file: Option<PathBuf>,
    viewer_upload_at: f64,
    /// The open-source licences window is open.
    licences_open: bool,
    /// The stats card's icons for the replay list's columns (from the game files, loaded once).
    list_icons: crate::viewer::theme::IconTextures,
    list_icons_rx: Option<mpsc::Receiver<Vec<(crate::viewer::theme::Icon, crate::gamedata::dds::Image)>>>,
    /// "Delete all my data" was clicked once (asks again before deleting).
    confirm_delete: bool,
    /// Settings: this PC's battles on the server (loaded on request), for deleting single ones.
    my_battles: Option<Vec<crate::net::api::BattleInfo>>,
    /// The server operator's contact (asked once when the settings are opened).
    server_contact: Option<String>,
    /// Whether the server offers the Wargaming login, and whether uploads need it.
    wg: (bool, bool),
    /// Names of this PC proven with a Wargaming login (None = not asked yet).
    verified: Option<Vec<String>>,
    contact_rx: Option<mpsc::Receiver<crate::net::api::ServerInfo>>,
    /// New versions (background check, download, install).
    updater: Updater,
    /// The update notice was closed for this state.
    update_dismissed: Option<update::State>,
    /// Last update state shown in the tray tooltip.
    tray_state: Option<update::State>,
    /// Go to the tray in the next frame (close button).
    hide_next: bool,
    /// Started with `--tray`: go there after this many frames (eframe shows the window itself
    /// after its first frame, which would undo it).
    tray_in_frames: u8,
    /// Delete dialog open: the replays, and where to delete them (this PC / the server).
    delete: Option<DeleteDialog>,
    /// Server deletions running in the background: their result message.
    delete_rx: Option<mpsc::Receiver<String>>,
    /// Win-rate analysis window, and its battles (the list's shown rows) with what they were made from.
    analysis: crate::viewer::analysis::Analysis,
    analysis_data: (u64, Vec<crate::net::api::AnalysisBattle>),
}

struct DeleteDialog {
    paths: Vec<String>,
    local: bool,
    online: bool,
    /// How many of them this PC uploaded.
    uploaded: usize,
}

fn file_name(path: &str) -> String {
    std::path::Path::new(path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default()
}

enum CodeOp {
    Created(String, u64),
    Revoked(String),
    /// Server data requests (download / delete): message for the user.
    Done(String),
    /// Everything deleted (this many battles): the PC gets a new upload key.
    DeletedAll(usize),
    Battles(Vec<crate::net::api::BattleInfo>),
    BattleDeleted(String),
    /// Names proven with a Wargaming login.
    Verified(Vec<String>),
}

/// What uploading means, shown before the first upload (and in Settings).
const UPLOAD_NOTICE: &str = "Uploaded battles are public on wot.arne.my once they are over, including the names, clan tags, \
account IDs and battle results of all players in them. The original replay file is stored too, but not shown to anyone. A live battle is only visible to people with one of your viewing codes \
until it ends. You can delete your uploads at any time (Settings > Server, or right-click a replay).";

impl Default for App {
    fn default() -> Self {
        crate::dirs::migrate_old_folders();
        let cfg = Config::load();
        // First start: ask once whether to upload battles.
        let first_ask = !cfg.upload_asked && !cfg.upload_consent;
        // The start-up entry follows the exe (it may have moved).
        if cfg.autostart {
            let _ = desktop::set_autostart(true);
        }
        let uploader = Uploader::start(cfg.clone());
        // For trying out the question where the replays are (`LIVEREPLAY_ASK_REPLAYS=1`).
        if std::env::var_os("LIVEREPLAY_ASK_REPLAYS").is_some() {
            uploader.status.lock().unwrap().ask_replays = true;
        }
        let shown_columns = cfg.replay_columns.clone();
        Self {
            updater: {
                let (temp, status) = (PathBuf::from(&cfg.replays_dir).join("temp.wotreplay"), uploader.status.clone());
                let idle = move || std::fs::metadata(&temp).map_or(true, |m| m.len() == 0) && status.lock().map_or(false, |s| s.queued == 0);
                Updater::start(cfg.update_notify, cfg.auto_update && Updater::can_install(), Box::new(idle))
            },
            hide_next: false,
            delete: None,
            delete_rx: None,
            analysis: Default::default(),
            analysis_data: (0, Vec::new()),
            tray_in_frames: 0,
            update_dismissed: None,
            tray_state: None,
            uploader,
            code_days: 7,
            code_rx: None,
            code_msg: String::new(),
            // First start: the Wargaming sign-in first (if the server has it), then the upload question.
            consent: None,
            consent_first: first_ask,
            // Every start until this PC's player name is proven with Wargaming.
            gate: Gate::start(cfg.upload_key.clone()),
            share_rx: None,
            viewer_file: None,
            viewer_upload_at: 0.0,
            licences_open: false,
            list_icons: Default::default(),
            list_icons_rx: {
                let (tx, rx) = mpsc::channel();
                let game_dir = cfg.game_dir.clone();
                std::thread::spawn(move || {
                    let Some(g) = crate::gamedata::find_game_dir(&game_dir).map(crate::gamedata::GameData::new) else { return };
                    let v = crate::viewer::theme::Icon::ALL.iter().filter_map(|ic| Some((*ic, g.gui_icon(ic.game_path()?)?))).collect();
                    let _ = tx.send(v);
                });
                Some(rx)
            },
            ui_scale: crate::viewer::settings::ViewerSettings::load().ui_scale,
            in_progress: Default::default(),
            in_progress_loading: Default::default(),
            in_progress_checked: -10.0,
            confirm_delete: false,
            my_battles: None,
            server_contact: None,
            wg: (false, false),
            verified: None,
            contact_rx: None,
            cfg,
            entries: Vec::new(),
            status: String::new(),
            selected: None,
            scan: None,
            editing: None,
            replays_ask: None,
            viewer: None,
            engine: None,
            first_frame: true,
            sort: (4, true),
            table: {
                let mut t = Table::default();
                t.set_shown_names(&shown_columns);
                t.multi_select = true;
                t
            },
        }
    }
}

impl App {
    fn rescan(&mut self) {
        self.scan = Some(library::scan(self.cfg.finished_dir(), self.cfg.game_dir.clone()));
    }

    /// The selected replays by path (row indices change when the list is re-read or re-sorted).
    fn keep_selection(&self) -> (Option<String>, Vec<String>) {
        let path = |i: &usize| self.entries.get(*i).map(|e| e.path.clone());
        (self.selected.as_ref().and_then(path), self.table.marked().iter().filter_map(path).collect())
    }

    fn restore_selection(&mut self, (sel, marked): (Option<String>, Vec<String>)) {
        let pos: std::collections::HashMap<&str, usize> = self.entries.iter().enumerate().map(|(i, e)| (e.path.as_str(), i)).collect();
        self.selected = sel.and_then(|p| pos.get(p.as_str()).copied());
        let rows: Vec<usize> = marked.iter().filter_map(|p| pos.get(p.as_str()).copied()).collect();
        self.table.set_selection(rows);
    }

    /// Replace the list (re-read), keeping the selection and the sort order.
    fn set_entries(&mut self, entries: Vec<ReplayEntry>) {
        let keep = self.keep_selection();
        self.entries = entries;
        self.sort_entries();
        self.restore_selection(keep);
    }

    fn sort_entries(&mut self) {
        let keep = self.keep_selection();
        let (col, desc) = self.sort;
        self.entries.sort_by(|a, b| {
            let primary = table::compare(a, b, col);
            let primary = if desc { primary.reverse() } else { primary };
            // Ties: newest first.
            primary.then_with(|| b.date_key().cmp(&a.date_key()))
        });
        self.restore_selection(keep);
    }

    fn engine_from_viewer(&mut self) {
        if self.engine.is_none() {
            self.engine = self.viewer.as_ref().and_then(|v| v.engine.clone());
        }
    }

    pub fn open_viewer(&mut self, path: PathBuf) {
        self.engine_from_viewer();
        let name = path.file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
        let path_for_upload = path.clone();
        let mut v = ReplayViewer::open(path, self.engine.clone(), self.cfg.game_dir.clone());
        // Uploaded replays can be shared ("Copy link" below the map, or right-click the map).
        v.share_base = upload::uploaded().get(&name).map(|id| upload::battle_link(id));
        v.can_upload = true;
        self.viewer_file = Some(path_for_upload.clone());
        if v.share_base.is_none() {
            // Maybe on the server anyway (uploaded live, or from another install): look it up.
            if let Some(e) = self.entries.iter().find(|e| std::path::Path::new(&e.path).file_name().map(|f| f.to_string_lossy().into_owned()) == Some(name.clone())).cloned() {
                let (tx, rx) = mpsc::channel();
                let key = self.cfg.upload_key.clone();
                std::thread::spawn(move || {
                    if let Some(link) = upload::find_battle_link(&key, &e) {
                        let _ = tx.send(link);
                    }
                });
                self.share_rx = Some(rx);
            }
        }
        self.viewer = Some(v);
    }

    /// Open a replay `at` seconds after battle start (paused).
    pub fn open_viewer_at(&mut self, path: PathBuf, at: f32) {
        self.open_viewer(path);
        if let Some(v) = &mut self.viewer {
            v.start_at = Some(at);
        }
    }

    /// Follow the battle being played right now.
    pub fn open_live(&mut self) {
        self.engine_from_viewer();
        self.viewer = Some(ReplayViewer::open_live(PathBuf::from(&self.cfg.replays_dir), self.engine.clone(), self.cfg.game_dir.clone()));
    }

    /// Apply a share link's options (`--link "t=..&v=3d&cam=.."`, testing).
    pub fn apply_link(&mut self, query: &str) {
        if let Some(v) = &mut self.viewer {
            v.apply_link(query);
        }
    }

    /// Look for the battle in progress in another folder (`--replays <dir>`, testing; not saved).
    pub fn watch_replays_dir(&mut self, dir: String) {
        self.cfg.replays_dir = dir;
    }

    /// Go to the tray in the first frame (`--tray`: started with the computer).
    pub fn start_in_tray(&mut self) {
        self.tray_in_frames = 3;
    }

    /// Open the settings window (`--settings`, testing).
    pub fn open_settings(&mut self) {
        self.editing = Some(self.cfg.clone());
    }

    pub fn force_3d(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.set_3d(true);
        }
    }

    pub fn force_2d(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.set_3d(false);
        }
    }

    /// Start playing right away (also after `--at`).
    pub fn autoplay(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.autoplay = true;
        }
    }

    /// Open with your own tank's stats panel pinned (testing).
    pub fn pin_own(&mut self) {
        if let Some(v) = &mut self.viewer {
            v.pin_own = true;
        }
    }

    /// Point the 3D camera at a world position (x, z).
    pub fn look_at(&mut self, x: f32, z: f32) {
        if let Some(v) = &mut self.viewer {
            v.look_at = Some([x, z]);
        }
    }

    /// Camera orbit for `--look` (yaw and pitch in degrees, distance in metres).
    pub fn orbit(&mut self, yaw: f32, pitch: f32, dist: f32) {
        if let Some(v) = &mut self.viewer {
            v.orbit = Some([yaw.to_radians(), pitch.to_radians(), dist]);
        }
    }

    fn library_page(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        for ev in self.scan.as_ref().map(|rx| rx.try_iter().collect::<Vec<_>>()).unwrap_or_default() {
            match ev {
                ScanEvent::Progress { done, total } => self.status = format!("Reading replays {done}/{total}"),
                ScanEvent::Finished(entries) => {
                    self.status = format!("{} replays", entries.len());
                    self.set_entries(entries);
                    self.scan = None;
                }
            }
        }
        if self.scan.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(200));
        }

        egui::Panel::top("library_top").show(ui, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading("LiveReplay");
                ui.separator();
                if ui.button("Settings").clicked() {
                    self.editing = Some(self.cfg.clone());
                }
                if ui.add_enabled(self.scan.is_none(), egui::Button::new("Rescan")).clicked() {
                    self.rescan();
                }
                if ui
                    .button(RichText::new("Live battle").color(Color32::from_rgb(255, 90, 80)))
                    .on_hover_text("Follow the battle you are playing right now (while World of Tanks is running)")
                    .clicked()
                {
                    self.open_live();
                }
                if ui.selectable_label(self.analysis.open, "Win rates").on_hover_text("Win rate of every tank your team played, per teammate, every tank and map, for a player or a clan (the battles the list shows; default: the last 2 weeks of Skirmishes)").clicked() {
                    self.analysis.open = !self.analysis.open;
                }
                ui.separator();
                // The website: opened signed in (when this PC's name is proven); the plain address can be copied.
                let site = upload::server_url();
                let shown = site.trim_start_matches("https://").trim_start_matches("http://").to_string();
                let link = ui.link(format!("{shown} \u{2197}")).on_hover_text("Open the website (signed in as you, if your name is linked with Wargaming)");
                if link.clicked() {
                    let (key, ctx2) = (self.cfg.upload_key.clone(), ui.ctx().clone());
                    std::thread::spawn(move || {
                        let url = upload::website_link(&key).unwrap_or_else(|_| upload::server_url());
                        ctx2.open_url(egui::OpenUrl::new_tab(url));
                    });
                }
                if ui.small_button("Copy").on_hover_text(format!("Copy {site}")).clicked() {
                    ui.ctx().copy_text(site.clone());
                    self.status = format!("Copied {site}");
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let chosen = self.selected.and_then(|i| self.entries.get(i)).map(|e| PathBuf::from(&e.path));
                    if ui.add_enabled(chosen.is_some(), egui::Button::new("Watch in game")).clicked() {
                        if let Err(e) = super::launch::watch_in_game(&self.cfg, chosen.as_deref().unwrap()) {
                            self.status = e;
                        }
                    }
                    if ui.add_enabled(chosen.is_some(), egui::Button::new("Open")).clicked() {
                        self.open_viewer(chosen.clone().unwrap());
                    }
                    let n = self.selected_paths().len();
                    let label = if n > 1 { format!("Delete {n}...") } else { "Delete...".to_string() };
                    let tip = "Delete the selected replays from this PC and / or the server (Ctrl-click / Shift-click selects several, Ctrl+A all shown)";
                    if ui.add_enabled(n > 0, egui::Button::new(label)).on_hover_text(tip).clicked() {
                        self.ask_delete(self.selected_paths());
                    }
                    // Upload many at once: every replay the list shows (its filters apply) or the
                    // selected ones; those already on the server are left out.
                    ui.menu_button("Upload...", |ui| {
                        let up = upload::uploaded();
                        let new = |paths: Vec<String>| -> Vec<PathBuf> { paths.into_iter().filter(|p| !up.contains_key(&file_name(p))).map(PathBuf::from).collect() };
                        let shown = new(self.entries.iter().filter(|e| self.table.passes(*e)).map(|e| e.path.clone()).collect());
                        let selected = self.selected_paths();
                        let n_sel = selected.len();
                        let selected = new(selected);
                        let mut go = None;
                        if ui.add_enabled(!shown.is_empty(), egui::Button::new(format!("All shown ({} not uploaded yet)", shown.len()))).on_hover_text("Every replay the list shows, with its filters").clicked() {
                            go = Some(shown);
                        }
                        let label = if n_sel == 0 { "Selected (none selected)".to_string() } else { format!("{n_sel} selected ({} not uploaded yet)", selected.len()) };
                        if ui.add_enabled(!selected.is_empty(), egui::Button::new(label)).on_hover_text("Ctrl-click / Shift-click selects several, Ctrl+A all shown").clicked() {
                            go = Some(selected);
                        }
                        if let Some(paths) = go {
                            self.request_upload(paths);
                            ui.close();
                        }
                    })
                    .response
                    .on_hover_text("Upload the replays the list shows, or the selected ones, to wot.arne.my");
                    let up = self.uploader.status.lock().unwrap().clone();
                    let line = if up.line.is_empty() { self.status.clone() } else { format!("{}   {}", self.status, up.line) };
                    // One line, cut to the free space (long errors used to run over the buttons).
                    let w = ui.available_width().max(40.0);
                    ui.add_sized([w, 20.0], egui::Label::new(RichText::new(&line).color(Color32::from_gray(160))).truncate()).on_hover_text(&line);
                    if up.queued > 0 {
                        ctx.request_repaint_after(std::time::Duration::from_millis(500));
                    }
                });
            });
            ui.add_space(4.0);
        });

        // The battle in progress: checked every 2 s; read once per battle (the file only grows).
        let now = ctx.input(|i| i.time);
        if now - self.in_progress_checked > 2.0 {
            self.in_progress_checked = now;
            let path = PathBuf::from(&self.cfg.replays_dir).join("temp.wotreplay");
            let len = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
            let mut cur = self.in_progress.lock().unwrap();
            if len == 0 {
                *cur = None;
            } else if cur.as_ref().map_or(true, |(l, _)| len < *l) {
                use std::sync::atomic::Ordering;
                if !self.in_progress_loading.swap(true, Ordering::SeqCst) {
                    let (out, busy) = (self.in_progress.clone(), self.in_progress_loading.clone());
                    let (engine, game_dir, ctx) = (self.engine.clone(), self.cfg.game_dir.clone(), ctx.clone());
                    std::thread::spawn(move || {
                        let entry = crate::viewer::player::native::get_engine(engine, &game_dir).ok().and_then(|e| {
                            let b = crate::replay::battle::Battle::load(&path, &e.game, &e.defs).ok()?;
                            Some(library::summarize(&path, Some(&e.game)).unwrap_or_else(|| library::live_entry(&path, &b, &e.game)))
                        });
                        if let Some(e) = entry.filter(|e| !e.player_name.is_empty()) {
                            *out.lock().unwrap() = Some((len, e));
                            ctx.request_repaint();
                        }
                        busy.store(false, Ordering::SeqCst);
                    });
                }
            } else if let Some((l, _)) = cur.as_mut() {
                *l = len;
            }
        }
        ctx.request_repaint_after(std::time::Duration::from_secs(2));
        let mut watch_live = false;
        let in_progress = self.in_progress.lock().unwrap().as_ref().map(|(_, e)| e.clone());
        if let Some(e) = &in_progress {
            egui::Panel::top("in_progress").show(ui, |ui| {
                ui.add_space(4.0);
                let red = Color32::from_rgb(255, 80, 70);
                let text = format!("LIVE   {}   {}   {}   {}   in progress", e.player_name, e.tank, e.map, e.mode);
                let b = egui::Button::new(RichText::new(text).color(Color32::WHITE).strong())
                    .fill(red.gamma_multiply(0.35))
                    .stroke(egui::Stroke::new(1.0_f32, red))
                    .min_size(egui::vec2(ui.available_width(), 30.0));
                watch_live = ui.add(b).on_hover_text("Watch the battle you are playing right now").clicked();
                ui.add_space(2.0);
            });
        }
        if watch_live {
            self.open_live();
        }

        let columns_before = self.table.shown_names();
        self.table.today = Some(library::today());
        let entries = &self.entries;
        let action = egui::CentralPanel::default().show(ui, |ui| self.table.show(ui, entries, &mut self.selected, self.sort, &self.list_icons, |ui, idx, visible| table::menu(ui, entries, idx, visible))).inner;
        match action {
            Action::Open(i) => {
                if let Some(e) = self.entries.get(i) {
                    self.open_viewer(PathBuf::from(e.path.clone()));
                }
            }
            Action::Other(Extra::Open(p)) => self.open_viewer(PathBuf::from(p)),
            Action::Sort(col, desc) => {
                self.sort = (col, desc);
                self.sort_entries();
            }
            Action::Other(Extra::Upload(paths)) => self.request_upload(paths.into_iter().map(PathBuf::from).collect()),
            Action::Other(Extra::Delete(paths)) => self.ask_delete(paths),
            Action::Other(Extra::CopyLink(path)) => {
                let name = std::path::Path::new(&path).file_name().map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                match upload::uploaded().get(&name) {
                    Some(id) => {
                        ctx.copy_text(upload::battle_link(id));
                        self.status = "Web link copied".into();
                    }
                    None => self.status = "Not uploaded yet (right-click > Upload)".into(),
                }
            }
            Action::None => {}
        }
        // Delete key: ask how to delete the selected replays.
        let typing = ctx.memory(|m| m.focused().is_some());
        if self.delete.is_none() && !typing && ctx.input(|i| i.key_pressed(egui::Key::Delete)) {
            let paths = self.selected_paths();
            if !paths.is_empty() {
                self.ask_delete(paths);
            }
        }
        let columns_now = self.table.shown_names();
        if columns_now != columns_before {
            self.cfg.replay_columns = columns_now;
            self.cfg.save();
        }
    }

    /// First start: link the Wargaming account (uploads need it), then ask about uploading.
    fn gate_window(&mut self, ctx: &egui::Context) {
        // Answers from the background.
        match &self.gate {
            Gate::Checking(rx) => match rx.try_recv() {
                Ok(Ok(true)) => self.gate = Gate::Done,
                Ok(Ok(false)) => self.gate = Gate::NeedLogin(String::new()),
                Ok(Err(e)) => self.gate = Gate::Offline(e),
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(200)),
            },
            Gate::Waiting(rx) => match rx.try_recv() {
                Ok(Ok(v)) => {
                    self.verified = Some(v);
                    self.gate = Gate::Done;
                }
                Ok(Err(e)) => self.gate = Gate::NeedLogin(e),
                Err(_) => ctx.request_repaint_after(std::time::Duration::from_millis(300)),
            },
            _ => {}
        }
        if matches!(self.gate, Gate::Done) {
            // On to the upload question (asked once, on the first start).
            self.gate = Gate::Off;
            if self.consent_first {
                self.consent = Some(Vec::new());
            }
            return;
        }
        if matches!(self.gate, Gate::Off) {
            return;
        }
        let blue = Color32::from_rgb(38, 112, 226);
        let mut action = None;
        // Modal: the rest of the window is greyed out and can't be used meanwhile.
        egui::Modal::new(egui::Id::unique("wg_gate")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.vertical_centered(|ui| ui.heading("Link your Wargaming account"));
            ui.add_space(6.0);
            ui.add(egui::Label::new("To upload battles to wot.arne.my, LiveReplay first needs to know that your player name is yours: sign in with your Wargaming account. Then only you can upload or delete battles under your name.").wrap());
            ui.add_space(4.0);
            ui.add(egui::Label::new(RichText::new("The sign-in happens on Wargaming's own website in your browser; your password never reaches LiveReplay.").color(Color32::from_gray(170))).wrap());
            ui.add_space(10.0);
            match &self.gate {
                Gate::Checking(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Contacting wot.arne.my...");
                    });
                }
                Gate::Waiting(_) => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Finish the sign-in in your browser...");
                    });
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        // The browser page was closed or failed: start over (opens a new sign-in page).
                        if ui.button("Try again").on_hover_text("Opens a new Wargaming sign-in page in your browser").clicked() {
                            action = Some(true);
                        }
                    });
                }
                Gate::NeedLogin(msg) => {
                    if !msg.is_empty() {
                        ui.label(RichText::new(msg).color(Color32::from_rgb(255, 120, 110)));
                        ui.add_space(4.0);
                    }
                    ui.vertical_centered(|ui| {
                        if ui.add(egui::Button::new(RichText::new("Sign in with Wargaming").color(Color32::WHITE).strong().size(15.0)).fill(blue).min_size(egui::vec2(240.0, 38.0))).clicked() {
                            action = Some(true);
                        }
                    });
                }
                Gate::Offline(e) => {
                    ui.label(RichText::new(format!("wot.arne.my can't be reached right now ({e}).")).color(Color32::from_rgb(255, 120, 110)));
                    ui.add_space(6.0);
                    ui.horizontal(|ui| {
                        if ui.button("Try again").clicked() {
                            action = Some(true);
                        }
                        // Nothing can be uploaded without the server anyway; asked again at the next start.
                        if ui.add(egui::Button::new(RichText::new("Continue without uploading").small().color(Color32::from_gray(190))).fill(Color32::from_gray(60))).clicked() {
                            action = Some(false);
                        }
                    });
                }
                _ => {}
            }
        });
        match action {
            Some(true) if matches!(self.gate, Gate::Offline(_)) => self.gate = Gate::start(self.cfg.upload_key.clone()),
            Some(true) => {
                let rx = wg_login_thread(ctx.clone(), self.cfg.upload_key.clone(), self.cfg.game_dir.clone());
                self.gate = Gate::Waiting(rx);
            }
            Some(false) => {
                self.gate = Gate::Off;
                self.consent_first = false;
            }
            None => {}
        }
    }

    /// Win-rate analysis of the battles the list shows (its filters apply too).
    fn analysis_window(&mut self, ctx: &egui::Context) {
        if !self.analysis.open {
            return;
        }
        let shown: Vec<usize> = (0..self.entries.len()).filter(|&i| self.table.passes(&self.entries[i])).collect();
        let key = {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for &i in &shown {
                (&self.entries[i].path, self.entries[i].winner, self.entries[i].roster.len()).hash(&mut h);
            }
            h.finish()
        };
        if self.analysis_data.0 != key || self.analysis_data.1.is_empty() && !shown.is_empty() {
            let data = shown
                .iter()
                .map(|&i| &self.entries[i])
                .map(|e| crate::net::api::AnalysisBattle { date: e.date.clone(), map: e.map.clone(), mode: e.mode.clone(), winner: e.winner, roster: e.roster.clone() })
                .collect();
            self.analysis_data = (key, data);
        }
        let note = format!("From the {} replays the list shows (its filters apply too).{}", shown.len(), if self.scan.is_some() { " Reading the replays..." } else { "" });
        self.analysis.window(ctx, &self.analysis_data.1, Some(library::today()), &note, self.scan.is_some());
    }

    /// The selected replays that pass the list's filters.
    fn selected_paths(&self) -> Vec<String> {
        self.table.selection(&self.entries, self.selected).into_iter().filter_map(|i| self.entries.get(i)).map(|e| e.path.clone()).collect()
    }

    /// Upload these replays (after asking for consent the first time).
    fn request_upload(&mut self, paths: Vec<PathBuf>) {
        if paths.is_empty() {
            return;
        }
        if self.cfg.upload_consent {
            self.status = format!("Uploading {} replays", paths.len());
            self.uploader.upload(paths);
        } else {
            self.consent = Some(paths);
        }
    }

    fn ask_delete(&mut self, paths: Vec<String>) {
        if !paths.is_empty() {
            let up = upload::uploaded();
            let uploaded = paths.iter().filter(|p| up.contains_key(&file_name(p))).count();
            self.delete = Some(DeleteDialog { paths, local: true, online: false, uploaded });
        }
    }

    /// Delete replays: from this PC (into the Recycle Bin) and / or from the server, as ticked.
    fn delete_window(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.delete_rx {
            match rx.try_recv() {
                Ok(msg) => {
                    self.status = msg;
                    self.delete_rx = None;
                }
                Err(mpsc::TryRecvError::Empty) => ctx.request_repaint_after(std::time::Duration::from_millis(300)),
                Err(_) => self.delete_rx = None,
            }
        }
        let Some(d) = &mut self.delete else { return };
        let n = d.paths.len();
        let bin = if cfg!(windows) { "Recycle Bin" } else { "Trash" };
        let site = upload::server_url().trim_start_matches("https://").trim_start_matches("http://").to_string();
        let (mut go, mut cancel) = (false, false);
        egui::Modal::new(egui::Id::unique("delete_replays")).show(ctx, |ui| {
            ui.set_max_width(440.0);
            ui.heading(if n == 1 { "Delete this replay?".to_string() } else { format!("Delete {n} replays?") });
            if n == 1 {
                ui.label(RichText::new(file_name(&d.paths[0])).small().color(Color32::from_gray(170)));
            }
            ui.add_space(8.0);
            ui.checkbox(&mut d.local, "Local").on_hover_text(format!("The replay files on this PC (they go into the {bin})"));
            ui.label(RichText::new(format!("    from this PC, into the {bin}")).small().color(Color32::from_gray(160)));
            ui.add_space(4.0);
            ui.add_enabled_ui(d.uploaded > 0 && self.delete_rx.is_none(), |ui| {
                ui.checkbox(&mut d.online, "Online").on_hover_text(format!("Your uploads of these battles on {site}"));
            });
            let online_note = match d.uploaded {
                0 if n == 1 => "    not uploaded from this PC".to_string(),
                0 => "    none of them was uploaded from this PC".to_string(),
                u if u == n => format!("    from {site}"),
                u => format!("    from {site} ({u} of the {n} are uploaded)"),
            };
            ui.label(RichText::new(online_note).small().color(Color32::from_gray(160)));
            if d.uploaded == 0 {
                d.online = false;
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                cancel = ui.button("Cancel").clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let red = Color32::from_rgb(200, 60, 55);
                    let b = egui::Button::new(RichText::new("Delete").color(Color32::WHITE).strong()).fill(red).min_size(egui::vec2(100.0, 28.0));
                    go = ui.add_enabled(d.local || d.online, b).clicked();
                });
            });
        });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            cancel = true;
        }
        if cancel {
            self.delete = None;
        }
        if !go {
            return;
        }
        let Some(d) = self.delete.take() else { return };
        let mut msg = Vec::new();
        if d.online {
            let up = upload::uploaded();
            let names: Vec<String> = d.paths.iter().map(|p| file_name(p)).filter(|f| up.contains_key(f)).collect();
            let n_online = names.len();
            let (tx, rx) = mpsc::channel();
            let key = self.cfg.upload_key.clone();
            std::thread::spawn(move || {
                let mut errors = Vec::new();
                let total = names.len();
                for f in &names {
                    if let Err(e) = upload::delete_upload(&key, f) {
                        errors.push(e);
                    }
                }
                let ok = total - errors.len();
                let mut m = format!("Deleted {ok} of {total} from the server");
                if let Some(e) = errors.first() {
                    m += &format!(" (failed: {e})");
                }
                let _ = tx.send(m);
            });
            self.delete_rx = Some(rx);
            msg.push(format!("Deleting {n_online} from the server..."));
        }
        if d.local {
            let mut gone = std::collections::HashSet::new();
            let mut error = None;
            for p in &d.paths {
                match trash::delete(p) {
                    Ok(()) => {
                        gone.insert(p.clone());
                    }
                    Err(e) => error = Some(e.to_string()),
                }
            }
            let keep = self.keep_selection();
            self.entries.retain(|e| !gone.contains(&e.path));
            self.restore_selection(keep);
            msg.insert(0, format!("Moved {} of {} replays into the {bin}", gone.len(), d.paths.len()));
            if let Some(e) = error {
                msg.push(format!("(failed: {e})"));
            }
            if self.scan.is_none() {
                self.rescan();
            }
        }
        self.status = msg.join("   ");
    }

    /// Asked once before anything is uploaded.
    fn consent_window(&mut self, ctx: &egui::Context) {
        if self.consent.is_none() {
            return;
        }
        let (mut yes, mut no) = (false, false);
        let title = if self.consent_first { "Upload your battles?" } else { "Upload to wot.arne.my?" };
        egui::Modal::new(egui::Id::unique("upload_consent")).show(ctx, |ui| {
            ui.set_max_width(460.0);
            ui.vertical_centered(|ui| ui.heading(title));
            ui.add_space(6.0);
            if self.consent_first {
                ui.add(egui::Label::new("LiveReplay can upload the battles you play to wot.arne.my, so you can watch them in the browser, share them and let friends with a code watch you live. You can change this any time in Settings.").wrap());
                ui.add_space(6.0);
            }
            ui.add(egui::Label::new(RichText::new(UPLOAD_NOTICE).color(Color32::from_gray(170))).wrap());
            ui.add_space(4.0);
            ui.hyperlink_to("Privacy policy", upload::privacy_url());
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                // Small grey "no" on the left, big blue "yes" on the right.
                no = ui.add(egui::Button::new(RichText::new("No").small().color(Color32::from_gray(200))).fill(Color32::from_gray(60)).min_size(egui::vec2(60.0, 24.0))).clicked();
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    yes = ui.add(egui::Button::new(RichText::new("Upload my battles").color(Color32::WHITE).strong().size(15.0)).fill(Color32::from_rgb(38, 112, 226)).min_size(egui::vec2(200.0, 38.0))).clicked();
                });
            });
        });
        if yes || no {
            self.cfg.upload_asked = true;
            if let Some(d) = &mut self.editing {
                d.upload_asked = true;
            }
        }
        if yes {
            let paths = self.consent.take().unwrap_or_default();
            self.cfg.upload_consent = true;
            if paths.is_empty() {
                // Live uploads on (first start, or the Settings checkbox).
                self.cfg.upload_live = true;
            }
            if let Some(d) = &mut self.editing {
                d.upload_consent = true;
                if paths.is_empty() {
                    d.upload_live = true;
                }
            }
            self.cfg.save();
            self.uploader.set_config(self.cfg.clone());
            if !paths.is_empty() {
                self.uploader.upload(paths);
            }
            self.consent_first = false;
        } else if no {
            self.consent = None;
            self.consent_first = false;
            self.cfg.save();
        }
    }

    /// The third-party licences, built into the app (THIRD_PARTY_LICENSES.md).
    /// No finished replay came after a live battle although the game should have saved one: where
    /// are the replays? The answer is kept (and reported to the server, which logs it).
    fn replays_question(&mut self, ctx: &egui::Context) {
        if std::mem::take(&mut self.uploader.status.lock().unwrap().ask_replays) && self.replays_ask.is_none() {
            self.replays_ask = Some(String::new());
        }
        let Some(mut folder) = self.replays_ask.take() else { return };
        let mut answer: Option<Config> = None;
        // No close button: one of the answers is picked.
        egui::Window::new("Finished replays not found").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
            ui.set_max_width(460.0);
            let setting = match super::game_prefs::replay_saving() {
                super::game_prefs::ReplaySaving::Unknown => "LiveReplay could not read whether the game saves replays".to_string(),
                _ => "The game is set to save every battle's replay (its setting \"Battle replays\")".to_string(),
            };
            ui.label(format!("{setting}, but no replay of your last battle was found in {}.", self.cfg.finished_dir().display()));
            ui.label(RichText::new("Your battles were uploaded live; with the replay they also get their result and the whole enemy team.").small().color(Color32::from_gray(160)));
            ui.add_space(6.0);
            if ui.button("I don't save replays").on_hover_text("LiveReplay then keeps a copy of each finished battle itself. To get replays from the game: its settings, \"Battle replays\": all.").clicked() {
                answer = Some(Config { replays_saving: "none".into(), ..self.cfg.clone() });
            }
            ui.add_space(4.0);
            ui.label("They are saved in another folder:");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut folder).hint_text("folder with the .wotreplay files").desired_width(330.0));
                let dir = PathBuf::from(folder.trim());
                let ok = !folder.trim().is_empty() && dir.is_dir();
                if ui.add_enabled(ok, egui::Button::new("Use this folder")).on_hover_text("Only for finished replays: the battle being played is still read from the replays folder").clicked() {
                    answer = Some(Config { replays_saving: "folder".into(), finished_replays_dir: folder.trim().to_string(), ..self.cfg.clone() });
                }
            });
            ui.label(RichText::new(format!("The battle being played stays read from {}.", self.cfg.replays_dir)).small().color(Color32::from_gray(160)));
            ui.add_space(6.0);
            if ui.button("Ask me again next time").clicked() {
                answer = Some(self.cfg.clone());
            }
        });
        match answer {
            Some(new) => {
                if new != self.cfg {
                    self.apply_settings(new);
                }
            }
            None => self.replays_ask = Some(folder),
        }
    }

    fn licences_window(&mut self, ctx: &egui::Context) {
        if !self.licences_open {
            return;
        }
        let mut open = true;
        egui::Window::new("Open-source licences").open(&mut open).default_size([640.0, 520.0]).show(ctx, |ui| {
            // Large (thousands of lines): only the lines in view are laid out.
            static LINES: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
            let lines = LINES.get_or_init(|| crate::LICENCES.lines().collect());
            let font = egui::FontId::monospace(11.0);
            let row_h = ui.fonts_mut(|f| f.row_height(&font));
            egui::ScrollArea::both().auto_shrink([false, false]).show_rows(ui, row_h, lines.len(), |ui, range| {
                for l in &lines[range] {
                    ui.label(RichText::new(*l).font(font.clone()));
                }
            });
        });
        self.licences_open = open;
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        let Some(draft) = &mut self.editing else { return };
        let mut open = true;
        // A folder field is applied when it is left (not at every key press: a rescan each time).
        let mut typing = false;
        egui::Window::new("Settings").open(&mut open).collapsible(false).resizable(false).default_pos(egui::pos2(24.0, 64.0)).show(ctx, |ui| {
            ui.set_max_width(560.0);
            let muted = Color32::from_gray(150);
            let red = Color32::from_rgb(255, 120, 110);
            let green = Color32::from_rgb(140, 220, 140);
            // Answers from the server first (they change what the sections show).
            if self.server_contact.is_none() && self.contact_rx.is_none() {
                let (tx, rx) = mpsc::channel();
                std::thread::spawn(move || {
                    let _ = tx.send(upload::server_info().unwrap_or_default());
                });
                self.contact_rx = Some(rx);
            }
            if let Some(c) = self.contact_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.server_contact = Some(c.contact);
                self.wg = (c.wg_login, c.wg_required);
                if c.wg_login && !draft.upload_key.is_empty() && self.code_rx.is_none() {
                    let (tx, rx) = mpsc::channel();
                    let key = draft.upload_key.clone();
                    std::thread::spawn(move || {
                        let _ = tx.send(upload::verified_names(&key).map(CodeOp::Verified));
                    });
                    self.code_rx = Some(rx);
                }
            }
            if let Some(r) = self.code_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
                self.code_rx = None;
                match r {
                    Ok(CodeOp::Created(code, expires)) => {
                        draft.codes.push((code, expires));
                        self.code_msg.clear();
                    }
                    Ok(CodeOp::Revoked(code)) => draft.codes.retain(|c| c.0 != code),
                    Ok(CodeOp::Done(msg)) => self.code_msg = msg,
                    Ok(CodeOp::DeletedAll(n)) => {
                        // A fresh start: a new key (saved with the other settings below).
                        draft.upload_key = upload::new_key();
                        draft.codes.clear();
                        self.my_battles = None;
                        self.verified = None;
                        self.code_msg = format!("Deleted {n} battles, your codes and player names from the server. This PC has a new upload key.");
                    }
                    Ok(CodeOp::Battles(list)) => {
                        self.code_msg.clear();
                        self.my_battles = Some(list);
                    }
                    Ok(CodeOp::BattleDeleted(id)) => {
                        if let Some(l) = &mut self.my_battles {
                            l.retain(|b| b.id != id);
                        }
                        self.code_msg = "Deleted from the server".into();
                    }
                    Ok(CodeOp::Verified(v)) => {
                        if !self.verified.as_ref().is_some_and(|old| old.len() >= v.len()) && self.code_msg.starts_with("Finish the sign-in") {
                            self.code_msg = "Signed in with Wargaming".into();
                        }
                        self.verified = Some(v);
                    }
                    Err(e) => self.code_msg = e,
                }
                // Codes are kept right away.
                self.cfg.codes = draft.codes.clone();
                self.cfg.save();
            }
            if self.code_rx.is_some() {
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            let busy = self.code_rx.is_some();

            // One card per topic.
            let card = |ui: &mut egui::Ui, title: &str, add: &mut dyn FnMut(&mut egui::Ui)| {
                // Plain sections in the window itself (same look as the window), divided by lines.
                egui::Frame::new().inner_margin(egui::Margin::symmetric(0, 4)).show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(RichText::new(title).strong().size(15.0));
                    ui.add_space(6.0);
                    add(ui);
                });
                ui.separator();
            };
            let hint = |ui: &mut egui::Ui, text: &str| {
                ui.add(egui::Label::new(RichText::new(text).small().color(muted)).wrap());
            };

            let max_h = ui.ctx().content_rect().height() * 0.8;
            egui::ScrollArea::vertical().max_height(max_h).auto_shrink([true, true]).show(ui, |ui| {
                // --- Game ---
                card(ui, "Game", &mut |ui| {
                    egui::Grid::new("settings_folders").num_columns(2).spacing([12.0, 8.0]).show(ui, |ui| {
                        ui.label("Game folder");
                        typing |= ui.add(egui::TextEdit::singleline(&mut draft.game_dir).desired_width(400.0)).has_focus();
                        ui.end_row();
                        ui.label("Replays folder");
                        typing |= ui.add(egui::TextEdit::singleline(&mut draft.replays_dir).desired_width(400.0)).has_focus();
                        ui.end_row();
                        ui.label("Finished replays").on_hover_text("Only if a tool moves the finished replays somewhere else; empty: the replays folder. The battle being played is always read from the replays folder.");
                        typing |= ui.add(egui::TextEdit::singleline(&mut draft.finished_replays_dir).hint_text("same as the replays folder").desired_width(400.0)).has_focus();
                        ui.end_row();
                        if !cfg!(windows) {
                            ui.label("Bottles bottle");
                            typing |= ui.add(egui::TextEdit::singleline(&mut draft.bottle).desired_width(400.0)).has_focus();
                            ui.end_row();
                        }
                    });
                    hint(ui, "Found automatically; change only if LiveReplay picked the wrong folder.");
                });

                // --- Wargaming account and uploads ---
                card(ui, "Account and uploads (wot.arne.my)", &mut |ui| {
                    if self.wg.0 {
                        ui.horizontal_wrapped(|ui| {
                            match self.verified.as_ref().filter(|v| !v.is_empty()) {
                                Some(v) => {
                                    ui.label(RichText::new(format!("\u{2714} Linked with Wargaming: {}", v.join(", "))).color(green));
                                }
                                None => {
                                    ui.label(RichText::new("Not linked with Wargaming").color(red));
                                }
                            }
                            // While a sign-in waits for the browser, the button starts a new one (the tab may
                            // have been closed); it is only blocked by other server requests.
                            let waiting = self.code_msg.starts_with("Finish the sign-in");
                            let label = if waiting {
                                "Open the sign-in page again"
                            } else if self.verified.as_ref().is_some_and(|v| !v.is_empty()) {
                                "Sign in again"
                            } else {
                                "Sign in with Wargaming"
                            };
                            if ui.add_enabled(!busy || waiting, egui::Button::new(label)).on_hover_text("Opens Wargaming's own login page in your browser; your password never reaches LiveReplay").clicked() {
                                let (tx, rx) = mpsc::channel();
                                let inner = wg_login_thread(ui.ctx().clone(), draft.upload_key.clone(), draft.game_dir.clone());
                                std::thread::spawn(move || {
                                    if let Ok(r) = inner.recv() {
                                        let _ = tx.send(r.map(CodeOp::Verified));
                                    }
                                });
                                self.code_rx = Some(rx);
                                self.code_msg = "Finish the sign-in in your browser...".into();
                            }
                        });
                        hint(ui, "Uploading needs your player name linked: then only you can upload or delete battles under your name.");
                        ui.add_space(6.0);
                    }
                    if ui.checkbox(&mut draft.upload_live, "Upload the battles I play").changed() && draft.upload_live && !draft.upload_consent {
                        draft.upload_live = false;
                        self.consent = Some(Vec::new());
                    }
                    ui.add_enabled(draft.upload_live, egui::Checkbox::new(&mut draft.upload_3d_during_battle, "Also upload the map's 3D data during the battle"))
                        .on_hover_text("Battles are always uploaded live. A map's 3D data (several MB, once per map) is uploaded after the battle unless this is on, so it doesn't use your connection while you play");
                    hint(ui, "Past replays: right-click one in the list > Upload.");
                    ui.add_space(2.0);
                    hint(ui, UPLOAD_NOTICE);
                });

                // --- Live viewing codes ---
                card(ui, "Live viewing codes", &mut |ui| {
                    hint(ui, "Give someone a code so they can watch your battles live on the website.");
                    ui.add_space(4.0);
                    ui.horizontal(|ui| {
                        egui::ComboBox::from_id_salt("code_days")
                            .selected_text(match self.code_days { 1 => "1 day", 7 => "1 week", _ => "1 month" })
                            .width(90.0)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut self.code_days, 1, "1 day");
                                ui.selectable_value(&mut self.code_days, 7, "1 week");
                                ui.selectable_value(&mut self.code_days, 31, "1 month");
                            });
                        if ui.add_enabled(!busy, egui::Button::new("New code")).clicked() {
                            let (tx, rx) = mpsc::channel();
                            let (key, days) = (draft.upload_key.clone(), self.code_days);
                            std::thread::spawn(move || {
                                let _ = tx.send(upload::create_code(&key, days).map(|c| CodeOp::Created(c.code, c.expires)));
                            });
                            self.code_rx = Some(rx);
                        }
                    });
                    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
                    draft.codes.retain(|c| c.1 > now);
                    if !draft.codes.is_empty() {
                        ui.add_space(4.0);
                        egui::Grid::new("codes_grid").num_columns(4).spacing([12.0, 4.0]).show(ui, |ui| {
                            for (code, expires) in draft.codes.clone() {
                                let pretty = format!("{}-{}", &code[..code.len() / 2], &code[code.len() / 2..]);
                                ui.label(RichText::new(&pretty).monospace().strong());
                                let left = expires.saturating_sub(now);
                                ui.label(RichText::new(if left > 86400 { format!("{} days left", left / 86400) } else { format!("{} h left", left / 3600) }).color(muted));
                                if ui.small_button("Copy").clicked() {
                                    ui.ctx().copy_text(pretty.clone());
                                }
                                if ui.add_enabled(!busy, egui::Button::new("Revoke").small()).clicked() {
                                    let (tx, rx) = mpsc::channel();
                                    let key = draft.upload_key.clone();
                                    std::thread::spawn(move || {
                                        let _ = tx.send(upload::revoke_code(&key, &code).map(|_| CodeOp::Revoked(code)));
                                    });
                                    self.code_rx = Some(rx);
                                }
                                ui.end_row();
                            }
                        });
                    }
                });

                // --- My data on the server ---
                card(ui, "My data on the server", &mut |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let label = if self.my_battles.is_some() { "Refresh my battles" } else { "Show my battles" };
                        if ui.add_enabled(!busy, egui::Button::new(label)).on_hover_text("The battles on the server under your linked player name").clicked() {
                            let (tx, rx) = mpsc::channel();
                            let key = draft.upload_key.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(upload::my_battles(&key).map(CodeOp::Battles));
                            });
                            self.code_rx = Some(rx);
                        }
                        if self.my_battles.is_some() && ui.button("Hide").clicked() {
                            self.my_battles = None;
                        }
                        if ui.add_enabled(!busy, egui::Button::new("Download my data")).on_hover_text("Everything the server keeps about you, as a JSON file in your Downloads folder").clicked() {
                            let (tx, rx) = mpsc::channel();
                            let key = draft.upload_key.clone();
                            std::thread::spawn(move || {
                                let r = upload::my_data(&key).and_then(|json| {
                                    let dir = directories::UserDirs::new().and_then(|u| u.download_dir().map(PathBuf::from)).or_else(crate::dirs::config_dir).ok_or("no folder to save to")?;
                                    let p = dir.join("livereplay-my-server-data.json");
                                    std::fs::write(&p, json).map_err(|e| e.to_string())?;
                                    Ok(CodeOp::Done(format!("Saved to {}", p.display())))
                                });
                                let _ = tx.send(r);
                            });
                            self.code_rx = Some(rx);
                        }
                    });
                    if let Some(list) = &self.my_battles {
                        ui.add_space(4.0);
                        if list.is_empty() {
                            ui.label(RichText::new("No battles on the server.").color(muted));
                        } else {
                            let names = self.verified.as_ref().filter(|v| !v.is_empty()).map(|v| format!(" ({})", v.join(", "))).unwrap_or_default();
                            ui.label(RichText::new(format!("{} battles on the server{names}", list.len())).strong());
                        }
                        let mut delete = None;
                        egui::ScrollArea::vertical().id_salt("my_battles").max_height(180.0).show(ui, |ui| {
                            egui::Grid::new("my_battles_grid").num_columns(3).spacing([10.0, 3.0]).striped(true).show(ui, |ui| {
                                for b in list {
                                    if ui.add_enabled(!busy, egui::Button::new(RichText::new("Delete").color(red)).small()).clicked() {
                                        delete = Some(b.id.clone());
                                    }
                                    ui.hyperlink_to(format!("{}  {}", b.date, b.map_display), upload::battle_link(&b.id));
                                    ui.label(RichText::new(format!("{}{}", b.tank, if b.live { " (live)" } else { "" })).color(muted));
                                    ui.end_row();
                                }
                            });
                        });
                        if let Some(id) = delete {
                            let (tx, rx) = mpsc::channel();
                            let key = draft.upload_key.clone();
                            std::thread::spawn(move || {
                                let _ = tx.send(upload::delete_battle(&key, &id).map(|_| CodeOp::BattleDeleted(id)));
                            });
                            self.code_rx = Some(rx);
                        }
                    }
                    ui.add_space(8.0);
                    ui.horizontal_wrapped(|ui| {
                        let label = if self.confirm_delete { "Click again to delete ALL your uploads" } else { "Delete all my data on the server" };
                        if ui.add_enabled(!busy, egui::Button::new(RichText::new(label).color(red))).clicked() {
                            if self.confirm_delete {
                                self.confirm_delete = false;
                                let (tx, rx) = mpsc::channel();
                                let key = draft.upload_key.clone();
                                std::thread::spawn(move || {
                                    let _ = tx.send(upload::delete_my_data(&key).map(CodeOp::DeletedAll));
                                });
                                self.code_rx = Some(rx);
                            } else {
                                self.confirm_delete = true;
                            }
                        }
                    });
                    let contact = self.server_contact.clone().filter(|c| !c.is_empty()).unwrap_or_else(|| "the server operator (see the privacy policy)".into());
                    hint(ui, &format!("Deleting everything also gives this PC a new upload key. Questions or removal requests: {contact}."));
                });

                // --- App ---
                card(ui, "App", &mut |ui| {
                    if desktop::tray_supported() {
                        let r = ui.checkbox(&mut draft.autostart, "Start with the computer (in the tray)");
                        if cfg!(windows) {
                            r.on_hover_text("Note: LiveReplay is not code-signed yet, and Windows Defender may take a program that adds itself to the start-up apps for malware and block it");
                        }
                        ui.checkbox(&mut draft.close_to_tray, "Closing the window keeps LiveReplay in the tray").on_hover_text(desktop::TRAY_HINT);
                    }
                    ui.checkbox(&mut draft.update_notify, "Tell me about new versions");
                    if Updater::can_install() {
                        ui.add_enabled(draft.update_notify, egui::Checkbox::new(&mut draft.auto_update, "Install new versions automatically"))
                            .on_hover_text("Downloaded from the LiveReplay releases on GitHub and used from the next start");
                    }
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(RichText::new(format!("Version {}", env!("CARGO_PKG_VERSION"))).color(muted));
                        let state = self.updater.state();
                        let checking = matches!(state, update::State::Checking | update::State::Downloading(_));
                        if ui.add_enabled(!checking, egui::Button::new("Check for updates")).clicked() {
                            self.update_dismissed = None;
                            self.updater.check_now();
                        }
                        match &state {
                            update::State::Checking => {
                                ui.spinner();
                            }
                            update::State::UpToDate => {
                                ui.label(RichText::new("Newest version").color(green));
                            }
                            update::State::Available(v, page) => {
                                if Updater::can_install() {
                                    if ui.button(format!("Update to {v} and restart")).on_hover_text(UPDATE_HINT).clicked() {
                                        self.updater.update_and_restart();
                                    }
                                } else {
                                    ui.hyperlink_to(format!("Download {v}"), page);
                                }
                            }
                            update::State::Downloading(v) => {
                                ui.spinner();
                                ui.label(format!("Downloading {v}..."));
                            }
                            update::State::Ready(v) => {
                                if ui.button(format!("Restart into {v}")).clicked() {
                                    update::restart(false);
                                }
                            }
                            update::State::Failed(msg) => {
                                ui.label(RichText::new(msg).color(red));
                            }
                            update::State::Idle => {}
                        }
                        if checking {
                            ui.ctx().request_repaint_after(std::time::Duration::from_millis(250));
                        }
                    });
                    ui.add_space(4.0);
                    egui::CollapsingHeader::new("Where LiveReplay keeps its files").id_salt("file_locations").show(ui, |ui| {
                        egui::Grid::new("file_locations_grid").num_columns(2).spacing([8.0, 4.0]).show(ui, |ui| {
                            for (what, path) in crate::dirs::locations() {
                                let exists = path.exists();
                                if ui.add_enabled(exists, egui::Button::new("Open").small()).on_hover_text("Show in the file manager").clicked() {
                                    crate::dirs::reveal(&path);
                                }
                                ui.vertical(|ui| {
                                    ui.label(RichText::new(what).color(Color32::from_gray(190)));
                                    let p = path.display().to_string();
                                    ui.label(RichText::new(if exists { p } else { format!("{p} (not created yet)") }).monospace().small().color(muted));
                                });
                                ui.end_row();
                            }
                        });
                        hint(ui, "Replays are only read from the game's replays folder; nothing is written there.");
                    });
                    ui.horizontal(|ui| {
                        ui.hyperlink_to("Privacy policy", upload::privacy_url());
                        ui.label(RichText::new("·").color(muted));
                        if ui.link("Open-source licences").on_hover_text("The licences of the libraries LiveReplay is built with (included in the app)").clicked() {
                            self.licences_open = true;
                        }
                    });
                });
            });

            // Status of the last action, and how saving works.
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if busy {
                    ui.spinner();
                }
                if !self.code_msg.is_empty() {
                    ui.label(RichText::new(&self.code_msg).color(Color32::from_gray(200)));
                } else {
                    ui.label(RichText::new("Changes are saved right away.").small().color(muted));
                }
            });
        });
        // Every change takes effect and is saved at once (also when the window is closed while
        // a folder field is still being edited).
        let changed = self.editing.as_ref().is_some_and(|d| *d != self.cfg);
        if changed && (!typing || !open) {
            let new = self.editing.clone().unwrap_or_default();
            self.apply_settings(new);
        }
        if !open {
            self.editing = None;
        }
    }

    /// Take over changed settings: start-up entry, updates, uploader, saved file; the replay
    /// list is read again when a folder changed.
    fn apply_settings(&mut self, new: Config) {
        let before = std::mem::replace(&mut self.cfg, new);
        if self.cfg.autostart != before.autostart {
            if let Err(e) = desktop::set_autostart(self.cfg.autostart) {
                self.status = e;
                self.cfg.autostart = before.autostart;
                if let Some(d) = &mut self.editing {
                    d.autostart = before.autostart;
                }
            }
        }
        self.updater.set_options(self.cfg.update_notify, self.cfg.auto_update && Updater::can_install());
        self.cfg.save();
        self.uploader.set_config(self.cfg.clone());
        if self.cfg.replays_dir != before.replays_dir || self.cfg.game_dir != before.game_dir || self.cfg.finished_replays_dir != before.finished_replays_dir {
            self.rescan();
        }
    }
}

/// First-start Wargaming sign-in (before the upload question).
enum Gate {
    Off,
    /// Asking the server whether it has the sign-in and whether this PC is signed in already
    /// (true: nothing to do).
    Checking(mpsc::Receiver<Result<bool, String>>),
    /// Waiting for the sign-in (error of the last try, if any).
    NeedLogin(String),
    Waiting(mpsc::Receiver<Result<Vec<String>, String>>),
    Offline(String),
    Done,
}

impl Gate {
    fn start(key: String) -> Gate {
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let r = upload::server_info().and_then(|i| if !i.wg_login { Ok(true) } else { upload::verified_names(&key).map(|v| !v.is_empty()) });
            let _ = tx.send(r);
        });
        Gate::Checking(rx)
    }
}

/// Sign in with Wargaming: open Wargaming's login page for this PC's key and wait (up to 15
/// minutes) for the browser to come back to this PC; the proven names arrive on the receiver.
fn wg_login_thread(ctx: egui::Context, key: String, game_dir: String) -> mpsc::Receiver<Result<Vec<String>, String>> {
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let realm = crate::gamedata::find_game_dir(&game_dir).map(crate::gamedata::GameData::new).map(|g| g.realm()).unwrap_or_else(|| "EU".into());
        let r = (|| {
            // The result comes back to this PC only: Wargaming sends the browser to the server,
            // which sends it on to this local port with a one-time code; the app then collects
            // the result with its own key. (A sign-in link someone else started can't give
            // their PC your name: the code never reaches them.)
            let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
            let port = listener.local_addr().map_err(|e| e.to_string())?.port();
            listener.set_nonblocking(true).map_err(|e| e.to_string())?;
            let url = upload::wg_login(&key, &realm, port)?;
            ctx.open_url(egui::OpenUrl::new_tab(url));
            let started = std::time::Instant::now();
            while started.elapsed() < std::time::Duration::from_secs(15 * 60) {
                match listener.accept() {
                    Ok((mut s, _)) => {
                        if let Some(code) = signin_code(&mut s) {
                            let r = upload::wg_finish(&key, &code);
                            let (title, text) = match &r {
                                Ok(_) => ("Signed in", "Your player name is linked. You can close this tab and go back to LiveReplay."),
                                Err(_) => ("Sign-in failed", "Go back to LiveReplay and try again."),
                            };
                            let body = format!("<!doctype html><meta charset=utf-8><title>LiveReplay</title><body style=\"background:#14181f;color:#ddd;font:16px system-ui,sans-serif;margin:15vh 16px;text-align:center\"><h2>{title}</h2><p>{text}</p>");
                            use std::io::Write;
                            let _ = write!(s, "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}", body.len());
                            return r;
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => std::thread::sleep(std::time::Duration::from_millis(200)),
                    Err(e) => return Err(e.to_string()),
                }
            }
            Err("The Wargaming sign-in was not finished. Try again.".to_string())
        })();
        let _ = tx.send(r);
        ctx.request_repaint();
    });
    rx
}

/// The `code` from the browser's request to the local sign-in port (`GET /livereplay-signin?code=..`).
fn signin_code(s: &mut std::net::TcpStream) -> Option<String> {
    use std::io::Read;
    let _ = s.set_nonblocking(false);
    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(5)));
    let mut buf = [0u8; 2048];
    let n = s.read(&mut buf).ok()?;
    let req = std::str::from_utf8(&buf[..n]).ok()?;
    let path = req.strip_prefix("GET ")?.split(' ').next()?;
    let q = path.strip_prefix("/livereplay-signin?")?;
    let code = q.split('&').find_map(|kv| kv.strip_prefix("code="))?;
    (!code.is_empty() && code.len() <= 64 && code.chars().all(|c| c.is_ascii_alphanumeric())).then(|| code.to_string())
}

/// What "Update and restart" does.
const UPDATE_HINT: &str = "Downloads the new version from the LiveReplay releases on GitHub, checks it and restarts \
LiveReplay with it (a battle being uploaded live continues after the restart)";

impl App {
    /// Update notice above everything (list and viewer); the tray tooltip says it too.
    fn update_notice(&mut self, ui: &mut egui::Ui) {
        let ctx = &ui.ctx().clone();
        let state = self.updater.state();
        // "Update and restart" pressed and the new version is in place.
        if matches!(state, update::State::Ready(_)) && self.updater.restart_when_ready.load(std::sync::atomic::Ordering::Relaxed) {
            update::restart(desktop::hidden());
        }
        if self.tray_state.as_ref() != Some(&state) {
            desktop::set_tooltip(&match &state {
                update::State::Available(v, _) => format!("LiveReplay: version {v} is available"),
                update::State::Ready(v) => format!("LiveReplay: version {v} installed, used from the next start"),
                _ => "LiveReplay".to_string(),
            });
            self.tray_state = Some(state.clone());
        }
        if matches!(state, update::State::Idle | update::State::Checking | update::State::UpToDate) || self.update_dismissed.as_ref() == Some(&state) {
            return;
        }
        let blue = Color32::from_rgb(90, 160, 255);
        egui::Panel::top("update_notice").show(ui, |ui| {
            ui.horizontal(|ui| {
                match &state {
                    update::State::Available(v, page) => {
                        ui.label(RichText::new(format!("LiveReplay {v} is available.")).color(blue).strong());
                        if Updater::can_install() && ui.button("Update and restart").on_hover_text(UPDATE_HINT).clicked() {
                            self.updater.update_and_restart();
                        }
                        ui.hyperlink_to("What is new", page);
                    }
                    update::State::Downloading(v) => {
                        ui.spinner();
                        ui.label(format!("Downloading LiveReplay {v}..."));
                    }
                    update::State::Checking | update::State::UpToDate => {}
                    update::State::Ready(v) => {
                        ui.label(RichText::new(format!("LiveReplay {v} is installed.")).color(blue).strong());
                        if ui.button("Restart now").clicked() {
                            update::restart(false);
                        }
                        ui.label(RichText::new("(or it is used from the next start)").color(Color32::from_gray(150)));
                    }
                    update::State::Failed(msg) => {
                        ui.label(RichText::new(msg).color(Color32::from_rgb(255, 120, 110)));
                        ui.hyperlink_to("Download page", "https://github.com/Windows200000/LiveReplay/releases/latest");
                    }
                    update::State::Idle => {}
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("\u{d7}").on_hover_text("Hide this notice").clicked() {
                        self.update_dismissed = Some(state.clone());
                    }
                });
            });
        });
        if matches!(state, update::State::Downloading(_)) {
            ctx.request_repaint_after(std::time::Duration::from_millis(250));
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &ui.ctx().clone();
        // Close button: into the tray (unless turned off in Settings).
        if ctx.input(|i| i.viewport().close_requested()) && self.cfg.close_to_tray && desktop::tray_available() {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide_next = true;
        }
        if self.tray_in_frames > 0 {
            self.tray_in_frames -= 1;
            self.hide_next = self.tray_in_frames == 0;
            if !self.hide_next {
                ctx.request_repaint();
                return;
            }
        }
        if self.hide_next {
            self.hide_next = false;
            desktop::hide(ctx);
            return;
        }
        if desktop::hidden() {
            // Nothing is drawn and no redraw is asked for: the window costs nothing until shown.
            return;
        }
        self.update_notice(ui);
        if self.first_frame {
            self.first_frame = false;
            crate::viewer::theme::apply(ctx);
            crate::viewer::player::apply_ui_scale(ctx, self.ui_scale);
            self.entries = library::cached();
            self.sort_entries();
            self.rescan();
        }

        // A .wotreplay dropped anywhere opens in the viewer.
        if let Some(path) = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_path_buf()).find(|p| p.extension().is_some_and(|e| e == "wotreplay"))) {
            self.open_viewer(path);
        }

        // The open replay's web link, once the server lookup answers.
        if let Some(link) = self.share_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            if let Some(v) = &mut self.viewer {
                v.share_base = Some(link);
            }
            self.share_rx = None;
        }
        if self.share_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(300));
        }
        if let Some(viewer) = &mut self.viewer {
            let mut back = ctx.input(|i| i.key_pressed(egui::Key::Escape));
            egui::Panel::top("viewer_nav").show(ui, |ui| {
                ui.horizontal(|ui| {
                    back |= ui.button("\u{2B05} Replays").clicked();
                    ui.label(&viewer.title);
                    viewer.nav_note(ui);
                });
            });
            viewer.ui(ui);
            // "Upload battle" in the viewer: like right-click > Upload in the list; the link
            // appears once the server has it.
            let now = ctx.input(|i| i.time);
            if std::mem::take(&mut viewer.upload_request) {
                if let Some(p) = &self.viewer_file {
                    if self.cfg.upload_consent {
                        self.uploader.upload(vec![p.clone()]);
                    } else {
                        self.consent = Some(vec![p.clone()]);
                    }
                    viewer.uploading = true;
                    self.viewer_upload_at = now;
                }
            }
            if viewer.uploading {
                let name = self.viewer_file.as_ref().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_default();
                if let Some(id) = upload::uploaded().get(&name) {
                    viewer.share_base = Some(upload::battle_link(id));
                    viewer.uploading = false;
                } else if (self.consent.is_none() && !self.cfg.upload_consent) || (self.consent.is_none() && now - self.viewer_upload_at > 3.0 && self.uploader.status.lock().unwrap().queued == 0) {
                    // Declined, or the upload failed (the reason is in the list's status line).
                    viewer.uploading = false;
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(700));
            }
            if self.engine.is_none() {
                self.engine = viewer.engine.clone();
            }
            if back {
                self.viewer = None;
                // The viewer may have changed the UI scale.
                self.ui_scale = crate::viewer::settings::ViewerSettings::load().ui_scale;
            }
            self.consent_window(ctx);
            return;
        }

        // Ctrl + wheel / Ctrl +/- on the replay list too.
        if crate::viewer::player::ui_scale_input(ctx, &mut self.ui_scale) {
            let mut vs = crate::viewer::settings::ViewerSettings::load();
            vs.ui_scale = self.ui_scale;
            vs.save();
        }
        crate::viewer::player::apply_ui_scale(ctx, self.ui_scale);
        if let Some(v) = self.list_icons_rx.as_ref().and_then(|rx| rx.try_recv().ok()) {
            for (ic, img) in v {
                self.list_icons.insert(ic, crate::viewer::theme::icon_texture_crisp(ctx, ic, img));
            }
            self.list_icons_rx = None;
        }
        self.library_page(ui);
        self.settings_window(ctx);
        self.licences_window(ctx);
        self.replays_question(ctx);
        self.gate_window(ctx);
        self.consent_window(ctx);
        self.delete_window(ctx);
        self.analysis_window(ctx);
    }
}
