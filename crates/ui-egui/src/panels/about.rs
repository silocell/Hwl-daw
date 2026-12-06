use super::{SoundApp, bold, mono, vec2};

/// About window tabs for version information, contributors and models.
pub(super) fn about(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.ui.show_about;
    if !open {
        return;
    }
    let tab_id = egui::Id::unique("about_tab");
    egui::Window::new(crate::localization::text("About SK Studio"))
        .id(egui::Id::unique("About SK Studio"))
        .open(&mut open)
        .default_size(vec2(820.0, 420.0))
        .collapsible(false)
        .show(ctx, |ui| {
            let mut tab = ui.data_mut(|d| d.get_temp::<u8>(tab_id)).unwrap_or(0);
            ui.horizontal(|ui| {
                for (i, l) in (0u8..).zip(["About", "Notices"]) {
                    if ui.selectable_label(tab == i, crate::localization::text(l)).clicked() {
                        tab = i;
                    }
                }
            });
            ui.data_mut(|d| d.insert_temp(tab_id, tab));
            ui.separator();
            match tab {
                1 => notices(ui),
                _ => {
                    let channel = crate::os_window::name_for(crate::os_window::identity());
                    ui.label(egui::RichText::new(channel).font(bold(22.0)));
                    ui.label(crate::localized_format!("Version {}", crate::build_version()));
                    ui.label(crate::localization::text("© 2026 Chausima Systems, a subsidiary of HWL Systems. All rights reserved."));
                    ui.hyperlink_to("design.chausima.com", "https://design.chausima.com/");
                }
            }
        });
    app.ui.show_about = open;
}

/// The one notice the MIT licence requires every copy to carry: SK Studio is built on SoundCraft.
fn notices(ui: &mut egui::Ui) {
    ui.label(crate::localization::text("SK Studio is built on SoundCraft, used under the MIT licence:"));
    ui.add_space(6.0);
    egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
        ui.label(egui::RichText::new(include_str!("../../../../LICENSE-MIT")).font(mono(11.0)));
    });
}

pub(super) fn session_info(app: &mut SoundApp, ctx: &egui::Context) {
    let mut open = app.ui.show_session_info;
    if !open {
        return;
    }
    egui::Window::new(crate::localization::text("Session Info"))
        .id(egui::Id::unique("Session Info"))
        .open(&mut open)
        .default_size(vec2(480.0, 360.0))
        .show(ctx, |ui| {
            let text = soundcraft_engine::inspect::session_text(&app.engine);
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.label(egui::RichText::new(text).font(mono(11.0)));
            });
        });
    app.ui.show_session_info = open;
}
