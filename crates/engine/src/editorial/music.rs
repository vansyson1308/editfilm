//! `editorial.music`: what a piece of music is built of, so that a cut can be made to it on
//! purpose: tempo, beats, bars, sections, energy, and where it could be entered or left.
//!
//! The analysis is [`filmagic_audio_dsp::structure`]. Each part says how sure it is, and what was
//! not found is said to be missing: speech or noise gets no beats, and sections are only `A`, `B`,
//! `A`, never "chorus". It runs as a job like `editorial.inspect`; the last [`KEPT`] analyses are
//! kept, so asking again (for the beats, or as a clip) reads nothing.

use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use filmagic_audio_dsp::structure::{Collector, ENERGY_STEP, MAX_SECONDS, MIN_PULSE, Place, Structure, label_name};
use filmagic_media::SharedSource;
use filmagic_project::{ClipId, TrackItem};

use super::inspect::{Footage, Jobs, Line, STOPPED, cancelled, id_p, range_p, say};
use super::{CommandSpec, ItemId, Result, Session, Tick, Value, bad, flag_p, fnv, json, only, round3, secs, short, spec};
use crate::EngineError;

const CMD: &str = "editorial.music";
const NOTE: &str =
    "measured, not understood: labels say which parts sound alike, not what they are or how they feel. Listen, and write that down with editorial.annotate";
const KEPT: usize = 16;
/// Seconds of sound read at a time.
const PIECE: i64 = 5;
/// Values in the energy curve at most.
const CURVE: usize = 60;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Analyse Music",
        r#"{"item":id | "clip":id (the part of its sound a timeline clip plays),"fromSeconds":f64?,"toSeconds":f64? (media seconds; at most the first 600 s are analysed),"beats":bool=false (list the time of every beat and bar),"wait":bool=false (else long work answers {job,status:"running",resultCommand}) | "job":id} -> {tempo:{bpm,confidence},beats,bars,phrases,sections:[{fromSeconds,toSeconds,energy,label}],energy,entries:[{atSeconds,why}],endings,quietest,loudest}"#,
        music,
        false,
    )]
}

type Kept = (u64, Arc<Structure>);

#[derive(Default)]
pub(super) struct State {
    kept: VecDeque<Kept>,
    jobs: Jobs<Ask, Heard>,
}

const LINE: Line<Ask, Heard> = Line { cmd: CMD, label: "Analyse Music", jobs: |s| &mut s.editorial.music.jobs, report: finished };

pub(super) fn poll(s: &mut Session) {
    LINE.poll(s);
}

#[derive(Clone, Debug, PartialEq)]
struct Ask {
    item: ItemId,
    name: String,
    /// The clip asked about, and what to add to media time for sequence time (None: it does not
    /// play straight through).
    clip: Option<(ClipId, Option<Tick>)>,
    from: Tick,
    to: Tick,
    beats: bool,
    /// The media, its stream and the range.
    key: u64,
}

/// What the work yields.
struct Heard {
    music: Arc<Structure>,
    trouble: Option<String>,
}

/// The item, stream and range of media a call is about.
fn target(s: &Session, p: &Value) -> Result<(ItemId, usize, Option<TrackItem>)> {
    match (id_p(p, "item", CMD)?, id_p(p, "clip", CMD)?) {
        (Some(i), None) => Ok((ItemId(i), 0, None)),
        (None, Some(c)) => {
            let q = s.active_sequence().ok_or(EngineError::NoSequence)?;
            let (_, it) = q.find_item(ClipId(c)).ok_or_else(|| bad(CMD, format!("no clip {c} in the active sequence (sequence.clips lists them)")))?;
            Ok((it.item, it.audio_stream, Some(it.clone())))
        }
        _ => Err(bad(CMD, "need a project `item` or a timeline `clip` (one of them)")),
    }
}

/// What to add to media time to get sequence time, where a clip plays its media as it is.
fn shift(it: &TrackItem) -> Option<Tick> {
    let plain = (it.speed - 1.0).abs() < 1e-9 && !it.reverse && it.frame_hold.is_none() && !it.has_speed_ramp() && !filmagic_render::remix::is_remixed(it);
    plain.then(|| it.start - it.source_in)
}

fn music(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["item", "clip", "fromSeconds", "toSeconds", "beats", "wait", "job"], CMD)?;
    let (wait, beats) = (flag_p(p, "wait", false, CMD)?, flag_p(p, "beats", false, CMD)?);
    if let Some(job) = id_p(p, "job", CMD)? {
        if ["item", "clip"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null())) {
            return Err(bad(CMD, "`job` reads the answer of an earlier call: pass it alone"));
        }
        return LINE.answer(s, job);
    }
    let (item, stream, clip) = target(s, p)?;
    let f = Footage::of(s, item, CMD)?;
    if stream >= f.info.audio_streams.len() {
        return Err(bad(CMD, format!("`{}` has no sound", f.name)));
    }
    let (lo, hi) = clip.as_ref().map_or((f.lo, f.hi), |c| {
        let (a, b) = (c.source_in, c.source_out());
        (a.min(b).max(Tick::ZERO), a.max(b).min(f.hi))
    });
    if hi <= lo {
        return Err(bad(CMD, "the clip plays none of its media"));
    }
    let (from, to, _) = range_p(p, lo, hi, CMD)?;
    // a moment more than is analysed, so that the analysis knows that there was more
    let to = to.min(from + Tick::from_seconds_f64(MAX_SECONDS + 1.0));
    let key = fnv(&[&f.key.to_le_bytes(), &stream.to_le_bytes(), &from.0.to_le_bytes(), &to.0.to_le_bytes()]);
    let ask = Ask { item, name: f.name.clone(), clip: clip.map(|c| (c.id, shift(&c))), from, to, beats, key };
    if let Some(m) = s.editorial.music.kept.iter().find(|k| k.0 == key).map(|k| k.1.clone()) {
        let mut r = report(&ask, &m, None);
        r["cached"] = json!(true);
        return Ok(r);
    }
    let src = f.open(s, CMD)?;
    let rate = f.info.audio_streams.get(stream).map(|a| a.sample_rate).filter(|r| (8_000..=192_000).contains(r)).unwrap_or(48_000);
    let pieces = ((to - from).seconds() / PIECE as f64).ceil() as u64;
    let span = (from, to);
    LINE.start(s, ask, pieces + 1, wait, move |p| listen(&src, stream, rate, span, p))
}

fn listen(src: &SharedSource, stream: usize, rate: u32, (from, to): (Tick, Tick), p: &filmagic_export::Progress) -> std::result::Result<Heard, String> {
    let mut c = Collector::new(rate).ok_or("its sample rate is not supported")?;
    let (start, end) = (from.to_units_floor(i64::from(rate)), to.to_units_floor(i64::from(rate)));
    let mut at = start;
    let mut trouble = None;
    while at < end && !c.full() {
        if cancelled(p) {
            return Err(STOPPED.into());
        }
        let n = (end - at).min(PIECE * i64::from(rate));
        say(p, format!("Listening: {} of {} s", (at - start) / i64::from(rate), (end - start) / i64::from(rate)));
        match src.audio_stream(stream, at, n as usize, rate) {
            Ok(b) => c.push(&b.channels.iter().map(Vec::as_slice).collect::<Vec<_>>()),
            Err(e) if at == start => return Err(format!("the sound cannot be read: {}", short(&e.to_string(), 200))),
            Err(e) => {
                trouble = Some(format!("the sound could be read only up to {} s: {}", secs(Tick::from_units(at, i64::from(rate))), short(&e.to_string(), 200)));
                break;
            }
        }
        at += n;
        p.done.fetch_add(1, Ordering::Relaxed);
    }
    say(p, "Looking for pulse and structure".into());
    let music = Arc::new(c.finish());
    p.done.fetch_add(1, Ordering::Relaxed);
    Ok(Heard { music, trouble })
}

fn finished(s: &mut Session, ask: &Ask, h: Heard) -> Value {
    // what broke off may read better another time
    if h.trouble.is_none() {
        let kept = &mut s.editorial.music.kept;
        kept.retain(|k| k.0 != ask.key);
        kept.push_back((ask.key, h.music.clone()));
        while kept.len() > KEPT {
            kept.pop_front();
        }
    }
    report(ask, &h.music, h.trouble)
}

fn round2(x: f32) -> f64 {
    if x.is_finite() { (f64::from(x) * 100.0).round() / 100.0 } else { 0.0 }
}

fn report(ask: &Ask, m: &Structure, trouble: Option<String>) -> Value {
    let zero = ask.from.seconds();
    let at = |t: f64| round3(t + zero);
    let mut notes: Vec<String> = trouble.into_iter().collect();
    if m.truncated {
        notes.push(format!("only the first {MAX_SECONDS:.0} s were analysed; pass `fromSeconds` for the rest"));
    }
    let mut out = json!({
        "status": "done",
        "basis": "measured",
        "item": ask.item.0,
        "name": ask.name,
        "fromSeconds": at(0.0),
        "toSeconds": at(m.seconds),
        "note": NOTE,
    });
    if let Some((clip, shift)) = &ask.clip {
        out["clip"] = json!(clip.0);
        match shift {
            Some(d) => out["addForSequenceSeconds"] = json!(secs(*d)),
            None => notes.push("times are in the media; this clip does not play it straight through at normal speed".into()),
        }
    }
    if m.silent {
        out["silent"] = json!(true);
        notes.push("there is nothing to hear here".into());
        out["notes"] = json!(notes);
        return out;
    }
    pulse(&mut out, &mut notes, ask, m);
    let places = |p: &[Place]| p.iter().map(|p| json!({"atSeconds": at(p.at), "why": p.why})).collect::<Vec<_>>();
    let passage = |p: Option<(f64, f64, f32)>| p.map(|(a, b, e)| json!({"fromSeconds": at(a), "toSeconds": at(b), "energy": round2(e)}));
    let sections: Vec<Value> = m
        .sections
        .iter()
        .map(|x| json!({"fromSeconds": at(x.from), "toSeconds": at(x.to), "energy": round2(x.energy), "label": label_name(x.label)}))
        .collect();
    let per = m.energy.len().div_ceil(CURVE).max(1);
    let curve: Vec<f64> = m.energy.chunks(per).map(|c| round2(c.iter().sum::<f32>() / c.len().max(1) as f32)).collect();
    out["sections"] = json!(sections);
    out["energy"] =
        json!({"everySeconds": round3(per as f64 * ENERGY_STEP), "values": curve, "scale": "0 is 30 dB or more under the loudest passage, 1 is the loudest"});
    out["entries"] = json!(places(&m.entries));
    out["endings"] = json!(places(&m.endings));
    out["quietest"] = json!(passage(m.quietest));
    out["loudest"] = json!(passage(m.loudest));
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    out
}

/// Tempo, beats, bars and phrases, or that there are none.
fn pulse(out: &mut Value, notes: &mut Vec<String>, ask: &Ask, m: &Structure) {
    let zero = ask.from.seconds();
    let list = |t: &[f64]| t.iter().map(|t| round3(t + zero)).collect::<Vec<f64>>();
    let steady = m.pulse >= MIN_PULSE && !m.beats.is_empty();
    out["tempo"] = json!({"bpm": m.bpm.filter(|_| steady).map(|b| (b * 10.0).round() / 10.0), "confidence": round2(m.pulse)});
    if !steady {
        notes.push(
            "no steady pulse found (speech, noise, free time, or too little of it): there is no beat to cut on; use the sections, entries and endings".into(),
        );
        return;
    }
    notes.push("the tempo may be felt at half or double this".into());
    out["beats"] = json!({"count": m.beats.len(), "firstSeconds": m.beats.first().map(|t| round3(t + zero))});
    if ask.beats {
        out["beats"]["atSeconds"] = json!(list(&m.beats));
    }
    let Some(bars) = &m.meter else {
        notes.push("no beat stands out as the first of a bar: bars and phrases are not known".into());
        return;
    };
    out["bars"] = json!({
        "beatsPerBar": bars.beats_per_bar,
        "confidence": round2(bars.confidence),
        "count": bars.downbeats.len(),
        "firstSeconds": bars.downbeats.first().map(|t| round3(t + zero)),
    });
    if ask.beats {
        out["bars"]["atSeconds"] = json!(list(&bars.downbeats));
    }
    out["phrases"] = json!({"bars": 4, "assumed": true, "atSeconds": list(&m.phrases)});
}

#[cfg(test)]
#[path = "music_tests.rs"]
mod tests;
