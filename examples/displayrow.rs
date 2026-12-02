//! Developer tool: the viewer's display-settings rows alone, for checking how they wrap at a given
//! window width and UI scale. `displayrow <ui scale>` (e.g. 2.5), window size from the screen.
use livereplay::viewer::{player, settings::ViewSettings};

fn main() -> eframe::Result {
    let zoom: f32 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let w: f32 = std::env::args().nth(2).and_then(|s| s.parse().ok()).unwrap_or(900.0);
    let opts = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([w, 600.0]).with_position([0.0, 0.0]), ..Default::default() };
    let (mut a, mut b, mut scale) = (ViewSettings::default(), ViewSettings::default(), zoom);
    eframe::run_ui_native("displayrow", opts, move |ui, _frame| {
        ui.ctx().set_zoom_factor(zoom);
        ui.ctx().request_repaint();
        egui::Panel::top("rows").show(ui, |ui| {
            player::toggle_row(ui, "3D", &mut a, true);
            player::toggle_row(ui, "Minimap", &mut b, false);
            ui.horizontal_wrapped(|ui| {
                ui.add_sized([62.0, 20.0], egui::Label::new(egui::RichText::new("UI scale").strong()));
                if ui.available_size_before_wrap().x < 170.0 + 50.0 {
                    ui.end_row();
                }
                player::ui_scale_slider(ui, &mut scale);
                ui.label(egui::RichText::new("(also Ctrl + mouse wheel)").small());
            });
        });
    })
}
