//! Win-rate analysis, shared by the desktop app and the website (after the user's own
//! wot-replay-winrate-analyzer): for the battles a chosen player was in, the win rate of every
//! tank their team played, of their own tanks, with each teammate, against each enemy tank and
//! per map, each with a 95% confidence range (few battles = wide range).
//!
//! Defaults: the last 2 weeks, Skirmish battles. The desktop works on the battles its list shows
//! (the list's filters apply too); the website asks the server (`GET /api/analysis`).

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use egui::{Color32, RichText};
use livereplay_api::AnalysisBattle;

use crate::viewer::battle_table::{self, day_of, DatePicker, Day};
use crate::viewer::theme;

/// Periods offered (days; 0 = all).
pub const PERIODS: [(u32, &str); 6] = [(7, "Last week"), (14, "Last 2 weeks"), (30, "Last month"), (91, "Last 3 months"), (365, "Last year"), (0, "All time")];
/// `days` value of a period picked in the calendar.
pub const CUSTOM: u32 = u32::MAX;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Tab {
    Tanks,
    Own,
    Mates,
    Enemies,
    Maps,
}

const TABS: [(Tab, &str, &str); 5] = [
    (Tab::Tanks, "Team tanks", "Every tank on the player's team (the player's own included): how often the team won with it"),
    (Tab::Own, "Own tanks", "The tanks the player drove"),
    (Tab::Mates, "Teammates", "The win rate with each teammate"),
    (Tab::Enemies, "Enemy tanks", "The player's win rate against each enemy tank"),
    (Tab::Maps, "Maps", "The win rate on each map"),
];

/// One line of a result table.
#[derive(Clone, Default)]
pub struct Row {
    pub name: String,
    /// Battles with it (each battle once, also when it was there several times).
    pub battles: u32,
    pub wins: u32,
    pub draws: u32,
    /// How many there were in all those battles (tanks: e.g. 3 of the same tank in one team).
    pub count: u32,
}

impl Row {
    pub fn losses(&self) -> u32 {
        self.battles - self.wins - self.draws
    }
    /// Win rate in percent.
    pub fn rate(&self) -> f64 {
        if self.battles == 0 {
            0.0
        } else {
            self.wins as f64 * 100.0 / self.battles as f64
        }
    }
    /// 95% confidence range of the true win rate (Wilson score interval), in percent.
    pub fn range(&self) -> (f64, f64) {
        let n = self.battles as f64;
        if n == 0.0 {
            return (0.0, 100.0);
        }
        let (z, p) = (1.96f64, self.wins as f64 / n);
        let d = 1.0 + z * z / n;
        let c = (p + z * z / (2.0 * n)) / d;
        let h = z * ((p * (1.0 - p) / n + z * z / (4.0 * n * n)).sqrt()) / d;
        (((c - h) * 100.0).max(0.0), ((c + h) * 100.0).min(100.0))
    }
}

/// The analysis of one player's battles.
#[derive(Clone, Default)]
pub struct Report {
    /// Battles counted (the player was in them, with a known result), and of those the total.
    pub total: Row,
    /// Battles left out: no result, or no team list (uploaded before team lists were kept).
    pub no_result: usize,
    pub no_roster: usize,
    pub tanks: Vec<Row>,
    pub own: Vec<Row>,
    pub mates: Vec<Row>,
    pub enemies: Vec<Row>,
    pub maps: Vec<Row>,
}

/// Days since 1970-01-01 of a calendar day.
pub fn day_number((y, m, d): Day) -> i64 {
    let (y, m) = (if m <= 2 { y - 1 } else { y } as i64, m as i64);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Whether a battle passes the player-independent filters: period (a calendar range, else the
/// last `days` days counted back from `today`; no `today` = no period filter) and mode (the mode
/// text contains it, any case; "" = all).
pub fn passes(b: &AnalysisBattle, days: u32, range: Option<(Day, Day)>, mode: &str, today: Option<Day>) -> bool {
    if !mode.is_empty() && !b.mode.to_lowercase().contains(&mode.to_lowercase()) {
        return false;
    }
    if let Some((a, z)) = range {
        return day_of(&b.date).is_some_and(|d| d >= a && d <= z);
    }
    match (today, days) {
        (_, CUSTOM) => true,
        (Some(t), d) if d > 0 => day_of(&b.date).is_some_and(|bd| day_number(t) - day_number(bd) < d as i64),
        _ => true,
    }
}

pub fn compute(battles: &[AnalysisBattle], player: &str, days: u32, range: Option<(Day, Day)>, mode: &str, today: Option<Day>) -> Report {
    let mut r = Report::default();
    let mut tables: [HashMap<String, Row>; 5] = Default::default();
    let player = player.trim();
    for b in battles.iter().filter(|b| passes(b, days, range, mode, today)) {
        if b.roster.is_empty() {
            r.no_roster += 1;
            continue;
        }
        let Some(me) = b.roster.iter().find(|p| p.name.eq_ignore_ascii_case(player)) else { continue };
        let Some(winner) = b.winner else {
            r.no_result += 1;
            continue;
        };
        let (win, draw) = (winner == me.team, winner == 0);
        let mut add = |t: usize, name: &str, n: u32| {
            let row = tables[t].entry(name.to_string()).or_insert_with(|| Row { name: name.to_string(), ..Default::default() });
            row.battles += 1;
            row.count += n;
            row.wins += u32::from(win);
            row.draws += u32::from(draw);
        };
        let counts = |team_pred: &dyn Fn(u8) -> bool| {
            let mut m: HashMap<&str, u32> = HashMap::new();
            for p in b.roster.iter().filter(|p| team_pred(p.team)) {
                *m.entry(p.tank.as_str()).or_default() += 1;
            }
            m
        };
        let ours = counts(&|t| t == me.team);
        let theirs = counts(&|t| t != me.team);
        for (tank, n) in ours {
            add(0, tank, n);
        }
        add(1, &me.tank, 1);
        let mut mates = HashSet::new();
        for p in b.roster.iter().filter(|p| p.team == me.team && !p.name.eq_ignore_ascii_case(player)) {
            if mates.insert(p.name.as_str()) {
                add(2, &p.name, 1);
            }
        }
        for (tank, n) in theirs {
            add(3, tank, n);
        }
        add(4, &b.map, 1);
        r.total.battles += 1;
        r.total.wins += u32::from(win);
        r.total.draws += u32::from(draw);
    }
    let [tanks, own, mates, enemies, maps] = tables.map(|t| {
        let mut v: Vec<Row> = t.into_values().collect();
        v.sort_by(|a, b| b.battles.cmp(&a.battles).then_with(|| a.name.cmp(&b.name)));
        v
    });
    (r.tanks, r.own, r.mates, r.enemies, r.maps) = (tanks, own, mates, enemies, maps);
    r
}

/// Players seen most often in these battles (suggestions for the player field), most first.
pub fn frequent_players(battles: &[AnalysisBattle], n: usize) -> Vec<String> {
    let mut m: HashMap<&str, usize> = HashMap::new();
    for b in battles {
        for p in &b.roster {
            *m.entry(p.name.as_str()).or_default() += 1;
        }
    }
    let mut v: Vec<(&str, usize)> = m.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
    v.into_iter().take(n).map(|(s, _)| s.to_string()).collect()
}

/// Colour of a win rate, like the usual player-statistics colours.
pub fn rate_color(rate: f64) -> Color32 {
    match rate {
        r if r < 46.0 => Color32::from_rgb(235, 95, 85),
        r if r < 49.0 => Color32::from_rgb(240, 160, 70),
        r if r < 52.0 => Color32::from_rgb(230, 215, 90),
        r if r < 57.0 => Color32::from_rgb(120, 205, 95),
        r if r < 64.0 => Color32::from_rgb(90, 170, 240),
        _ => Color32::from_rgb(190, 120, 240),
    }
}

/// The analysis window's state (kept while the app runs).
pub struct Analysis {
    pub open: bool,
    pub player: String,
    /// Last N days (0 = all).
    pub days: u32,
    /// Only battles whose mode contains this ("" = all modes).
    pub mode: String,
    /// The calendar for a picked period (`days` = [`CUSTOM`]).
    pub cal: DatePicker,
    tab: Tab,
    /// Sorted column and descending.
    sort: (usize, bool),
    /// Rows with fewer battles are hidden.
    min_battles: u32,
    /// Column filters of each tab (like the replay list's).
    filters: [ColFilters; 5],
    /// A filter menu was just opened: its search field takes the keyboard.
    focus_search: bool,
    cache: Option<(u64, Report)>,
}

/// One tab's column filters: names allowed (None = all) and a range per number column.
#[derive(Default, Clone)]
struct ColFilters {
    names: Option<BTreeSet<String>>,
    search: String,
    ranges: [Option<(i64, i64)>; NCOL],
}

impl ColFilters {
    fn any(&self) -> bool {
        self.names.is_some() || self.ranges.iter().any(Option::is_some)
    }
    fn is_filtered(&self, c: usize) -> bool {
        if c == 0 {
            self.names.is_some()
        } else {
            self.ranges[c].is_some()
        }
    }
    fn clear(&mut self, c: usize) {
        if c == 0 {
            self.names = None;
        } else {
            self.ranges[c] = None;
        }
    }
    fn passes(&self, r: &Row) -> bool {
        if self.names.as_ref().is_some_and(|n| !n.contains(&r.name)) {
            return false;
        }
        (1..NCOL).all(|c| self.ranges[c].is_none_or(|(lo, hi)| (lo..=hi).contains(&col_value(r, c))))
    }
}

/// Columns: name, battles, wins, win rate, 95% range, per battle.
const NCOL: usize = 6;
/// Decimals a number column's filter shows (its values are whole numbers scaled by them).
const DECIMALS: [usize; NCOL] = [0, 0, 0, 1, 0, 2];

/// A number column's value as the filter sees it (win rate in tenths of a percent, the range by
/// its lower end in percent, per battle in hundredths).
fn col_value(r: &Row, c: usize) -> i64 {
    match c {
        1 => r.battles as i64,
        2 => r.wins as i64,
        3 => (r.rate() * 10.0).round() as i64,
        4 => r.range().0.floor() as i64,
        5 => (r.count as f64 * 100.0 / r.battles.max(1) as f64).round() as i64,
        _ => 0,
    }
}

/// A cell's text (also what "Filter by" and "Copy as text" show).
fn col_text(r: &Row, c: usize) -> String {
    match c {
        0 => r.name.clone(),
        1 => r.battles.to_string(),
        2 => r.wins.to_string(),
        3 => format!("{:.1}%", r.rate()),
        4 => {
            let (lo, hi) = r.range();
            format!("{lo:.0}-{hi:.0}%")
        }
        _ => format!("{:.2}", r.count as f64 / r.battles.max(1) as f64),
    }
}

impl Default for Analysis {
    fn default() -> Self {
        Self {
            open: false,
            player: String::new(),
            days: 14,
            mode: "Skirmish".into(),
            cal: DatePicker::default(),
            tab: Tab::Tanks,
            sort: (1, true),
            min_battles: 1,
            filters: Default::default(),
            focus_search: false,
            cache: None,
        }
    }
}

/// What changed in the window (the website then asks the server again).
#[derive(Default)]
pub struct Changed {
    pub player: bool,
    pub days: bool,
}

impl Analysis {
    /// The calendar range, when the period was picked there.
    pub fn range(&self) -> Option<(Day, Day)> {
        if self.days == CUSTOM {
            self.cal.dates
        } else {
            None
        }
    }

    /// Days to ask the server for (it counts back from today): enough to cover the period.
    pub fn server_days(&self, today: Day) -> u32 {
        match (self.days, self.range()) {
            (CUSTOM, Some((a, _))) => (day_number(today) - day_number(a) + 1).max(1) as u32,
            (CUSTOM, None) => 0,
            (d, _) => d,
        }
    }

    fn report(&mut self, battles: &[AnalysisBattle], today: Option<Day>) -> &Report {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        let range = self.range();
        (battles.len(), battles.first().map(|b| &b.date), battles.last().map(|b| &b.date), &self.player, self.days, range, &self.mode, today).hash(&mut h);
        let key = h.finish();
        if self.cache.as_ref().map(|c| c.0) != Some(key) {
            self.cache = Some((key, compute(battles, &self.player, self.days, range, &self.mode, today)));
        }
        &self.cache.as_ref().unwrap().1
    }

    /// The window. `battles`: what to analyse; `today`: for the period filter (None = the caller
    /// already chose the period, e.g. the server did); `note`: where the battles come from; `busy`:
    /// still loading. Returns what the user changed.
    pub fn window(&mut self, ctx: &egui::Context, battles: &[AnalysisBattle], today: Option<Day>, note: &str, busy: bool) -> Changed {
        let mut changed = Changed::default();
        if !self.open {
            return changed;
        }
        if self.player.trim().is_empty() {
            if let Some(p) = frequent_players(battles, 1).pop() {
                self.player = p;
            }
        }
        let mut open = self.open;
        let narrow = ctx.content_rect().width() < 700.0;
        egui::Window::new("Win rate analysis")
            .open(&mut open)
            .default_size([if narrow { ctx.content_rect().width() - 16.0 } else { 760.0 }, 560.0])
            .resizable(true)
            .collapsible(false)
            .show(ctx, |ui| self.contents(ui, battles, today, note, busy, &mut changed));
        self.open = open;
        changed
    }

    fn contents(&mut self, ui: &mut egui::Ui, battles: &[AnalysisBattle], today: Option<Day>, note: &str, busy: bool, changed: &mut Changed) {
        ui.horizontal_wrapped(|ui| {
            ui.label("Player");
            let r = ui.add(egui::TextEdit::singleline(&mut self.player).desired_width(150.0));
            if r.lost_focus() {
                changed.player = true;
            }
            ui.menu_button("\u{2B07}", |ui| {
                ui.label(RichText::new("Seen most often").small().color(theme::MUTED));
                for p in frequent_players(battles, 12) {
                    if ui.button(&p).clicked() {
                        self.player = p;
                        changed.player = true;
                        ui.close();
                    }
                }
            })
            .response
            .on_hover_text("Players seen most often in these battles");
            ui.add_space(8.0);
            let period = match self.range() {
                Some((a, b)) if a == b => format!("{:02}.{:02}.{}", a.2, a.1, a.0),
                Some((a, b)) => format!("{:02}.{:02}.{} – {:02}.{:02}.{}", a.2, a.1, a.0, b.2, b.1, b.0),
                None => PERIODS.iter().find(|p| p.0 == self.days).map(|p| p.1).unwrap_or("Pick days").to_string(),
            };
            egui::ComboBox::from_id_salt("analysis_period").selected_text(period).show_ui(ui, |ui| {
                for (d, name) in PERIODS {
                    if ui.selectable_value(&mut self.days, d, name).changed() {
                        changed.days = true;
                    }
                }
            });
            // The same calendar as the replay list's date filter: click a day or drag across days.
            let cal_btn = ui.add(egui::Button::new("Calendar").selected(self.days == CUSTOM)).on_hover_text("Pick the days in a calendar");
            egui::Popup::from_toggle_button_response(&cal_btn)
                .id(ui.scope_id().with("analysis_calendar"))
                .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                .show(|ui| {
                    ui.set_max_width(7.0 * 30.0);
                    let days: BTreeSet<Day> = battles.iter().filter_map(|b| day_of(&b.date)).collect();
                    let before = self.cal.dates;
                    self.cal.show(ui, &days);
                    if self.cal.dates != before && self.cal.dates.is_some() {
                        self.days = CUSTOM;
                        changed.days = true;
                    }
                });
            let mut modes: Vec<String> = battles.iter().map(|b| b.mode.split(" \u{b7} ").next().unwrap_or(&b.mode).to_string()).collect::<HashSet<_>>().into_iter().collect();
            modes.sort();
            if !self.mode.is_empty() && !modes.contains(&self.mode) {
                modes.insert(0, self.mode.clone());
            }
            let shown = if self.mode.is_empty() { "All modes".to_string() } else { self.mode.clone() };
            egui::ComboBox::from_id_salt("analysis_mode").selected_text(shown).show_ui(ui, |ui| {
                ui.selectable_value(&mut self.mode, String::new(), "All modes");
                for m in modes {
                    let label = m.clone();
                    ui.selectable_value(&mut self.mode, m, label);
                }
            });
            if busy {
                ui.spinner();
            }
        });
        if !note.is_empty() {
            ui.label(RichText::new(note).small().color(theme::MUTED));
        }
        let (min_battles, tab_now) = (self.min_battles, self.tab);
        let report = self.report(battles, today).clone();
        ui.separator();
        let t = &report.total;
        if t.battles == 0 {
            ui.label(if self.player.trim().is_empty() { "Choose a player.".to_string() } else { format!("No battles of {} with these settings.", self.player.trim()) });
        } else {
            let (lo, hi) = t.range();
            ui.horizontal_wrapped(|ui| {
                ui.label(RichText::new(format!("{} battles", t.battles)).strong());
                ui.label(format!("{} wins, {} losses, {} draws:", t.wins, t.losses(), t.draws));
                ui.label(RichText::new(format!("{:.1}%", t.rate())).strong().color(rate_color(t.rate())));
                ui.label(RichText::new(format!("(95% range {lo:.0}-{hi:.0}%)")).color(theme::MUTED));
            });
        }
        let skipped = report.no_result + report.no_roster;
        if skipped > 0 {
            let mut parts = Vec::new();
            if report.no_result > 0 {
                parts.push(format!("{} without a result", report.no_result));
            }
            if report.no_roster > 0 {
                parts.push(format!("{} without team lists", report.no_roster));
            }
            ui.label(RichText::new(format!("Left out: {}.", parts.join(", "))).small().color(theme::MUTED));
        }
        ui.horizontal_wrapped(|ui| {
            for (tab, name, tip) in TABS {
                if ui.selectable_label(tab_now == tab, name).on_hover_text(tip).clicked() {
                    self.tab = tab;
                }
            }
            ui.add_space(8.0);
            ui.label(RichText::new("At least").color(theme::MUTED));
            ui.add(egui::DragValue::new(&mut self.min_battles).range(1..=500).suffix(" battles"));
        });
        let rows = match self.tab {
            Tab::Tanks => &report.tanks,
            Tab::Own => &report.own,
            Tab::Mates => &report.mates,
            Tab::Enemies => &report.enemies,
            Tab::Maps => &report.maps,
        };
        let tab_i = TABS.iter().position(|t| t.0 == tab_now).unwrap_or(0);
        let all_rows: Vec<&Row> = rows.iter().filter(|r| r.battles >= min_battles).collect();
        let mut rows: Vec<&Row> = all_rows.iter().copied().filter(|r| self.filters[tab_i].passes(r)).collect();
        let (col, desc) = self.sort;
        rows.sort_by(|a, b| {
            let o = match col {
                0 => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                2 => a.wins.cmp(&b.wins),
                3 => a.rate().total_cmp(&b.rate()),
                // The range column sorts by its lower end: "surely at least this good".
                4 => a.range().0.total_cmp(&b.range().0),
                5 => (a.count * 1000 / a.battles.max(1)).cmp(&(b.count * 1000 / b.battles.max(1))),
                _ => a.battles.cmp(&b.battles),
            };
            let o = if desc { o.reverse() } else { o };
            o.then_with(|| b.battles.cmp(&a.battles))
        });
        let name_col = match self.tab {
            Tab::Mates => "Player",
            Tab::Maps => "Map",
            _ => "Tank",
        };
        let per_battle = matches!(self.tab, Tab::Tanks | Tab::Enemies);
        let mut headers = vec![(name_col, "")];
        headers.extend([
            ("Battles", "Battles with it"),
            ("Wins", "Won battles"),
            ("Win rate", "Won battles in percent"),
            ("95% range", "Where the true win rate lies with 95% certainty: few battles = a wide range. Sorts and filters by its lower end"),
        ]);
        if per_battle {
            headers.push(("Per battle", "How many there were per battle on average"));
        }
        let ncols = headers.len();
        ui.horizontal(|ui| {
            if ui.small_button("Copy as text").on_hover_text("Copy this table (tab-separated, for a spreadsheet)").clicked() {
                let mut s = headers.iter().map(|h| h.0).collect::<Vec<_>>().join("\t") + "\n";
                for r in &rows {
                    s += &(0..ncols).map(|c| col_text(r, c)).collect::<Vec<_>>().join("\t");
                    s += "\n";
                }
                ui.ctx().copy_text(s);
            }
            ui.label(RichText::new(format!("{} of {} rows", rows.len(), all_rows.len())).small().color(theme::MUTED));
            if self.filters[tab_i].any() && ui.small_button("Clear filters").clicked() {
                self.filters[tab_i] = ColFilters::default();
            }
        });
        // Like the replay list: click a header to sort, its funnel to filter; right-click a cell to
        // filter by its value or sort by its column.
        let widths = [210.0, 70.0, 60.0, 80.0, 170.0, 80.0];
        let mut sort_to: Option<(usize, bool)> = None;
        egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
            egui::Grid::new(("analysis_grid", col)).striped(true).min_col_width(40.0).spacing([10.0, 4.0]).show(ui, |ui| {
                for (i, (h, tip)) in headers.iter().enumerate() {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 2.0;
                        let active = self.sort.0 == i;
                        let arrow = if active { if self.sort.1 { " \u{2B07}" } else { " \u{2B06}" } } else { "" };
                        let b = ui.add_sized([widths[i] - 22.0, 20.0], egui::Button::selectable(active, RichText::new(format!("{h}{arrow}")).strong()));
                        let b = if tip.is_empty() { b.on_hover_text("Sort") } else { b.on_hover_text(format!("{tip}. Click to sort")) };
                        if b.clicked() {
                            sort_to = Some((i, if active { !self.sort.1 } else { i != 0 }));
                        }
                        let (fr, resp) = ui.allocate_exact_size(egui::vec2(20.0, 20.0), egui::Sense::click());
                        let resp = resp.on_hover_text("Filter");
                        let color = if self.filters[tab_i].is_filtered(i) {
                            theme::ACCENT
                        } else if resp.hovered() {
                            theme::TEXT
                        } else {
                            theme::MUTED
                        };
                        battle_table::funnel(ui.painter(), fr.center(), 6.0, color);
                        let popup_id = ui.scope_id().with(("analysis_filter", tab_i, i));
                        if resp.clicked() && !egui::Popup::is_id_open(ui.ctx(), popup_id) {
                            self.focus_search = true;
                        }
                        let focus = &mut self.focus_search;
                        let f = &mut self.filters[tab_i];
                        egui::Popup::from_toggle_button_response(&resp).id(popup_id).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside).show(|ui| {
                            ui.set_min_width(240.0);
                            if i == 0 {
                                let counts: BTreeMap<String, usize> = all_rows.iter().map(|r| (r.name.clone(), r.battles as usize)).collect();
                                battle_table::value_checklist(ui, &mut f.names, &mut f.search, std::mem::take(focus), &counts);
                            } else {
                                let max = match i {
                                    3 => 1000,
                                    4 => 100,
                                    _ => all_rows.iter().map(|r| col_value(r, i)).max().unwrap_or(0),
                                };
                                battle_table::range_slider(ui, &mut f.ranges[i], max, DECIMALS[i]);
                            }
                            ui.separator();
                            if ui.button("Clear").clicked() {
                                f.clear(i);
                            }
                        });
                    });
                }
                ui.end_row();
                for r in &rows {
                    for c in 0..ncols {
                        let resp = match c {
                            3 => ui.add(egui::Label::new(RichText::new(col_text(r, c)).color(rate_color(r.rate()))).sense(egui::Sense::click())),
                            4 => {
                                let (lo, hi) = r.range();
                                range_bar(ui, lo, hi, r.rate(), widths[4])
                            }
                            _ => ui.add(egui::Label::new(col_text(r, c)).sense(egui::Sense::click())),
                        };
                        let name = headers[c].0;
                        resp.context_menu(|ui| {
                            let f = &mut self.filters[tab_i];
                            let shown: String = col_text(r, c).chars().take(32).collect();
                            if ui.button(format!("Filter by {name} = {shown}")).clicked() {
                                if c == 0 {
                                    f.names = Some(BTreeSet::from([r.name.clone()]));
                                } else {
                                    let v = col_value(r, c);
                                    f.ranges[c] = Some((v, v));
                                }
                                ui.close();
                            }
                            if f.is_filtered(c) && ui.button(format!("Clear {name} filter")).clicked() {
                                f.clear(c);
                                ui.close();
                            }
                            ui.separator();
                            if ui.button(format!("Sort by {name} \u{2B06}")).clicked() {
                                sort_to = Some((c, false));
                                ui.close();
                            }
                            if ui.button(format!("Sort by {name} \u{2B07}")).clicked() {
                                sort_to = Some((c, true));
                                ui.close();
                            }
                        });
                    }
                    ui.end_row();
                }
            });
        });
        if let Some(s) = sort_to {
            self.sort = s;
        }
    }
}

/// The 95% range as a bar over 0-100% (50% marked), with the win rate as a dot.
fn range_bar(ui: &mut egui::Ui, lo: f64, hi: f64, rate: f64, w: f32) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(egui::vec2(w, 16.0), egui::Sense::click());
    let p = ui.painter();
    let x = |v: f64| rect.left() + (v as f32 / 100.0) * rect.width();
    let y = rect.center().y;
    p.line_segment([egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)], egui::Stroke::new(2.0, Color32::from_gray(50)));
    p.line_segment([egui::pos2(x(50.0), rect.top() + 2.0), egui::pos2(x(50.0), rect.bottom() - 2.0)], egui::Stroke::new(1.0, Color32::from_gray(110)));
    p.line_segment([egui::pos2(x(lo), y), egui::pos2(x(hi), y)], egui::Stroke::new(4.0, rate_color(rate).gamma_multiply(0.6)));
    p.circle_filled(egui::pos2(x(rate), y), 3.5, rate_color(rate));
    resp.on_hover_text(format!("{lo:.0}% to {hi:.0}%"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use livereplay_api::RosterPlayer;

    fn p(name: &str, tank: &str, team: u8) -> RosterPlayer {
        RosterPlayer { name: name.into(), tank: tank.into(), team }
    }

    #[test]
    fn counts_and_filters() {
        let b = |date: &str, mode: &str, winner: Option<u8>| AnalysisBattle {
            date: date.into(),
            map: "Prokhorovka".into(),
            mode: mode.into(),
            winner,
            roster: vec![p("Me", "KR-1", 1), p("Mate", "Pz. Neu", 1), p("Mate2", "Pz. Neu", 1), p("Foe", "Hacker", 2)],
        };
        let battles = vec![
            b("01.12.2026 20:00:00", "Skirmish · Encounter", Some(1)),
            b("02.12.2026 20:00:00", "Skirmish · Encounter", Some(2)),
            b("03.12.2026 20:00:00", "Skirmish · Encounter", None),
            b("01.10.2026 20:00:00", "Skirmish · Encounter", Some(1)),
            b("02.12.2026 21:00:00", "Random · Standard", Some(1)),
        ];
        let today = Some((2026, 12, 3));
        let r = compute(&battles, "me", 14, None, "Skirmish", today);
        assert_eq!((r.total.battles, r.total.wins, r.no_result), (2, 1, 1));
        let neu = r.tanks.iter().find(|t| t.name == "Pz. Neu").unwrap();
        assert_eq!((neu.battles, neu.count, neu.wins), (2, 4, 1));
        assert_eq!(r.mates.len(), 2);
        assert_eq!(r.enemies[0].name, "Hacker");
        // All time, all modes.
        let r = compute(&battles, "Me", 0, None, "", today);
        assert_eq!(r.total.battles, 4);
        // A calendar range: 1-2 December, Skirmish.
        let r = compute(&battles, "Me", CUSTOM, Some(((2026, 12, 1), (2026, 12, 2))), "Skirmish", today);
        assert_eq!((r.total.battles, r.total.wins), (2, 1));
        // Column filters: names and a number range.
        let row = |name: &str, battles: u32, wins: u32| Row { name: name.into(), battles, wins, ..Default::default() };
        let mut f = ColFilters::default();
        f.ranges[3] = Some((500, 1000));
        assert!(f.passes(&row("A", 4, 2)) && !f.passes(&row("B", 4, 1)));
        f.names = Some(BTreeSet::from(["B".to_string()]));
        assert!(!f.passes(&row("A", 4, 2)));
        // Wilson range: 1 of 2 is wide, around 50%.
        let (lo, hi) = Row { battles: 2, wins: 1, ..Default::default() }.range();
        assert!(lo < 15.0 && hi > 85.0);
        assert_eq!(day_number((1970, 1, 1)), 0);
        assert_eq!(day_number((2026, 12, 3)) - day_number((2026, 11, 19)), 14);
    }
}
