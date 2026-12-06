//! Window › Step Sequencer (F6): pattern-based step sequencing for beats, the way beat-making apps work.
//!
//! Every change goes through the `rack.*` engine commands (`crates/engine/src/cmd/rack.rs`), so the automation
//! interface can do everything this window does. A pattern is ordinary MIDI clips; this window only shows their
//! notes as a grid of sixteenth-note steps, one row per drum or instrument.
use super::{SoundApp, Ui, json};
use crate::localization::text;
use crate::theme::{Tokens, mono};
use egui::{Color32, Role, Sense, Stroke, StrokeKind, Vec2, WidgetInfo, vec2};
use serde_json::Value;

const CELL: Vec2 = vec2(22.0, 22.0);
const GAP: f32 = 2.0;
const BEAT_GAP: f32 = 6.0;
const NAME_W: f32 = 150.0;

struct Row {
    track: u64,
    pitch: u64,
    name: String,
    steps: Vec<u8>,
}

fn pattern_key() -> egui::Id {
    egui::Id::unique("soundcraft-step-sequencer-pattern")
}

/// The step the playhead is on, when it's inside a clip of this pattern.
fn live_step(app: &SoundApp, pattern: &str) -> Option<i64> {
    if !app.is_playing() {
        return None;
    }
    let s = app.engine.session();
    let pos = app.position();
    let clip = s
        .tracks
        .iter()
        .filter_map(|t| t.playlist())
        .flat_map(|p| p.clips.iter())
        .find(|c| c.name == pattern && pos >= c.start && pos < c.start + c.length)?;
    let ticks = s.tempo.samples_to_ticks(pos, s.sample_rate) - s.tempo.samples_to_ticks(clip.start, s.sample_rate);
    Some(ticks / (soundcraft_time::TICKS_PER_QUARTER / 4))
}

/// Lit steps use the accent colour, brighter the louder they are; unlit ones the button colour, with every other
/// beat a shade apart so the bar reads at a glance.
fn cell_fill(t: &Tokens, velocity: u8, beat: i64) -> Color32 {
    if velocity > 0 {
        let k = 0.45 + 0.55 * (f32::from(velocity) / 127.0);
        t.accent_dark.lerp_to_gamma(t.accent, k)
    } else if beat % 2 == 0 {
        t.button
    } else {
        t.button.lerp_to_gamma(t.panel_bg, 0.45)
    }
}

pub(crate) fn step_sequencer(app: &mut SoundApp, ui: &mut Ui) {
    let t = Tokens::current();
    let chosen: Option<String> = ui.ctx().data(|d| d.get_temp(pattern_key()));
    let state = app.run("rack.state", chosen.as_ref().map_or_else(|| json!({}), |p| json!({"pattern": p}))).unwrap_or(Value::Null);
    let pattern = state["pattern"].as_str().unwrap_or("Pattern 1").to_string();
    let mut patterns: Vec<String> =
        state["patterns"].as_array().map(|a| a.iter().filter_map(|v| v.as_str().map(str::to_string)).collect()).unwrap_or_default();
    if !patterns.contains(&pattern) {
        patterns.push(pattern.clone());
    }
    let steps = state["steps"].as_i64().unwrap_or(16).max(1);
    let rows: Vec<Row> = state["rows"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|r| Row {
                    track: r["track"].as_u64().unwrap_or(0),
                    pitch: r["pitch"].as_u64().unwrap_or(60),
                    name: r["name"].as_str().unwrap_or("").to_string(),
                    steps: r["steps"].as_array().map(|s| s.iter().map(|v| v.as_u64().unwrap_or(0).min(127) as u8).collect()).unwrap_or_default(),
                })
                .collect()
        })
        .unwrap_or_default();

    // ---- toolbar ----
    ui.horizontal(|ui| {
        let mut pick = pattern.clone();
        egui::ComboBox::from_id_salt("step-seq-pattern").selected_text(&pick).width(120.0).show_ui(ui, |ui| {
            for p in &patterns {
                ui.selectable_value(&mut pick, p.clone(), p);
            }
        });
        if pick != pattern {
            ui.ctx().data_mut(|d| d.insert_temp(pattern_key(), pick));
        }
        if ui.button(text("New Pattern")).on_hover_text(text("Start an empty pattern")).clicked()
            && let Ok(r) = app.run("rack.new_pattern", json!({}))
            && let Some(p) = r["pattern"].as_str()
        {
            ui.ctx().data_mut(|d| d.insert_temp(pattern_key(), p.to_string()));
        }
        ui.separator();
        let has_steps = rows.iter().any(|r| r.steps.iter().any(|v| *v > 0));
        if ui
            .add_enabled(has_steps, egui::Button::new(text("Place at Playhead")))
            .on_hover_text(text("Put a linked copy of this pattern in the song, in the bar at the playhead"))
            .clicked()
        {
            let _ = app.run("rack.place", json!({"pattern": pattern}));
        }
        if ui.add_enabled(has_steps, egui::Button::new(text("Clear"))).on_hover_text(text("Turn off every step of this pattern")).clicked() {
            let _ = app.run("rack.clear", json!({"pattern": pattern}));
        }
        ui.separator();
        if ui.button(text("Add Drum Kit")).on_hover_text(text("A new instrument track playing the Drum Synth")).clicked() {
            let _ = app.run("rack.add_kit", json!({}));
        }
        let playing = app.is_playing();
        if ui.button(text(if playing { "Stop" } else { "Play" })).clicked() {
            let _ = app.run("transport.toggle", json!({}));
        }
    });
    ui.add_space(4.0);

    if rows.is_empty() {
        ui.label(egui::RichText::new(text("No instruments yet. Add a drum kit, or make an instrument track, to start a beat.")).color(t.text_dim));
        return;
    }

    let live = live_step(app, &pattern);
    let mut actions: Vec<(&'static str, Value)> = Vec::new();
    egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
        // step numbers over each beat
        ui.horizontal(|ui| {
            ui.add_space(NAME_W);
            for i in 0..steps {
                let w = CELL.x + if i % 4 == 3 { BEAT_GAP } else { GAP };
                let (r, _) = ui.allocate_exact_size(vec2(w, 14.0), Sense::hover());
                if i % 4 == 0 {
                    ui.painter().text(r.left_center(), egui::Align2::LEFT_CENTER, (i / 4 + 1).to_string(), mono(10.0), t.text_dim);
                }
            }
        });
        for row in &rows {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (name_rect, _) = ui.allocate_exact_size(vec2(NAME_W, CELL.y), Sense::hover());
                ui.painter().rect_filled(name_rect.shrink2(vec2(0.0, 1.0)), 2.0, t.panel_bg2);
                ui.painter().text(
                    name_rect.left_center() + vec2(8.0, 0.0),
                    egui::Align2::LEFT_CENTER,
                    &row.name,
                    egui::FontId::proportional(12.0),
                    t.text,
                );
                ui.add_space(6.0);
                for i in 0..steps {
                    let v = row.steps.get(i as usize).copied().unwrap_or(0);
                    let (rect, resp) = ui.allocate_exact_size(CELL, Sense::click());
                    let label = format!("{} {} {}", row.name, text("step"), i + 1);
                    resp.widget_info(|| WidgetInfo::selected(Role::CheckBox, true, v > 0, &label));
                    let mut fill = cell_fill(&t, v, i / 4);
                    if resp.hovered() {
                        fill = fill.lerp_to_gamma(t.button_hi, 0.35);
                    }
                    let p = ui.painter();
                    p.rect_filled(rect, 2.0, fill);
                    p.rect_stroke(rect, 2.0, Stroke::new(1.0, t.button_border), StrokeKind::Inside);
                    if live == Some(i) {
                        p.rect_stroke(rect.expand(1.0), 2.0, Stroke::new(2.0, t.playhead), StrokeKind::Outside);
                    }
                    if resp.has_focus() {
                        p.rect_stroke(rect.expand(2.0), 3.0, Stroke::new(2.0, t.text), StrokeKind::Outside);
                    }
                    let base = json!({"pattern": pattern, "track": row.track, "pitch": row.pitch, "step": i});
                    if resp.clicked() {
                        actions.push(("rack.step", base.clone()));
                    } else if resp.secondary_clicked() && v > 0 {
                        let mut b = base.clone();
                        b["on"] = json!(false);
                        actions.push(("rack.step", b));
                    }
                    // scroll on a lit step: louder or softer
                    if v > 0 && resp.hovered() {
                        let dy = ui.input(|inp| inp.smooth_scroll_delta.y);
                        if dy.abs() > 0.5 {
                            let mut b = base.clone();
                            b["velocity"] = json!((i64::from(v) + if dy > 0.0 { 8 } else { -8 }).clamp(1, 127));
                            actions.push(("rack.velocity", b));
                        }
                    }
                    let gap = if i % 4 == 3 { BEAT_GAP } else { GAP };
                    ui.add_space(gap);
                }
            });
            ui.add_space(GAP);
        }
        ui.add_space(6.0);
        ui.label(
            egui::RichText::new(text(
                "Click a step to turn it on or off · right-click turns it off · scroll on a lit step to make it louder or softer",
            ))
            .color(t.text_dim)
            .size(11.0),
        );
    });
    for (id, params) in actions {
        let _ = app.run(id, params);
    }
}
