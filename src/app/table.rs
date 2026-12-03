//! Replay list: the shared battle table (`viewer::battle_table`: columns, filters, column
//! chooser, result colours, selection) plus the desktop's own right-click actions.

use crate::app::library::ReplayEntry;
pub use crate::viewer::battle_table::{compare, Action, RowMenu, Table};

/// Desktop-only actions from a row's right-click menu.
pub enum Extra {
    Open(String),
    /// Upload these replays to the server.
    Upload(Vec<String>),
    /// Copy the web link of an uploaded replay.
    CopyLink(String),
    /// Ask how to delete these replays (from this PC and / or the server).
    Delete(Vec<String>),
}

/// The desktop's items below the shared ones (filter / sort) in a row's right-click menu.
pub fn menu(ui: &mut egui::Ui, replays: &[ReplayEntry], idx: usize, m: &RowMenu) -> Option<Extra> {
    let info = &replays[idx];
    let paths = |rows: &[usize]| rows.iter().map(|&i| replays[i].path.clone()).collect::<Vec<_>>();
    let n = m.selected.len();
    let mut out = None;
    if ui.button("Open minimap replay").clicked() {
        out = Some(Extra::Open(info.path.clone()));
    }
    ui.separator();
    if n > 1 {
        if ui.button(format!("Upload the {n} selected replays")).clicked() {
            out = Some(Extra::Upload(paths(m.selected)));
        }
    } else if ui.button("Upload to wot.arne.my").clicked() {
        out = Some(Extra::Upload(vec![info.path.clone()]));
    }
    if m.visible.len() > 1 && m.visible.len() != n && ui.button(format!("Upload all {} shown replays", m.visible.len())).clicked() {
        out = Some(Extra::Upload(paths(m.visible)));
    }
    if ui.button("Copy web link").clicked() {
        out = Some(Extra::CopyLink(info.path.clone()));
    }
    ui.separator();
    let label = if n > 1 { format!("Delete the {n} selected replays...") } else { "Delete...".to_string() };
    if ui.button(label).on_hover_text("From this PC and / or from the server (you choose next)").clicked() {
        out = Some(Extra::Delete(paths(m.selected)));
    }
    out
}
