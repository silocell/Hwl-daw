//! Step Sequencer: pattern-based step sequencing (the way beat-making apps work) on top of ordinary MIDI clips.
//!
//! Nothing new is saved in the session. A **pattern** is a set of MIDI clips with the same name ("Pattern 1",
//! "Pattern 2", …), at most one per bar position on each MIDI or instrument track. A lit **step** is a note that
//! starts on that sixteenth. Every clip of a pattern on a track carries the same notes: changing a step changes
//! all of them, so every copy of a pattern in the song follows. Because patterns are plain MIDI clips, the MIDI
//! editor, the mixer, bouncing and MIDI export all work on them unchanged.
//!
//! **Rows** (channels): a track playing the Drum Synth gives one row per drum (Kick, Clap, Snare, Closed Hat,
//! Open Hat); any other MIDI or instrument track gives one row on middle C.
use super::{CommandSpec, always, bad, has_tracks, i64_or, str_param, track_param};
use crate::{Engine, Result, cmd};
use serde_json::{Value, json};
use soundcraft_midi::{Note, Sequence};
use soundcraft_model::{Clip, ClipContent, ClipId, Session, TrackId};
use soundcraft_time::{Range, Samples, TICKS_PER_QUARTER};

/// One step: a sixteenth note.
pub const STEP_TICKS: i64 = TICKS_PER_QUARTER / 4;
/// The Drum Synth's rows, on its General-MIDI-style note map.
pub const DRUM_ROWS: [(&str, u8); 5] = [("Kick", 36), ("Clap", 39), ("Snare", 38), ("Closed Hat", 42), ("Open Hat", 46)];
/// The note a melodic channel's steps play.
pub const MELODIC_PITCH: u8 = 60;
const MAX_STEPS: i64 = 64;
const PREFIX: &str = "Pattern ";

pub fn specs() -> Vec<CommandSpec> {
    vec![
        cmd!(query "rack.state", "Step Sequencer", [], None, "{pattern?}: the patterns, the rows and the chosen pattern's steps (velocity per step, 0 = off)", always, state),
        cmd!(
            "rack.step",
            "Toggle Step",
            [],
            None,
            "{pattern, track, pitch, step, on?, velocity?: 100}: lights (or clears) one step of a pattern",
            has_tracks,
            step
        ),
        cmd!("rack.velocity", "Step Velocity", [], None, "{pattern, track, pitch, step, velocity}", has_tracks, velocity),
        cmd!(query "rack.new_pattern", "New Pattern", [], None, "{}: the next free pattern name (it appears once a step is lit)", always, new_pattern),
        cmd!(
            "rack.place",
            "Place Pattern",
            [],
            None,
            "{pattern, at?: samples (default: the bar at the playhead)}: puts a linked copy of the pattern in the song",
            has_tracks,
            place
        ),
        cmd!("rack.clear", "Clear Pattern", [], None, "{pattern}: clears every step of a pattern (its clips stay, empty)", has_tracks, clear),
        cmd!(
            "rack.add_kit",
            "Add Drum Kit",
            [],
            None,
            "{name?: Drums}: a new instrument track playing the Drum Synth, ready for the Step Sequencer",
            always,
            add_kit
        ),
    ]
}

// ---------- reading ----------

#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub track: TrackId,
    pub pitch: u8,
    pub name: String,
}

fn is_drums(s: &Session, t: TrackId) -> bool {
    s.track(t).and_then(|t| t.instrument.as_ref()).is_some_and(|i| i.plugin == "drum_synth")
}

/// The Step Sequencer's rows, in track order.
pub fn rows(s: &Session) -> Vec<Row> {
    let mut out = Vec::new();
    for t in &s.tracks {
        if !t.kind.is_midi() {
            continue;
        }
        if is_drums(s, t.id) {
            for (n, p) in DRUM_ROWS {
                out.push(Row { track: t.id, pitch: p, name: format!("{n} ({})", t.name) });
            }
        } else {
            out.push(Row { track: t.id, pitch: MELODIC_PITCH, name: t.name.clone() });
        }
    }
    out
}

fn pattern_number(name: &str) -> Option<u32> {
    name.strip_prefix(PREFIX).and_then(|n| n.trim().parse().ok())
}

/// Every pattern in the song, by number.
pub fn patterns(s: &Session) -> Vec<String> {
    let mut v: Vec<(u32, String)> = Vec::new();
    for t in s.tracks.iter().filter(|t| t.kind.is_midi()) {
        for c in t.playlist().map(|p| p.clips.as_slice()).unwrap_or_default() {
            if let (Some(n), ClipContent::Midi { .. }) = (pattern_number(&c.name), &c.content)
                && !v.iter().any(|(m, _)| *m == n)
            {
                v.push((n, c.name.clone()));
            }
        }
    }
    v.sort();
    v.into_iter().map(|(_, n)| n).collect()
}

/// The pattern's clips on one track, earliest first.
fn instances<'a>(s: &'a Session, track: TrackId, name: &str) -> Vec<&'a Clip> {
    let mut v: Vec<&Clip> = s
        .track(track)
        .and_then(|t| t.playlist())
        .map(|p| p.clips.iter().filter(|c| c.name == name && matches!(c.content, ClipContent::Midi { .. })).collect())
        .unwrap_or_default();
    v.sort_by_key(|c| c.start);
    v
}

fn sequence(c: &Clip) -> Option<&Sequence> {
    match &c.content {
        ClipContent::Midi { sequence } => Some(sequence),
        _ => None,
    }
}

fn clip_ticks(s: &Session, c: &Clip) -> i64 {
    let a = s.tempo.samples_to_ticks(c.start, s.sample_rate);
    let b = s.tempo.samples_to_ticks(c.start + c.length, s.sample_rate);
    (b - a).max(STEP_TICKS)
}

/// How many steps a pattern has: its first clip's length in sixteenths (16 in a 4/4 bar).
fn steps_of(s: &Session, name: &str) -> i64 {
    for t in s.tracks.iter().filter(|t| t.kind.is_midi()) {
        if let Some(c) = instances(s, t.id, name).first() {
            return (clip_ticks(s, c) / STEP_TICKS).clamp(1, MAX_STEPS);
        }
    }
    let m = s.tempo.meter_at_tick(0);
    (m.ticks_per_bar() / STEP_TICKS).clamp(1, MAX_STEPS)
}

/// The note that lights `step` on `pitch`, if any: one starting within half a step of it.
fn find(seq: &Sequence, pitch: u8, step: i64) -> Option<usize> {
    let at = step * STEP_TICKS;
    seq.notes.iter().position(|n| n.pitch == pitch && (n.start - at).abs() < STEP_TICKS / 2)
}

/// Velocity per step (0 = off) for each row.
pub fn grid(s: &Session, name: &str) -> (i64, Vec<(Row, Vec<u8>)>) {
    let steps = steps_of(s, name);
    let out = rows(s)
        .into_iter()
        .map(|r| {
            let home = instances(s, r.track, name).first().and_then(|c| sequence(c)).cloned().unwrap_or_default();
            let cells = (0..steps).map(|i| find(&home, r.pitch, i).map(|k| home.notes[k].velocity).unwrap_or(0)).collect();
            (r, cells)
        })
        .collect();
    (steps, out)
}

fn state(e: &mut Engine, p: &Value) -> Result<Value> {
    let s = e.session();
    let pats = patterns(s);
    let name = str_param(p, "pattern").map(str::to_string).or_else(|| pats.first().cloned()).unwrap_or_else(|| format!("{PREFIX}1"));
    let (steps, g) = grid(s, &name);
    let rows: Vec<Value> = g.into_iter().map(|(r, cells)| json!({"track": r.track, "pitch": r.pitch, "name": r.name, "steps": cells})).collect();
    Ok(json!({"patterns": pats, "pattern": name, "steps": steps, "rows": rows}))
}

// ---------- editing ----------

fn need_pattern<'a>(p: &'a Value, cmd: &str) -> Result<&'a str> {
    let n = str_param(p, "pattern").ok_or_else(|| bad(cmd, "`pattern` required"))?;
    if pattern_number(n).is_none() {
        return Err(bad(cmd, "a pattern is named \"Pattern <number>\""));
    }
    Ok(n)
}

fn need_track(e: &Engine, p: &Value, cmd: &str) -> Result<TrackId> {
    let t = track_param(e, cmd, p, "track")?.ok_or_else(|| bad(cmd, "`track` required"))?;
    if !e.session().track(t).is_some_and(|x| x.kind.is_midi()) {
        return Err(bad(cmd, "not a MIDI or instrument track"));
    }
    Ok(t)
}

/// The bar that holds `at`: (start, end) in samples.
fn bar_at(s: &Session, at: Samples) -> Range {
    let tick = s.tempo.samples_to_ticks(at.max(0), s.sample_rate);
    let bar = s.tempo.bar_beat_at_tick(tick).bar;
    let a = s.tempo.tick_to_samples(s.tempo.bar_start_tick(bar), s.sample_rate);
    let b = s.tempo.tick_to_samples(s.tempo.bar_start_tick(bar + 1), s.sample_rate);
    Range::new(a, b.max(a + 1))
}

/// Makes sure `track` has the pattern's clips: where the pattern already sits on other tracks, or else one bar at
/// the playhead. Returns the clips on the track.
fn ensure_clips(e: &mut Engine, track: TrackId, name: &str) -> Vec<ClipId> {
    let have: Vec<ClipId> = instances(e.session(), track, name).iter().map(|c| c.id).collect();
    if !have.is_empty() {
        return have;
    }
    let s = e.session();
    let mut spots: Vec<Range> = Vec::new();
    for t in s.tracks.iter().filter(|t| t.kind.is_midi() && t.id != track) {
        for c in instances(s, t.id, name) {
            let r = Range::new(c.start, c.start + c.length);
            if !spots.contains(&r) {
                spots.push(r);
            }
        }
    }
    if spots.is_empty() {
        spots.push(bar_at(s, s.edit.playhead));
    }
    let s = e.session_mut();
    let mut ids = Vec::new();
    for r in spots {
        let id = s.new_clip_id();
        crate::edit::place_clip(s, track, Clip::midi(id, name, r.start, r.len(), Sequence::default()));
        ids.push(id);
    }
    ids
}

/// Changes the pattern's notes on one track (its first clip), then gives every clip of it the same notes.
fn edit_track(e: &mut Engine, track: TrackId, name: &str, f: impl FnOnce(&mut Sequence)) {
    let ids = ensure_clips(e, track, name);
    let Some(first) = instances(e.session(), track, name).first().map(|c| c.id) else { return };
    let mut seq = e.session().find_clip(first).and_then(|(_, c)| sequence(c)).cloned().unwrap_or_default();
    f(&mut seq);
    seq.sort();
    let s = e.session_mut();
    for id in ids {
        if let Some(c) = s.find_clip_mut(id) {
            c.content = ClipContent::Midi { sequence: seq.clone() };
        }
    }
}

fn step_args(e: &Engine, p: &Value, cmd: &str) -> Result<(String, TrackId, u8, i64)> {
    let name = need_pattern(p, cmd)?.to_string();
    let t = need_track(e, p, cmd)?;
    let pitch = u8::try_from(p.get("pitch").and_then(Value::as_u64).ok_or_else(|| bad(cmd, "`pitch` required"))?.min(127)).unwrap_or(60);
    let step = p.get("step").and_then(Value::as_i64).ok_or_else(|| bad(cmd, "`step` required"))?;
    if !(0..MAX_STEPS).contains(&step) {
        return Err(bad(cmd, "`step` out of range"));
    }
    Ok((name, t, pitch, step))
}

fn step(e: &mut Engine, p: &Value) -> Result<Value> {
    let (name, t, pitch, step) = step_args(e, p, "rack.step")?;
    let vel = i64_or(p, "velocity", 100).clamp(1, 127) as u8;
    let want = p.get("on").and_then(Value::as_bool);
    let mut lit = false;
    edit_track(e, t, &name, |seq| match (find(seq, pitch, step), want) {
        (Some(i), Some(false) | None) => {
            seq.notes.remove(i);
        }
        (Some(_), Some(true)) => lit = true,
        (None, Some(false)) => {}
        (None, _) => {
            seq.notes.push(Note { pitch, velocity: vel, release_velocity: 64, channel: 0, start: step * STEP_TICKS, length: STEP_TICKS });
            lit = true;
        }
    });
    Ok(json!({"pattern": name, "track": t, "pitch": pitch, "step": step, "on": lit}))
}

fn velocity(e: &mut Engine, p: &Value) -> Result<Value> {
    let (name, t, pitch, step) = step_args(e, p, "rack.velocity")?;
    let vel = p.get("velocity").and_then(Value::as_i64).ok_or_else(|| bad("rack.velocity", "`velocity` required"))?.clamp(1, 127) as u8;
    let mut found = false;
    edit_track(e, t, &name, |seq| {
        if let Some(i) = find(seq, pitch, step) {
            seq.notes[i].velocity = vel;
            found = true;
        }
    });
    if !found {
        return Err(bad("rack.velocity", "that step isn't lit"));
    }
    Ok(json!({"velocity": vel}))
}

fn new_pattern(e: &mut Engine, _: &Value) -> Result<Value> {
    let n = patterns(e.session()).iter().filter_map(|p| pattern_number(p)).max().unwrap_or(0) + 1;
    Ok(json!({"pattern": format!("{PREFIX}{n}")}))
}

fn place(e: &mut Engine, p: &Value) -> Result<Value> {
    let name = need_pattern(p, "rack.place")?.to_string();
    let s = e.session();
    let at = p.get("at").and_then(Value::as_i64).unwrap_or(s.edit.playhead);
    let bar = bar_at(s, at);
    let homes: Vec<(TrackId, Clip)> =
        s.tracks.iter().filter(|t| t.kind.is_midi()).filter_map(|t| instances(s, t.id, &name).first().map(|c| (t.id, (*c).clone()))).collect();
    if homes.is_empty() {
        return Err(bad("rack.place", "that pattern has no steps yet"));
    }
    let s = e.session_mut();
    let mut placed = Vec::new();
    for (t, mut c) in homes {
        c.id = s.new_clip_id();
        c.start = bar.start;
        placed.push(c.id);
        crate::edit::place_clip(s, t, c);
    }
    Ok(json!({"pattern": name, "at": bar.start, "clips": placed}))
}

fn clear(e: &mut Engine, p: &Value) -> Result<Value> {
    let name = need_pattern(p, "rack.clear")?.to_string();
    let s = e.session_mut();
    let mut n = 0;
    for t in s.tracks.iter_mut().filter(|t| t.kind.is_midi()) {
        if let Some(pl) = t.playlist_mut() {
            for c in pl.clips.iter_mut().filter(|c| c.name == name) {
                if let ClipContent::Midi { sequence } = &mut c.content {
                    sequence.notes.clear();
                    n += 1;
                }
            }
        }
    }
    Ok(json!({"cleared": n}))
}

fn add_kit(e: &mut Engine, p: &Value) -> Result<Value> {
    let name = str_param(p, "name").unwrap_or("Drums");
    let r = super::track::new_track(e, &json!({"kind": "instrument", "instrument": "drum_synth", "name": name, "format": "stereo"}))?;
    Ok(json!({"tracks": r.get("tracks").cloned().unwrap_or(Value::Null)}))
}

#[cfg(test)]
mod tests {
    use crate::Engine;
    use serde_json::{Value, json};

    fn kit() -> (Engine, Value) {
        let mut e = Engine::new(soundcraft_model::Session::default());
        let t = e.execute("rack.add_kit", &json!({})).unwrap()["tracks"][0].clone();
        (e, t)
    }

    #[test]
    fn a_drum_kit_gives_five_rows_and_a_16_step_bar() {
        let (mut e, _) = kit();
        let s = e.execute("rack.state", &json!({})).unwrap();
        assert_eq!(s["rows"].as_array().unwrap().len(), 5);
        assert_eq!(s["steps"], 16);
        assert_eq!(s["pattern"], "Pattern 1");
        assert!(s["patterns"].as_array().unwrap().is_empty());
    }

    #[test]
    fn steps_light_and_clear_and_become_notes() {
        let (mut e, t) = kit();
        for step in [0, 4, 8, 12] {
            let r = e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 36, "step": step})).unwrap();
            assert_eq!(r["on"], true);
        }
        e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 38, "step": 4, "velocity": 90})).unwrap();
        let s = e.execute("rack.state", &json!({"pattern": "Pattern 1"})).unwrap();
        assert_eq!(s["patterns"], json!(["Pattern 1"]));
        let kick: Vec<u64> = s["rows"][0]["steps"].as_array().unwrap().iter().map(|v| v.as_u64().unwrap()).collect();
        assert_eq!(kick.iter().filter(|v| **v > 0).count(), 4);
        assert_eq!(kick[4], 100);
        assert_eq!(s["rows"][2]["steps"][4], 90, "snare row");
        // toggling again clears it
        let r = e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 36, "step": 4})).unwrap();
        assert_eq!(r["on"], false);
        let s = e.execute("rack.state", &json!({"pattern": "Pattern 1"})).unwrap();
        assert_eq!(s["rows"][0]["steps"][4], 0);
        // on: true never clears
        e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 36, "step": 0, "on": true})).unwrap();
        let s = e.execute("rack.state", &json!({"pattern": "Pattern 1"})).unwrap();
        assert_eq!(s["rows"][0]["steps"][0], 100);
    }

    #[test]
    fn placed_copies_stay_linked_and_undo_works() {
        let (mut e, t) = kit();
        e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 36, "step": 0})).unwrap();
        let bar2 = {
            let s = e.session();
            s.tempo.tick_to_samples(s.tempo.bar_start_tick(2), s.sample_rate)
        };
        let r = e.execute("rack.place", &json!({"pattern": "Pattern 1", "at": bar2 + 10})).unwrap();
        assert_eq!(r["at"], bar2, "snaps to the bar");
        // a change after placing reaches both copies
        e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 42, "step": 2})).unwrap();
        let notes: Vec<usize> = e
            .session()
            .tracks
            .iter()
            .flat_map(|tr| tr.playlist().map(|p| p.clips.clone()).unwrap_or_default())
            .filter(|c| c.name == "Pattern 1")
            .map(|c| match c.content {
                soundcraft_model::ClipContent::Midi { sequence } => sequence.notes.len(),
                _ => 0,
            })
            .collect();
        assert_eq!(notes, vec![2, 2]);
        e.execute("edit.undo", &json!({})).unwrap();
        let s = e.execute("rack.state", &json!({"pattern": "Pattern 1"})).unwrap();
        assert_eq!(s["rows"][3]["steps"][2], 0, "undo takes the hat back off");
    }

    #[test]
    fn new_pattern_counts_up_and_melodic_tracks_get_one_row() {
        let (mut e, t) = kit();
        assert_eq!(e.execute("rack.new_pattern", &json!({})).unwrap()["pattern"], "Pattern 1");
        e.execute("rack.step", &json!({"pattern": "Pattern 1", "track": t, "pitch": 36, "step": 0})).unwrap();
        assert_eq!(e.execute("rack.new_pattern", &json!({})).unwrap()["pattern"], "Pattern 2");
        e.execute("track.new", &json!({"kind": "instrument", "instrument": "subtractive_synth", "name": "Bass"})).unwrap();
        let s = e.execute("rack.state", &json!({})).unwrap();
        assert_eq!(s["rows"].as_array().unwrap().len(), 6);
        assert_eq!(s["rows"][5]["pitch"], 60);
        assert!(e.execute("rack.step", &json!({"pattern": "Beat", "track": t, "pitch": 36, "step": 0})).is_err());
        assert!(e.execute("rack.place", &json!({"pattern": "Pattern 9"})).is_err());
    }
}
