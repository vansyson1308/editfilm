//! Whether what is protected can be seen and heard whole in a cut as it is now, whatever was done
//! to it: by a plan, by a treatment or by hand.
//!
//! Measured on the clips, not on the picture: a mask, a grade to black or an effect that mangles a
//! voice is not noticed here. That is what looking and listening are for.

use filmagic_project::editorial::{Editorial, Moment, Span};
use filmagic_project::essential::AudioType;
use filmagic_project::{ItemKind, Sequence, Track, TrackItem};
use filmagic_time::Tick;
use serde_json::{Value, json};

use crate::Session;

/// Sound at or below this is not heard as what it is.
const UNHEARD_DB: f64 = -24.0;
/// Music this much under its own level gives way.
const GIVES_WAY_DB: f64 = 3.0;

/// The level a clip is set to at a sequence time, in dB: its gain and its volume.
fn level(it: &TrackItem, t: Tick) -> f64 {
    let v = it.effect("volume").filter(|e| e.enabled).and_then(|e| e.param("level")).and_then(|p| p.value_at(it.source_time_at(t)).as_f64());
    it.gain_db + v.unwrap_or(0.0)
}

/// Three times inside a stretch, away from its edges, where levels are on their way.
fn inside(s: Span) -> [Tick; 3] {
    let q = s.len().0 / 4;
    [1, 2, 3].map(|i| Tick(s.from.0.saturating_add(q.saturating_mul(i))))
}

fn common(it: &TrackItem, at: Span) -> Option<Span> {
    let s = Span::new(it.start.max(at.from), it.end().min(at.to));
    (!s.is_empty()).then_some(s)
}

/// Whether a clip is lowered, or silent, for the whole of a stretch.
pub(super) fn gives_way(it: &TrackItem, at: Span) -> bool {
    let Some(at) = common(it, at) else { return true };
    let own = it.effect("volume").and_then(|e| e.param("level")).map_or(0.0, |p| {
        let keys = p.keyframes.iter().filter_map(|k| k.value.as_f64());
        keys.chain(p.value.as_f64()).fold(f64::NEG_INFINITY, f64::max)
    });
    let limit = (it.gain_db + own - GIVES_WAY_DB).max(UNHEARD_DB);
    it.essential.as_ref().is_some_and(|e| e.mute) || inside(at).iter().all(|t| level(it, *t) <= limit)
}

/// The tracks that are heard.
fn heard_tracks(q: &Sequence) -> impl Iterator<Item = &Track> {
    let solo = q.audio_tracks.iter().any(|t| t.solo);
    q.audio_tracks.iter().filter(move |t| !t.muted && t.enabled && (t.solo || !solo))
}

/// Where a clip plays the whole of a moment at its own speed.
fn plays(s: &Session, it: &TrackItem, m: &Moment, slack: Tick) -> Option<Span> {
    let shows = Span::new(it.source_in, it.source_in + it.duration);
    let same = || s.project.resolve_media(it.item).map(|x| x.0) == s.project.resolve_media(m.item).map(|x| x.0);
    (it.enabled && it.speed == 1.0 && !it.reverse && it.frame_hold.is_none() && shows.covers(&m.span, slack) && same()).then(|| {
        let from = (it.start + (m.span.from - it.source_in)).max(it.start);
        Span::new(from, (from + m.span.len()).min(it.end()))
    })
}

/// What stands in the way of seeing a moment, or nothing.
fn unseen(s: &Session, q: &Sequence, m: &Moment, slack: Tick) -> Option<&'static str> {
    let on = |t: &&Track| t.enabled && !t.muted;
    let mut why = Some("its picture is not whole in the cut");
    for (i, t) in q.video_tracks.iter().enumerate().filter(|x| on(&x.1)) {
        for at in t.items.iter().filter_map(|it| plays(s, it, m, slack)) {
            // titles and adjustment layers lie over a picture without hiding it
            let hides = |it: &TrackItem| {
                it.enabled
                    && common(it, at).is_some_and(|c| c.len() > slack)
                    && !matches!(s.project.item(it.item).map(|p| &p.kind), Some(ItemKind::Graphic { .. } | ItemKind::AdjustmentLayer { .. }))
            };
            if !q.video_tracks.iter().skip(i + 1).filter(on).any(|t| t.items.iter().any(hides)) {
                return None;
            }
            why = Some("another picture lies over it");
        }
    }
    why
}

/// What stands in the way of hearing a moment, or nothing.
fn unheard(s: &Session, q: &Sequence, m: &Moment, slack: Tick) -> Option<&'static str> {
    let mut why = Some("its sound is not whole in the cut");
    for t in heard_tracks(q) {
        for (it, at) in t.items.iter().filter_map(|it| plays(s, it, m, slack).map(|at| (it, at))) {
            if it.essential.as_ref().is_some_and(|e| e.mute) || inside(at).iter().any(|x| level(it, *x) <= UNHEARD_DB) {
                why = Some("its sound is turned down");
                continue;
            }
            let over = |o: &TrackItem| {
                let kind = o.essential.as_ref().map(|e| e.kind);
                // speech and room tone under it belong to the scene; other sound has to give way
                let foreign = matches!(kind, Some(AudioType::Music | AudioType::Sfx)) || (kind.is_none() && o.item != it.item);
                foreign && o.enabled && common(o, at).is_some_and(|c| c.len() > slack) && !gives_way(o, at)
            };
            if !heard_tracks(q).any(|t| t.items.iter().any(over)) {
                return None;
            }
            why = Some("other sound plays over it without giving way");
        }
    }
    why
}

/// How each protected moment stands in a cut.
pub(super) fn protected_in(s: &Session, b: &Editorial, q: &Sequence) -> Vec<Value> {
    let slack = q.frame_rate().frame_duration() + Tick(1);
    b.moments
        .iter()
        .filter_map(|m| m.protect.as_ref().map(|p| (m, p)))
        .map(|(m, p)| {
            let (eye, ear) = (unseen(s, q, m, slack), unheard(s, q, m, slack));
            let why: Vec<&str> = eye.filter(|_| p.picture).into_iter().chain(ear.filter(|_| p.sound)).collect();
            let mut out = json!({"moment": m.id, "title": m.title, "pictureWhole": eye.is_none(), "soundWhole": ear.is_none(), "ok": why.is_empty()});
            if !why.is_empty() {
                out["why"] = json!(why);
            }
            out
        })
        .collect()
}
