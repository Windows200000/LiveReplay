//! Battle list table shared by the desktop replay list and the website's battle list: columns
//! (with icons), cell text, sorting, result tint (win / loss / draw), per-column filters (value
//! lists, date calendar with range dragging, number min/max slider), the column chooser, and the
//! row right-click menu (filter by / sort by; the caller adds its own actions below).

use std::borrow::Cow;
use std::collections::BTreeSet;

use egui::{Color32, Pos2, Rect, RichText, Sense, Stroke, Vec2};

use crate::viewer::theme;

/// One battle as a list row. Numbers: -1 = unknown (shown as "-", never as 0).
pub trait BattleRow {
    fn player(&self) -> Cow<'_, str>;
    fn tank(&self) -> &str;
    fn map(&self) -> &str;
    fn mode(&self) -> Cow<'_, str>;
    /// As written by the game: "dd.mm.yyyy hh:mm:ss".
    fn date(&self) -> &str;
    /// 1 = win, 0 = loss, 2 = draw; None = unknown.
    fn outcome(&self) -> Option<u8>;
    fn damage(&self) -> i64;
    /// The result numbers after Damage, in `COLUMNS` order (Assisted ... Lifetime); may be short.
    fn stats(&self) -> &[i64];
    fn server(&self) -> &str;
    fn version(&self) -> &str;
    /// The result numbers are estimated from the recording (shown with "~").
    fn estimated(&self) -> bool {
        false
    }
}

/// A battle on the website: the names are everyone who uploaded it.
impl BattleRow for livereplay_api::BattleInfo {
    fn player(&self) -> Cow<'_, str> {
        if self.uploaders.len() > 1 {
            Cow::Owned(self.uploaders.join(", "))
        } else {
            Cow::Borrowed(&self.player)
        }
    }
    fn tank(&self) -> &str {
        &self.tank
    }
    fn map(&self) -> &str {
        &self.map_display
    }
    fn mode(&self) -> Cow<'_, str> {
        if self.interrupted {
            Cow::Owned(format!("{} (interrupted)", self.mode))
        } else {
            Cow::Borrowed(&self.mode)
        }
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
        &self.realm
    }
    fn version(&self) -> &str {
        &self.version
    }
    fn estimated(&self) -> bool {
        self.estimated
    }
}

pub const COLUMNS: [&str; NCOLS] = [
    "Player", "Tank", "Map", "Mode", "Date", "Result", "Damage", "Assisted", "Blocked", "Kills", "Spotted", "Shots", "Hits", "Pens", "XP", "Credits", "Received",
    "Lifetime", "Server", "Version",
];
// Wide enough for each header (name + sort arrow + filter funnel) on one line.
const WIDTHS: [f32; NCOLS] = [150.0, 190.0, 140.0, 200.0, 150.0, 92.0, 100.0, 104.0, 100.0, 80.0, 100.0, 88.0, 78.0, 80.0, 74.0, 98.0, 108.0, 104.0, 90.0, 230.0];
pub const NCOLS: usize = 20;
pub const DATE: usize = 4;
const RESULT: usize = 5;
/// Number columns (Damage ... Lifetime): range filter, sorted by value, "-" when unknown.
const NUM_FIRST: usize = 6;
const NUM_LAST: usize = 17;
const LIFETIME: usize = 17;
/// Shown until the user chooses (the original columns plus Result).
/// Player/uploaders, tank, map, mode, date, result, damage, assisted, blocked, kills, XP, credits.
const DEFAULT_SHOWN: [usize; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 14, 15];

fn is_num(c: usize) -> bool {
    (NUM_FIRST..=NUM_LAST).contains(&c)
}

/// A number column's value; -1 = unknown.
fn num(r: &impl BattleRow, c: usize) -> i64 {
    if c == NUM_FIRST {
        r.damage()
    } else {
        r.stats().get(c - NUM_FIRST - 1).copied().unwrap_or(-1)
    }
}

/// Sortable form of a game date "dd.mm.yyyy hh:mm:ss" ("yyyymmddhhmmss").
pub fn date_key(date: &str) -> String {
    let (day, time) = date.split_once(' ').unwrap_or((date, ""));
    match day.split('.').collect::<Vec<_>>()[..] {
        [d, m, y] => format!("{y}{m:0>2}{d:0>2}{}", time.replace(':', "")),
        _ => date.to_string(),
    }
}

/// Sort order of two battles in a column.
pub fn compare(a: &impl BattleRow, b: &impl BattleRow, c: usize) -> std::cmp::Ordering {
    let text = |s: &str| s.to_lowercase();
    // Result: win, draw, loss, unknown.
    let rank = |o: Option<u8>| match o {
        Some(1) => 3,
        Some(2) => 2,
        Some(_) => 1,
        None => 0,
    };
    match c {
        0 => text(&a.player()).cmp(&text(&b.player())),
        1 => text(a.tank()).cmp(&text(b.tank())),
        2 => text(a.map()).cmp(&text(b.map())),
        3 => a.mode().cmp(&b.mode()),
        RESULT => rank(a.outcome()).cmp(&rank(b.outcome())),
        c if is_num(c) => num(a, c).cmp(&num(b, c)),
        18 => a.server().cmp(b.server()),
        19 => a.version().cmp(b.version()),
        _ => date_key(a.date()).cmp(&date_key(b.date())),
    }
}

/// Sort rows by a column (`desc` = descending); ties newest first.
pub fn sort<T: BattleRow>(rows: &mut [T], (col, desc): (usize, bool)) {
    rows.sort_by(|a, b| {
        let primary = compare(a, b, col);
        let primary = if desc { primary.reverse() } else { primary };
        primary.then_with(|| date_key(b.date()).cmp(&date_key(a.date())))
    });
}

/// Icon of each column (header and column chooser).
fn col_icon(c: usize) -> theme::Icon {
    use theme::Icon::*;
    [Player, Tank, Map, Mode, Date, Result, Damage, Assist, Blocked, Kills, Spotted, Shots, Hits, Pens, Xp, Credits, Received, Clock, Server, Version][c]
}

/// Row tint by result: light green for a win, light red for a loss, grey for a draw.
pub fn result_tint(outcome: Option<u8>) -> Option<Color32> {
    match outcome {
        Some(1) => Some(Color32::from_rgba_unmultiplied(120, 220, 120, 34)),
        Some(0) => Some(Color32::from_rgba_unmultiplied(235, 110, 110, 38)),
        // Draw: grey; no result: no tint.
        Some(2) => Some(Color32::from_rgba_unmultiplied(170, 170, 170, 34)),
        _ => None,
    }
}
const ROW_H: f32 = 26.0;

/// A calendar day as (year, month, day).
pub type Day = (i32, u32, u32);

/// Quick picks under the calendar: the last N days up to today (0 = all time).
pub const QUICK: [(u32, &str); 6] = [(7, "Last week"), (14, "Last 2 weeks"), (30, "Last month"), (91, "Last 3 months"), (365, "Last year"), (0, "All time")];

/// Days since 1970-01-01 of a calendar day.
pub fn day_number((y, m, d): Day) -> i64 {
    let (y, m) = (if m <= 2 { y - 1 } else { y } as i64, m as i64);
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The calendar day of a day number (inverse of [`day_number`]).
pub fn day_from_number(n: i64) -> Day {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    ((yoe + era * 400 + i64::from(m <= 2)) as i32, m, d)
}

/// The days of a quick pick: the last `days` days up to `today` (0 = all time = None).
pub fn quick_range(days: u32, today: Day) -> Option<(Day, Day)> {
    (days > 0).then(|| (day_from_number(day_number(today) - days as i64 + 1), today))
}

pub fn cell(r: &impl BattleRow, col: usize) -> String {
    match col {
        0 => r.player().into_owned(),
        1 => r.tank().to_string(),
        2 => r.map().to_string(),
        3 => r.mode().into_owned(),
        DATE => r.date().to_string(),
        RESULT => {
            let s = match r.outcome() {
                Some(1) => "Win",
                Some(2) => "Draw",
                Some(_) => "Loss",
                None => return "-".into(),
            };
            format!("{}{s}", if r.estimated() { "~" } else { "" })
        }
        c if is_num(c) => {
            let s = match num(r, c) {
                v if v < 0 => return "-".into(),
                v if c == LIFETIME => format!("{}:{:02}", v / 60, v % 60),
                v => v.to_string(),
            };
            format!("{}{s}", if r.estimated() { "~" } else { "" })
        }
        18 => r.server().to_string(),
        _ => r.version().to_string(),
    }
}

/// "dd.mm.yyyy hh:mm:ss" -> (y, m, d)
pub fn day_of(date: &str) -> Option<Day> {
    let d = date.split(' ').next()?;
    let mut it = d.split('.');
    let (dd, mm, yy) = (it.next()?.parse().ok()?, it.next()?.parse().ok()?, it.next()?.parse().ok()?);
    Some((yy, mm, dd))
}

fn days_in_month(y: i32, m: u32) -> u32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        _ => 28,
    }
}

/// 0 = Monday
fn weekday(y: i32, m: u32, d: u32) -> u32 {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    let w = (y + y / 4 - y / 100 + y / 400 + T[(m - 1) as usize] + d as i32) % 7; // 0 = Sunday
    ((w + 6) % 7) as u32
}

#[derive(Default)]
struct Filters {
    /// Allowed values per text column (None = no filter).
    values: [Option<BTreeSet<String>>; NCOLS],
    /// Date range (calendar).
    cal: DatePicker,
    /// Allowed range per number column.
    ranges: [Option<(i64, i64)>; NCOLS],
    search: [String; NCOLS],
    /// Filter menu that was just opened: its search field takes the keyboard.
    focus_search: Option<usize>,
}

pub struct Table {
    f: Filters,
    /// Which columns are shown (empty = the defaults).
    shown: Vec<bool>,
    /// Column that was right-clicked (the open context menu stays about it while the mouse moves).
    menu_col: usize,
    /// Today (local), for the calendar's quick picks ("Last week" ...); set by the caller.
    pub today: Option<Day>,
    /// Header of the names column ("Player"; "Uploaders" on the website).
    pub player_label: &'static str,
    /// What the rows are, for "N of M ...".
    pub noun: &'static str,
    /// A click opens the row (website); else a click selects and a double click opens.
    pub click_opens: bool,
    /// Rows in their own (virtualised) vertical scroll area; else laid out in the parent.
    pub scroll_rows: bool,
    /// Several rows can be selected: Ctrl-click adds / removes one, Shift-click a range, Ctrl+A all shown.
    pub multi_select: bool,
    /// The selected rows (with `multi_select`), and where a Shift-click range starts.
    marked: BTreeSet<usize>,
    anchor: Option<usize>,
}

impl Default for Table {
    fn default() -> Self {
        Self {
            f: Filters::default(),
            shown: Vec::new(),
            menu_col: 0,
            today: None,
            player_label: COLUMNS[0],
            noun: "replays",
            click_opens: false,
            scroll_rows: true,
            multi_select: false,
            marked: BTreeSet::new(),
            anchor: None,
        }
    }
}

/// What a row's right-click menu acts on.
pub struct RowMenu<'a> {
    /// The rows shown (after filters), in display order.
    pub visible: &'a [usize],
    /// The selected rows that are shown (always includes the right-clicked row).
    pub selected: &'a [usize],
}

pub enum Action<X> {
    None,
    /// Open the row with this index.
    Open(usize),
    Sort(usize, bool),
    /// From the caller's own right-click menu items.
    Other(X),
}

/// Filter (funnel) icon centred at `c`, half-width `r`.
pub fn funnel(p: &egui::Painter, c: Pos2, r: f32, color: Color32) {
    let top = c.y - r * 0.8;
    let mid = c.y + r * 0.1;
    let pts = vec![
        Pos2::new(c.x - r, top),
        Pos2::new(c.x + r, top),
        Pos2::new(c.x + r * 0.22, mid),
        Pos2::new(c.x + r * 0.22, c.y + r * 0.95),
        Pos2::new(c.x - r * 0.22, c.y + r * 0.65),
        Pos2::new(c.x - r * 0.22, mid),
    ];
    p.add(egui::Shape::convex_polygon(pts, color, Stroke::NONE));
}

impl Table {
    /// Column header text.
    pub fn label(&self, c: usize) -> &'static str {
        if c == 0 {
            self.player_label
        } else {
            COLUMNS[c]
        }
    }

    pub fn any_filter(&self) -> bool {
        self.f.values.iter().any(Option::is_some) || self.f.cal.dates.is_some() || self.f.ranges.iter().any(Option::is_some)
    }

    pub fn passes(&self, r: &impl BattleRow) -> bool {
        for (c, allowed) in self.f.values.iter().enumerate() {
            if let Some(set) = allowed {
                if !set.contains(&cell(r, c)) {
                    return false;
                }
            }
        }
        if let Some((a, b)) = self.f.cal.dates {
            match day_of(r.date()) {
                Some(d) if d >= a && d <= b => {}
                _ => return false,
            }
        }
        for c in NUM_FIRST..=NUM_LAST {
            if let Some((lo, hi)) = self.f.ranges[c] {
                let v = num(r, c).max(0);
                if v < lo || v > hi {
                    return false;
                }
            }
        }
        true
    }

    /// The selected rows that pass the filters (with `multi_select`; else just `selected`).
    pub fn selection(&self, rows: &[impl BattleRow], selected: Option<usize>) -> Vec<usize> {
        let v: Vec<usize> = if self.multi_select && !self.marked.is_empty() { self.marked.iter().copied().collect() } else { selected.into_iter().collect() };
        v.into_iter().filter(|&i| rows.get(i).is_some_and(|r| self.passes(r))).collect()
    }

    /// All selected rows (also those hidden by filters).
    pub fn marked(&self) -> &BTreeSet<usize> {
        &self.marked
    }

    /// Replace the selection (e.g. after the rows were re-sorted).
    pub fn set_selection(&mut self, rows: impl IntoIterator<Item = usize>) {
        self.marked = rows.into_iter().collect();
        self.anchor = None;
    }

    pub fn is_shown(&self, c: usize) -> bool {
        self.shown.get(c).copied().unwrap_or_else(|| DEFAULT_SHOWN.contains(&c))
    }

    fn set_shown(&mut self, c: usize, on: bool) {
        let all: Vec<bool> = (0..NCOLS).map(|i| self.is_shown(i)).collect();
        self.shown = all;
        self.shown[c] = on;
    }

    /// Names of the shown columns (saved in the settings; empty = the defaults).
    pub fn shown_names(&self) -> Vec<String> {
        if self.shown.is_empty() {
            return Vec::new();
        }
        (0..NCOLS).filter(|&c| self.is_shown(c)).map(|c| COLUMNS[c].to_string()).collect()
    }

    pub fn set_shown_names(&mut self, names: &[String]) {
        self.shown = if names.is_empty() { Vec::new() } else { COLUMNS.iter().map(|c| names.iter().any(|n| n == c)).collect() };
    }

    fn filter_by_value(&mut self, col: usize, value: String) {
        match col {
            DATE => {
                if let Some(d) = day_of(&value) {
                    self.f.cal.dates = Some((d, d));
                }
            }
            c if is_num(c) => {
                if let Ok(v) = value.parse::<i64>() {
                    self.f.ranges[c] = Some((v, v));
                }
            }
            _ => self.f.values[col] = Some(BTreeSet::from([value])),
        }
    }

    fn clear(&mut self, col: usize) {
        match col {
            DATE => self.f.cal.dates = None,
            c if is_num(c) => self.f.ranges[c] = None,
            _ => self.f.values[col] = None,
        }
    }

    fn is_filtered(&self, col: usize) -> bool {
        match col {
            DATE => self.f.cal.dates.is_some(),
            c if is_num(c) => self.f.ranges[c].is_some(),
            _ => self.f.values[col].is_some(),
        }
    }

    /// The table. `menu` adds the caller's own items to a row's right-click menu: (ui, row index,
    /// the rows shown and selected) -> an action.
    pub fn show<T: BattleRow, X>(
        &mut self,
        ui: &mut egui::Ui,
        rows: &[T],
        selected: &mut Option<usize>,
        sort: (usize, bool),
        icons: &theme::IconTextures,
        mut menu: impl FnMut(&mut egui::Ui, usize, &RowMenu) -> Option<X>,
    ) -> Action<X> {
        let mut action = Action::None;
        let visible: Vec<usize> = (0..rows.len()).filter(|&i| self.passes(&rows[i])).collect();
        self.marked.retain(|&i| i < rows.len());
        // Ctrl+A: select every row shown (not while typing somewhere).
        if self.multi_select && ui.memory(|m| m.focused().is_none()) && ui.input_mut(|i| i.consume_key(egui::Modifiers::COMMAND, egui::Key::A)) {
            self.marked = visible.iter().copied().collect();
        }

        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("{} of {} {}", visible.len(), rows.len(), self.noun)).color(theme::MUTED));
            ui.menu_button("Columns", |ui| {
                ui.label(RichText::new("Click to show or hide").small().color(theme::MUTED));
                // Chips: a filled, outlined box when shown, a plain one when hidden.
                egui::Grid::new("column_chips").num_columns(2).spacing([6.0, 6.0]).show(ui, |ui| {
                    for c in 0..NCOLS {
                        let on = self.is_shown(c);
                        let (r, resp) = ui.allocate_exact_size(Vec2::new(130.0, 26.0), Sense::click());
                        let p = ui.painter();
                        let (fill, stroke, text) = if on {
                            (theme::ACCENT.gamma_multiply(0.35), Stroke::new(1.5, theme::ACCENT), theme::TEXT)
                        } else if resp.hovered() {
                            (theme::CARD_HOVER, Stroke::new(1.0, Color32::from_gray(80)), Color32::from_gray(190))
                        } else {
                            (Color32::from_gray(30), Stroke::new(1.0, Color32::from_gray(55)), theme::MUTED)
                        };
                        p.rect(r, 5.0, fill, stroke, egui::StrokeKind::Inside);
                        let ic = col_icon(c);
                        theme::stat_icon_flat(p, icons, ic, Pos2::new(r.left() + 15.0, r.center().y), 13.0, if on { theme::stat_color(ic) } else { theme::stat_color(ic).gamma_multiply(0.45) });
                        p.text(Pos2::new(r.left() + 28.0, r.center().y), egui::Align2::LEFT_CENTER, self.label(c), egui::FontId::proportional(13.0), text);
                        if resp.clicked() {
                            self.set_shown(c, !on);
                        }
                        if c % 2 == 1 {
                            ui.end_row();
                        }
                    }
                });
                ui.separator();
                if ui.button("Reset to default").clicked() {
                    self.shown.clear();
                }
            });
            if self.any_filter() && ui.small_button("Clear filters").clicked() {
                self.f = Filters { cal: DatePicker { dates: None, quick: None, ..std::mem::take(&mut self.f.cal) }, ..Default::default() };
            }
        });

        let cols: Vec<usize> = (0..NCOLS).filter(|&c| self.is_shown(c)).collect();
        // Each column at least as wide as its header on one line: icon, name, sort arrow, funnel.
        let header_font = egui::FontId::proportional(14.0);
        let widths: Vec<f32> = (0..NCOLS)
            .map(|c| {
                let text = ui.painter().layout_no_wrap(format!("     {} \u{2B07}", self.label(c)), header_font.clone(), Color32::WHITE).size().x;
                WIDTHS[c].max(text + 44.0) + if is_num(c) && c != LIFETIME { 12.0 } else { 0.0 }
            })
            .collect();
        let total_w: f32 = cols.iter().map(|&c| widths[c]).sum::<f32>().max(100.0);
        egui::ScrollArea::horizontal().auto_shrink([false, !self.scroll_rows]).show(ui, |ui| {
            ui.set_min_width(total_w);
            // Header: one cell per column at exactly the column's position; click = sort,
            // funnel = filter popup.
            let (hrect, _) = ui.allocate_exact_size(Vec2::new(total_w, 28.0), Sense::hover());
            let mut x = hrect.left();
            for &c in &cols {
                let name = self.label(c);
                let cell_rect = Rect::from_min_size(Pos2::new(x, hrect.top()), Vec2::new(widths[c], hrect.height()));
                x += widths[c];
                let funnel_rect = Rect::from_center_size(Pos2::new(cell_rect.right() - 14.0, cell_rect.center().y), Vec2::splat(20.0));
                let label_rect = Rect::from_min_max(cell_rect.min, Pos2::new(funnel_rect.left() - 2.0, cell_rect.max.y));
                let active = sort.0 == c;
                let arrow = if !active { "" } else if sort.1 { " \u{2B07}" } else { " \u{2B06}" };
                let label = egui::Button::selectable(active, RichText::new(format!("     {name}{arrow}")).strong()).wrap_mode(egui::TextWrapMode::Extend);
                let resp = ui.put(label_rect, label).on_hover_text("Sort");
                let icon_x = resp.rect.center().x - ui.painter().layout_no_wrap(format!("     {name}{arrow}"), egui::FontId::proportional(14.0), Color32::WHITE).size().x / 2.0 + 8.0;
                theme::stat_icon_flat(ui.painter(), icons, col_icon(c), Pos2::new(icon_x, resp.rect.center().y), 13.0, theme::stat_color(col_icon(c)));
                if resp.clicked() {
                    action = Action::Sort(c, if active { !sort.1 } else { c == DATE || is_num(c) });
                }
                let resp = ui.interact(funnel_rect, ui.scope_id().with(("filter", c)), Sense::click()).on_hover_text("Filter");
                let color = if self.is_filtered(c) {
                    theme::ACCENT
                } else if resp.hovered() {
                    theme::TEXT
                } else {
                    theme::MUTED
                };
                funnel(ui.painter(), funnel_rect.center(), 6.0, color);
                let popup_id = ui.scope_id().with(("filter_popup", c));
                if resp.clicked() && !egui::Popup::is_id_open(ui.ctx(), popup_id) {
                    self.f.focus_search = Some(c);
                }
                egui::Popup::from_toggle_button_response(&resp)
                    .id(popup_id)
                    .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
                    .show(|ui| self.filter_popup(ui, c, rows));
            }
            ui.separator();

            let pointer = ui.ctx().pointer_hover_pos();
            let scroll_rows = self.scroll_rows;
            let mut body = |ui: &mut egui::Ui, range: std::ops::Range<usize>| {
                for vi in range {
                    let idx = visible[vi];
                    let info = &rows[idx];
                    let (rect, resp) = ui.allocate_exact_size(Vec2::new(total_w, ROW_H), Sense::click());
                    let resp = if self.click_opens { resp.on_hover_cursor(egui::CursorIcon::PointingHand) } else { resp };
                    let hovered = resp.hovered();
                    let is_sel = *selected == Some(idx) && (self.marked.is_empty() || !self.multi_select) || self.marked.contains(&idx);
                    let p = ui.painter();
                    let bg = if is_sel {
                        theme::ACCENT.gamma_multiply(0.28)
                    } else if hovered {
                        theme::CARD_HOVER
                    } else if vi % 2 == 1 {
                        Color32::from_rgb(22, 26, 33)
                    } else {
                        Color32::TRANSPARENT
                    };
                    let tint = result_tint(info.outcome());
                    if let Some(tint) = tint {
                        p.rect_filled(rect, 4.0, tint);
                    }
                    if is_sel || hovered || tint.is_none() {
                        p.rect_filled(rect, 4.0, bg);
                    }
                    let mut x = rect.left();
                    let mut hovered_col = None;
                    for &c in &cols {
                        let cr = Rect::from_min_size(Pos2::new(x, rect.top()), Vec2::new(widths[c], ROW_H));
                        if hovered && pointer.map(|pt| cr.contains(pt)).unwrap_or(false) {
                            hovered_col = Some(c);
                            p.rect_filled(cr.shrink(1.0), 4.0, Color32::from_white_alpha(14));
                            p.rect_stroke(cr.shrink(1.0), 4.0, Stroke::new(1.0_f32, theme::ACCENT.gamma_multiply(0.5)), egui::StrokeKind::Middle);
                        }
                        let text = cell(info, c);
                        let color = match (c, info.outcome()) {
                            (RESULT, Some(1)) => Color32::from_rgb(150, 235, 150),
                            (RESULT, Some(0)) => Color32::from_rgb(245, 140, 140),
                            _ if is_sel => theme::TEXT,
                            _ => Color32::from_gray(205),
                        };
                        let galley = p.layout_no_wrap(text, egui::FontId::proportional(13.5), color);
                        let clip = p.with_clip_rect(cr.shrink2(Vec2::new(6.0, 0.0)));
                        // Plain-number stats: the stat's icon in front of the number.
                        let mut tx = cr.left() + 8.0;
                        if is_num(c) && c != LIFETIME {
                            let ic = col_icon(c);
                            theme::stat_icon_flat(&clip, icons, ic, Pos2::new(tx + 7.0, cr.center().y), 12.0, theme::stat_color(ic).gamma_multiply(0.85));
                            tx += 19.0;
                        }
                        clip.galley(Pos2::new(tx, cr.center().y - galley.size().y / 2.0), galley, Color32::WHITE);
                        x += widths[c];
                    }
                    if resp.clicked() {
                        let m = ui.input(|i| i.modifiers);
                        if self.multi_select && m.command {
                            // Ctrl-click: add / remove this row (the single selection so far counts as selected).
                            if self.marked.is_empty() {
                                self.marked.extend(*selected);
                            }
                            if !self.marked.remove(&idx) {
                                self.marked.insert(idx);
                            }
                            self.anchor = Some(idx);
                        } else if self.multi_select && m.shift {
                            // Shift-click: every row shown from the last clicked one to this one.
                            let from = self.anchor.or(*selected).and_then(|a| visible.iter().position(|&v| v == a)).unwrap_or(vi);
                            self.marked = visible[from.min(vi)..=from.max(vi)].iter().copied().collect();
                        } else {
                            self.marked = BTreeSet::from([idx]);
                            self.anchor = Some(idx);
                        }
                        *selected = Some(idx);
                        if self.click_opens {
                            action = Action::Open(idx);
                        }
                    }
                    if resp.double_clicked() {
                        action = Action::Open(idx);
                    }
                    if resp.secondary_clicked() {
                        self.menu_col = hovered_col.unwrap_or(0);
                        // Right-click outside the selection: just this row.
                        if !self.marked.contains(&idx) {
                            self.marked = BTreeSet::from([idx]);
                            self.anchor = Some(idx);
                        }
                    }
                    let col = self.menu_col;
                    let menu_rows: Vec<usize> = if self.marked.contains(&idx) { visible.iter().copied().filter(|i| self.marked.contains(i)).collect() } else { vec![idx] };
                    resp.context_menu(|ui| {
                        *selected = Some(idx);
                        let value = cell(info, col);
                        // The date column filters by day: the menu shows just the day.
                        let shown = if col == DATE { value.split(' ').next().unwrap_or(&value).to_string() } else { value.clone() };
                        let short: String = shown.chars().take(32).collect();
                        let name = self.label(col);
                        if ui.button(format!("Filter by {name} = {short}")).clicked() {
                            self.filter_by_value(col, value.clone());
                            ui.close();
                        }
                        if self.is_filtered(col) && ui.button(format!("Clear {name} filter")).clicked() {
                            self.clear(col);
                            ui.close();
                        }
                        ui.separator();
                        if ui.button(format!("Sort by {name} \u{2B06}")).clicked() {
                            action = Action::Sort(col, false);
                            ui.close();
                        }
                        if ui.button(format!("Sort by {name} \u{2B07}")).clicked() {
                            action = Action::Sort(col, true);
                            ui.close();
                        }
                        ui.separator();
                        if let Some(x) = menu(ui, idx, &RowMenu { visible: &visible, selected: &menu_rows }) {
                            action = Action::Other(x);
                            ui.close();
                        }
                    });
                }
            };
            if scroll_rows {
                // Virtualised: only the rows in view are laid out.
                egui::ScrollArea::vertical().auto_shrink([false; 2]).show_rows(ui, ROW_H, visible.len(), |ui, range| body(ui, range));
            } else {
                body(ui, 0..visible.len());
            }
        });
        action
    }

    fn filter_popup<T: BattleRow>(&mut self, ui: &mut egui::Ui, c: usize, rows: &[T]) {
        // The calendar is exactly as wide as its day grid; the other filters a little wider.
        if c == DATE {
            ui.set_max_width(7.0 * 30.0);
        } else {
            ui.set_min_width(240.0);
        }
        match c {
            DATE => self.date_filter(ui, rows),
            c if is_num(c) => self.range_filter(ui, c, rows),
            _ => self.value_filter(ui, c, rows),
        }
        ui.separator();
        if ui.button("Clear").clicked() {
            self.clear(c);
        }
    }

    fn value_filter<T: BattleRow>(&mut self, ui: &mut egui::Ui, c: usize, rows: &[T]) {
        let mut counts: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
        for r in rows {
            *counts.entry(cell(r, c)).or_default() += 1;
        }
        let focus = self.f.focus_search.take_if(|f| *f == c).is_some();
        value_checklist(ui, &mut self.f.values[c], &mut self.f.search[c], focus, &counts);
    }

    fn range_filter<T: BattleRow>(&mut self, ui: &mut egui::Ui, c: usize, rows: &[T]) {
        let max = rows.iter().map(|r| num(r, c)).max().unwrap_or(0).max(1);
        range_slider(ui, &mut self.f.ranges[c], max, 0);
    }

    fn date_filter<T: BattleRow>(&mut self, ui: &mut egui::Ui, rows: &[T]) {
        let days: BTreeSet<Day> = rows.iter().filter_map(|r| day_of(r.date())).collect();
        let today = self.today;
        self.f.cal.show(ui, &days, today);
    }

}


/// A filter's value list: search field, All / None, a checkbox per value with its count.
/// `allowed`: None = everything shown. `focus`: the search field takes the keyboard.
pub fn value_checklist(ui: &mut egui::Ui, allowed: &mut Option<BTreeSet<String>>, search: &mut String, focus: bool, counts: &std::collections::BTreeMap<String, usize>) {
    let field = ui.add(egui::TextEdit::singleline(search).hint_text("Type to search"));
    if focus {
        field.request_focus();
    }
    ui.horizontal(|ui| {
        if ui.small_button("All").clicked() {
            *allowed = None;
        }
        if ui.small_button("None").clicked() {
            *allowed = Some(BTreeSet::new());
        }
    });
    let q = search.to_lowercase();
    egui::ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
        for (v, n) in counts {
            if !q.is_empty() && !v.to_lowercase().contains(&q) {
                continue;
            }
            let mut on = allowed.as_ref().map(|s| s.contains(v)).unwrap_or(true);
            if ui.checkbox(&mut on, format!("{}  ({n})", if v.is_empty() { "(empty)" } else { v })).changed() {
                match allowed {
                    // Everything shown: a click means "only this one".
                    None => *allowed = Some(BTreeSet::from([v.clone()])),
                    Some(set) => {
                        if on {
                            set.insert(v.clone());
                        } else {
                            set.remove(v);
                        }
                        // Nothing or everything ticked = no filter.
                        if set.is_empty() || set.len() == counts.len() {
                            *allowed = None;
                        }
                    }
                }
            }
        }
    });
}

/// A number filter: two-handle slider over 0..=max with Min / Max fields. Values are whole
/// numbers shown with `decimals` decimals (e.g. 133 with 2 decimals = 1.33). None = no filter.
pub fn range_slider(ui: &mut egui::Ui, range: &mut Option<(i64, i64)>, max: i64, decimals: usize) {
    let max = max.max(1);
    let (mut lo, mut hi) = range.unwrap_or((0, max));
    let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width().max(220.0), 26.0), Sense::click_and_drag());
    let to_x = |v: i64| rect.left() + 8.0 + (v as f32 / max as f32) * (rect.width() - 16.0);
    let to_v = |x: f32| (((x - rect.left() - 8.0) / (rect.width() - 16.0)).clamp(0.0, 1.0) * max as f32).round() as i64;
    let p = ui.painter();
    let y = rect.center().y;
    p.line_segment([Pos2::new(rect.left() + 8.0, y), Pos2::new(rect.right() - 8.0, y)], Stroke::new(4.0_f32, theme::BG));
    p.line_segment([Pos2::new(to_x(lo), y), Pos2::new(to_x(hi), y)], Stroke::new(4.0_f32, theme::ACCENT));
    for v in [lo, hi] {
        p.circle(Pos2::new(to_x(v), y), 7.0, theme::TEXT, Stroke::new(2.0_f32, theme::ACCENT));
    }
    if let Some(pt) = resp.interact_pointer_pos() {
        if resp.dragged() || resp.clicked() {
            let v = to_v(pt.x);
            if (pt.x - to_x(lo)).abs() <= (pt.x - to_x(hi)).abs() {
                lo = v.min(hi);
            } else {
                hi = v.max(lo);
            }
        }
    }
    fn field(v: &mut i64, r: std::ops::RangeInclusive<i64>, max: i64, decimals: usize) -> egui::DragValue<'_> {
        let scale = 10f64.powi(decimals as i32);
        egui::DragValue::new(v)
            .range(r)
            .speed((max as f64 / 200.0).max(1.0))
            .custom_formatter(move |n, _| format!("{:.*}", decimals, n / scale))
            .custom_parser(move |t| t.trim().replace(',', ".").parse::<f64>().ok().map(|n| (n * scale).round()))
    }
    ui.horizontal(|ui| {
        ui.label("Min");
        ui.add(field(&mut lo, 0..=hi, max, decimals));
        ui.label("Max");
        let top = max.max(lo);
        ui.add(field(&mut hi, lo..=top, max, decimals));
    });
    *range = if lo == 0 && hi == max { None } else { Some((lo, hi)) };
}

/// A date-range calendar (the list's date filter and the analysis period share it).
#[derive(Default)]
pub struct DatePicker {
    /// Inclusive date range picked.
    pub dates: Option<(Day, Day)>,
    /// The range came from this quick pick (days, 0 = all time), not from the calendar.
    pub quick: Option<u32>,
    /// Month being shown and a drag in progress.
    cal_month: Option<(i32, u32)>,
    cal_drag: Option<Day>,
    /// While dragging a date range: the month arrow the pointer rests on (-1 / 1) and since when;
    /// resting there turns the month, so a range can span several months.
    cal_edge: Option<(i32, f64)>,
}

impl DatePicker {
    /// What the range is, for a button or label ("Last 2 weeks", "01.11.2026 – 14.11.2026").
    pub fn label(&self) -> String {
        if let Some(q) = self.quick {
            if let Some((_, name)) = QUICK.iter().find(|p| p.0 == q) {
                return name.to_string();
            }
        }
        match self.dates {
            Some((a, b)) if a == b => format!("{:02}.{:02}.{}", a.2, a.1, a.0),
            Some((a, b)) => format!("{:02}.{:02}.{} – {:02}.{:02}.{}", a.2, a.1, a.0, b.2, b.1, b.0),
            None => "All time".to_string(),
        }
    }

    /// The calendar: click a day, drag across days (past the left / right edge for other
    /// months), Shift-click to extend; below it the quick picks (with `today`). `days`: the days
    /// that have battles (marked with a dot). Returns the quick pick clicked, if one was.
    pub fn show(&mut self, ui: &mut egui::Ui, days: &BTreeSet<Day>, today: Option<Day>) -> Option<u32> {
        let dates_before = self.dates;
        // Opens on the picked period's month, else the newest battle's, else this month.
        if self.cal_month.is_none() {
            let day = self.dates.map(|d| d.1).or_else(|| days.iter().next_back().copied()).or(today);
            self.cal_month = day.map(|d| (d.0, d.1));
        }
        let picked = self.calendar(ui, days);
        if self.dates != dates_before {
            self.quick = None;
        }
        let mut quick = None;
        if let Some(today) = today {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(4.0, 4.0);
                for (d, name) in QUICK {
                    if ui.add(egui::Button::selectable(self.quick == Some(d), name)).clicked() {
                        self.quick = Some(d);
                        self.dates = quick_range(d, today);
                        self.cal_month = Some((today.0, today.1));
                        quick = Some(d);
                    }
                }
            });
        }
        let _ = picked;
        quick
    }

    fn calendar(&mut self, ui: &mut egui::Ui, days: &BTreeSet<Day>) {
        let latest = days.iter().next_back().copied().unwrap_or((2026, 1, 1));
        let f = self;
        let (mut y, mut m) = f.cal_month.unwrap_or((latest.0, latest.1));
        let step = |y: &mut i32, m: &mut u32, dir: i32| {
            if dir < 0 {
                if *m == 1 {
                    *m = 12;
                    *y -= 1;
                } else {
                    *m -= 1;
                }
            } else if *m == 12 {
                *m = 1;
                *y += 1;
            } else {
                *m += 1;
            }
        };
        let now = ui.input(|i| i.time);
        let dragging = f.cal_drag.is_some() && ui.input(|i| i.pointer.primary_down());
        let mut over_arrow = None;
        ui.horizontal(|ui| {
            if ui.small_button("<").clicked() {
                step(&mut y, &mut m, -1);
            }
            const MONTHS: [&str; 12] = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
            ui.add_sized([120.0, 18.0], egui::Label::new(RichText::new(format!("{} {y}", MONTHS[(m - 1) as usize])).strong()));
            if ui.small_button(">").clicked() {
                step(&mut y, &mut m, 1);
            }
        });
        // While dragging a range: the pointer past the left or right side of the day grid (also
        // outside the window) means the previous / next month.
        let cell_sz = 30.0;
        let grid = Rect::from_min_size(ui.cursor().min, Vec2::new(cell_sz * 7.0, cell_sz * 7.0));
        if dragging {
            if let Some(p) = ui.input(|i| i.pointer.latest_pos().or(i.pointer.interact_pos())) {
                if p.x < grid.left() {
                    over_arrow = Some(-1);
                } else if p.x > grid.right() {
                    over_arrow = Some(1);
                }
            }
        }
        // Resting past a side while dragging turns the month (again every 0.6 s), so the range goes
        // on in the next or previous month; the start day is kept.
        match (over_arrow, f.cal_edge) {
            (Some(d), Some((e, since))) if d == e => {
                if now - since > 0.6 {
                    step(&mut y, &mut m, d);
                    f.cal_edge = Some((d, now));
                }
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            (Some(d), _) => {
                f.cal_edge = Some((d, now));
                ui.ctx().request_repaint_after(std::time::Duration::from_millis(100));
            }
            (None, _) => f.cal_edge = None,
        }
        f.cal_month = Some((y, m));
        let (rect, _) = ui.allocate_exact_size(grid.size(), Sense::hover());
        let p = ui.painter();
        for (i, wd) in ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"].iter().enumerate() {
            p.text(Pos2::new(rect.left() + (i as f32 + 0.5) * cell_sz, rect.top() + cell_sz * 0.5), egui::Align2::CENTER_CENTER, *wd, egui::FontId::proportional(11.0), theme::MUTED);
        }
        let first = weekday(y, m, 1);
        let pointer_down = ui.input(|i| i.pointer.primary_down());
        let mut released = false;
        for d in 1..=days_in_month(y, m) {
            let slot = first + d - 1;
            let r = Rect::from_min_size(Pos2::new(rect.left() + (slot % 7) as f32 * cell_sz, rect.top() + (1 + slot / 7) as f32 * cell_sz), Vec2::splat(cell_sz)).shrink(2.0);
            let day = (y, m, d);
            let resp = ui.interact(r, ui.scope_id().with(("day", y, m, d)), Sense::click_and_drag());
            let shift = ui.input(|i| i.modifiers.shift);
            if resp.clicked() && shift {
                // Shift-click: from the range's start (any month) to this day.
                let start = f.dates.map(|(a, _)| a).unwrap_or(day);
                f.dates = Some((start.min(day), start.max(day)));
            } else if resp.drag_started() || (resp.is_pointer_button_down_on() && f.cal_drag.is_none() && !shift) {
                f.cal_drag = Some(day);
                f.dates = Some((day, day));
            }
            if let Some(start) = f.cal_drag {
                if pointer_down && ui.rect_contains_pointer(r) {
                    f.dates = Some((start.min(day), start.max(day)));
                }
            }
            if resp.drag_stopped() || resp.clicked() {
                released = true;
            }
            let in_range = f.dates.map(|(a, b)| day >= a && day <= b).unwrap_or(false);
            let has = days.contains(&day);
            let p = ui.painter();
            if in_range {
                p.rect_filled(r, 6.0, theme::ACCENT.gamma_multiply(0.55));
            } else if resp.hovered() {
                p.rect_filled(r, 6.0, theme::CARD_HOVER);
            }
            p.text(r.center(), egui::Align2::CENTER_CENTER, d.to_string(), egui::FontId::proportional(12.5), if has { theme::TEXT } else { Color32::from_gray(90) });
            if has {
                p.circle_filled(Pos2::new(r.center().x, r.bottom() - 3.0), 1.8, theme::ACCENT);
            }
        }
        if released || !pointer_down {
            f.cal_drag = None;
        }
        if let Some((a, b)) = f.dates {
            ui.label(RichText::new(if a == b { format!("{:02}.{:02}.{}", a.2, a.1, a.0) } else { format!("{:02}.{:02}.{} – {:02}.{:02}.{}", a.2, a.1, a.0, b.2, b.1, b.0) }).color(theme::MUTED));
        }
        ui.scope(|ui| {
            ui.set_max_width(grid.width());
            ui.add(egui::Label::new(RichText::new("Click a day or drag across days. Drag past the left or right edge for other months.").size(11.0).color(theme::MUTED)).wrap());
        });
    }}

#[cfg(test)]
mod tests {
    use super::*;
    use livereplay_api::BattleInfo;

    #[test]
    fn cells_sort_and_filters() {
        let b = |date: &str, outcome: Option<u8>, damage: i64, stats: Vec<i64>| BattleInfo { player: "Me".into(), date: date.into(), outcome, damage, stats, ..Default::default() };
        let mut rows = vec![
            b("01.02.2026 10:00:00", Some(1), 1500, vec![300, -1, 2, 0, 0, 0, 0, 0, 0, 0, 305]),
            b("02.02.2026 10:00:00", None, -1, vec![]),
            b("31.01.2026 10:00:00", Some(0), 800, vec![]),
        ];
        // Unknown is "-", never 0.
        assert_eq!((cell(&rows[1], 5), cell(&rows[1], 6), cell(&rows[1], 7)), ("-".into(), "-".into(), "-".into()));
        assert_eq!((cell(&rows[0], 5), cell(&rows[0], 7), cell(&rows[0], 8), cell(&rows[0], 17)), ("Win".into(), "300".into(), "-".into(), "5:05".into()));
        // Estimated from the recording: "~" before what is known, unknown stays "-".
        let mut est = rows[0].clone();
        est.estimated = true;
        assert_eq!((cell(&est, 5), cell(&est, 7), cell(&est, 8), cell(&est, 17)), ("~Win".into(), "~300".into(), "-".into(), "~5:05".into()));
        sort(&mut rows, (DATE, true));
        assert_eq!(rows[0].date, "02.02.2026 10:00:00");
        sort(&mut rows, (6, true));
        assert_eq!(rows[0].damage, 1500);
        let mut t = Table::default();
        t.filter_by_value(5, "Loss".into());
        assert_eq!(rows.iter().filter(|r| t.passes(*r)).count(), 1);
        t.clear(5);
        t.filter_by_value(DATE, "01.02.2026 10:00:00".into());
        assert_eq!(rows.iter().filter(|r| t.passes(*r)).count(), 1);
        // Several uploaders: all names in the names column.
        let g = BattleInfo { player: "a".into(), uploaders: vec!["a".into(), "b".into()], interrupted: true, mode: "Random".into(), ..Default::default() };
        assert_eq!((cell(&g, 0), cell(&g, 3)), ("a, b".into(), "Random (interrupted)".into()));
        assert_eq!(result_tint(Some(2)).is_some(), true);
        assert!(result_tint(None).is_none());
    }
}
