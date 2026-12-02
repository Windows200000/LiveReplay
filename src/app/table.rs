//! Replay list: the shared battle table (`viewer::battle_table`: columns, filters, column
//! chooser, result colours) plus the desktop's own right-click actions.

use crate::app::library::ReplayEntry;
pub use crate::viewer::battle_table::{compare, Action, Table};

/// Desktop-only actions from a row's right-click menu.
pub enum Extra {
    Open(String),
    /// Upload these replays to the server.
    Upload(Vec<String>),
    /// Copy the web link of an uploaded replay.
    CopyLink(String),
    /// Delete an uploaded replay from the server.
    DeleteUpload(String),
}

/// The desktop's items below the shared ones (filter / sort) in a row's right-click menu.
pub fn menu(ui: &mut egui::Ui, replays: &[ReplayEntry], idx: usize, visible: &[usize]) -> Option<Extra> {
    let info = &replays[idx];
    let mut out = None;
    if ui.button("Open minimap replay").clicked() {
        out = Some(Extra::Open(info.path.clone()));
    }
    ui.separator();
    if ui.button("Upload to wot.arne.my").clicked() {
        out = Some(Extra::Upload(vec![info.path.clone()]));
    }
    if visible.len() > 1 && ui.button(format!("Upload all {} shown replays", visible.len())).clicked() {
        out = Some(Extra::Upload(visible.iter().map(|&i| replays[i].path.clone()).collect()));
    }
    if ui.button("Copy web link").clicked() {
        out = Some(Extra::CopyLink(info.path.clone()));
    }
    if ui.button("Delete from server").clicked() {
        out = Some(Extra::DeleteUpload(info.path.clone()));
    }
    out
}
