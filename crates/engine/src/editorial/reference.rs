//! What a finished edit does, measured, for somebody who wants "something like this":
//! `editorial.reference`.
//!
//! A reference is a sequence of the project, or a finished film imported as media (then only what
//! its picture gives away can be measured: the cuts `media.sourceCuts` found, and speech in a short
//! one). The answer keeps apart what can be carried over, tendencies with a question for the new
//! film, and what cannot: its shots, its music, its story. It is made of measurements. Why the
//! reference works, and what it does to a viewer, is for whoever watches it to say.

use std::collections::BTreeMap;

use filmagic_project::graphic::TEXT_LAYER;
use filmagic_project::{AudioType, ClipId, ItemId, ItemKind, Project, Sequence, TrackItem};
use filmagic_time::Tick;
use serde_json::{Value, json};

use super::{Span, covered, guided, only, round3, secs, short, spec};
use crate::commands::{CommandSpec, bad};
use crate::story::{Shot, cut_manner, shots};
use crate::{EngineError, Result, Session};

const CMD: &str = "editorial.reference";
/// Fewest shots a tendency is read from.
const FEW_SHOTS: usize = 6;
/// Longest sound listened to for speech in one call, seconds.
const MAX_LISTEN: f64 = 180.0;
/// Cuts looked at one by one, times the clips each look goes through.
const MAX_CUT_WORK: usize = 20_000_000;
const MAX_CUTS: usize = 5000;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Measure a Reference Edit",
        r#"{"sequence":id? (default: the active one) | "item":id (a finished film imported as media: run media.sourceCuts {"item","wait":true} first),"compareWith":sequence id?} -> {reference,complete,profile:{shots,cuts,shotSeconds,quarters,cutting,titles,sound},transferable:[{tendency,question}],notTransferable,comparison?,notes} (measurements only; nothing here says why it works)"#,
        reference,
        false,
    )]
}

/// One edit, measured. `None`: could not be known; a note says why.
#[derive(Default)]
struct Style {
    of: Value,
    /// Where it begins, and each shot's start and end.
    shots: Vec<Span>,
    /// All of it was measured.
    complete: bool,
    cutting: Option<Cutting>,
    titles: Option<Titles>,
    music: Option<f64>,
    speech: Option<f64>,
    soundless: Option<f64>,
    notes: Vec<String>,
}

/// How the cuts are made.
#[derive(Default)]
struct Cutting {
    cuts: usize,
    /// Cuts looked at: evenly spread when there are too many.
    measured: usize,
    /// Cuts whose picture has sound of its own to split.
    with_sound: usize,
    split: usize,
    transitions: BTreeMap<String, usize>,
    opens_with: Option<String>,
    ends_with: Option<String>,
}

#[derive(Default)]
struct Titles {
    count: usize,
    characters: usize,
    /// Median time on screen, seconds, and median characters to read a second.
    seconds: Option<f64>,
    rate: Option<f64>,
    captions: usize,
}

fn share(n: usize, of: usize) -> Option<f64> {
    (of > 0).then(|| round3(n as f64 / of as f64))
}

/// The value `q` of the way through `v`, sorted.
fn quantile(v: &mut [f64], q: f64) -> Option<f64> {
    v.sort_by(f64::total_cmp);
    let at = q.clamp(0.0, 1.0) * v.len().checked_sub(1)? as f64;
    let (lo, hi) = (*v.get(at.floor() as usize)?, *v.get(at.ceil() as usize)?);
    Some(lo + (hi - lo) * at.fract())
}

fn mean(v: &[f64]) -> Option<f64> {
    (!v.is_empty()).then(|| v.iter().sum::<f64>() / v.len() as f64)
}

/// A stretch of the film: a quarter of its length.
struct Quarter {
    from: f64,
    to: f64,
    cuts: usize,
    /// Mean length of the shots that begin in it.
    mean: Option<f64>,
}

impl Style {
    fn whole(&self) -> Option<Span> {
        Some(Span::new(self.shots.first()?.from, self.shots.last()?.to))
    }

    fn lengths(&self) -> Vec<f64> {
        self.shots.iter().map(|s| s.len().seconds()).collect()
    }

    fn quarters(&self) -> Vec<Quarter> {
        let Some(w) = self.whole() else { return Vec::new() };
        let part = w.len().seconds() / 4.0;
        let place = |s: &Span| if part > 0.0 { (((s.from - w.from).seconds() / part + 1e-6) as usize).min(3) } else { 0 };
        (0..4)
            .map(|k| {
                let mine: Vec<f64> = self.shots.iter().filter(|s| place(s) == k).map(|s| s.len().seconds()).collect();
                let from = w.from.seconds() + part * k as f64;
                Quarter { from, to: from + part, cuts: mine.len() - usize::from(k == 0 && !mine.is_empty()), mean: mean(&mine) }
            })
            .collect()
    }

    fn json(&self) -> Value {
        let mut lengths = self.lengths();
        let r = filmagic_render::story::rhythm(&lengths);
        let extreme = |longest: bool| {
            let by = |a: &&Span, b: &&Span| a.len().cmp(&b.len());
            // the first of equals, either way
            let s = if longest { self.shots.iter().rev().max_by(by) } else { self.shots.iter().min_by(by) };
            s.map(|s| json!({"seconds": secs(s.len()), "atSeconds": secs(s.from)}))
        };
        let quarters: Vec<Value> = self
            .quarters()
            .iter()
            .enumerate()
            .map(|(i, q)| {
                let minutes = (q.to - q.from) / 60.0;
                json!({
                    "quarter": i + 1, "fromSeconds": round3(q.from), "toSeconds": round3(q.to), "cuts": q.cuts,
                    "cutsPerMinute": if minutes > 0.0 { round3(q.cuts as f64 / minutes) } else { 0.0 },
                    "averageShotSeconds": q.mean.map(round3),
                })
            })
            .collect();
        json!({
            "seconds": self.whole().map(|w| secs(w.len())),
            "shots": self.shots.len(),
            "cuts": r.cuts,
            "cutsPerMinute": round3(r.cuts_per_minute),
            "shotSeconds": {
                "average": round3(r.mean), "median": round3(r.median), "variation": round3(r.variation),
                "middleHalf": [quantile(&mut lengths, 0.25).map(round3), quantile(&mut lengths, 0.75).map(round3)],
                "shortest": extreme(false), "longest": extreme(true),
                "first": self.shots.first().map(|s| secs(s.len())), "last": self.shots.last().map(|s| secs(s.len())),
            },
            "quarters": quarters,
            "cutting": self.cutting.as_ref().map(Cutting::json),
            "titles": self.titles.as_ref().map(Titles::json),
            "sound": {"musicShare": self.music, "speechShare": self.speech, "withoutSoundShare": self.soundless},
        })
    }

    /// The figures two edits are set side by side on, by name.
    fn figures(&self) -> Vec<(&'static str, Option<f64>)> {
        let r = filmagic_render::story::rhythm(&self.lengths());
        let q = self.quarters();
        let minutes = self.whole().map(|w| w.len().seconds() / 60.0).filter(|m| *m > 0.0);
        let c = self.cutting.as_ref();
        vec![
            ("seconds", self.whole().map(|w| w.len().seconds())),
            ("shots", Some(self.shots.len() as f64)),
            ("cutsPerMinute", Some(r.cuts_per_minute)),
            ("averageShotSeconds", Some(r.mean)),
            ("medianShotSeconds", Some(r.median)),
            ("variation", Some(r.variation)),
            ("openingShotSeconds", q.first().and_then(|q| q.mean)),
            ("endingShotSeconds", q.last().and_then(|q| q.mean)),
            ("splitShare", c.and_then(Cutting::split_share)),
            ("transitionShare", c.and_then(Cutting::transition_share)),
            ("titlesPerMinute", self.titles.as_ref().zip(minutes).map(|(t, m)| t.count as f64 / m)),
            ("musicShare", self.music),
            ("speechShare", self.speech),
            ("withoutSoundShare", self.soundless),
        ]
    }
}

impl Cutting {
    fn split_share(&self) -> Option<f64> {
        share(self.split, self.with_sound)
    }
    fn transition_share(&self) -> Option<f64> {
        share(self.transitions.values().sum(), self.measured)
    }
    fn json(&self) -> Value {
        json!({
            "cuts": self.cuts, "measuredCuts": self.measured, "cutsWithOwnSound": self.with_sound,
            "splitEdits": self.split, "splitShare": self.split_share(),
            "transitions": self.transitions, "transitionShare": self.transition_share(),
            "opensWith": self.opens_with, "endsWith": self.ends_with,
        })
    }
}

impl Titles {
    fn json(&self) -> Value {
        json!({
            "count": self.count, "characters": self.characters, "medianSeconds": self.seconds.map(round3),
            "charactersPerSecond": self.rate.map(round3), "captions": self.captions,
        })
    }
}

// ---------- a sequence ----------

fn clips(q: &Sequence) -> usize {
    q.all_tracks().map(|t| t.items.len() + t.transitions.len()).sum()
}

fn cutting(q: &Sequence, all: &[Shot]) -> Cutting {
    let cuts = all.len().saturating_sub(1);
    let most = (MAX_CUT_WORK / clips(q).max(1)).clamp(1, MAX_CUTS);
    let mut out = Cutting { cuts, ..Default::default() };
    for w in all.windows(2).step_by(cuts.div_ceil(most).max(1)) {
        let (Some(a), Some(b)) = (w.first(), w.get(1)) else { continue };
        let (sound, transition) = cut_manner(q, a, b);
        out.measured += 1;
        out.with_sound += usize::from(sound.is_some());
        out.split += usize::from(matches!(sound, Some("L" | "J" | "L+J")));
        if let Some(t) = transition {
            *out.transitions.entry(short(&t, 60)).or_default() += 1;
        }
    }
    let edge = |clip: Option<ClipId>, opening: bool| {
        let mut on = q.video_tracks.iter().filter(|t| t.enabled).flat_map(|t| t.transitions.iter());
        on.find(|x| clip.is_some() && if opening { x.to == clip && x.from.is_none() } else { x.from == clip && x.to.is_none() })
            .map(|x| short(&x.effect.effect, 60))
    };
    out.opens_with = edge(all.first().and_then(|s| s.clip), true);
    out.ends_with = edge(all.last().and_then(|s| s.clip), false);
    out
}

fn titles(p: &Project, q: &Sequence) -> Titles {
    let (mut seconds, mut rates) = (Vec::new(), Vec::new());
    let mut out = Titles { captions: q.caption_tracks.iter().filter(|t| t.enabled).map(|t| t.captions.len()).sum(), ..Default::default() };
    for it in q.video_tracks.iter().filter(|t| t.enabled).flat_map(|t| t.items.iter()).filter(|it| it.enabled && it.duration > Tick::ZERO) {
        if !matches!(p.item(it.item).map(|i| &i.kind), Some(ItemKind::Graphic { .. })) {
            continue;
        }
        let texts = it.effects.iter().filter(|e| e.enabled && e.effect == TEXT_LAYER);
        let n: usize = texts.map(|e| filmagic_project::graphic::text_chars(e, it.effect_time_at(it.start))).sum();
        if n > 0 {
            out.count += 1;
            out.characters = out.characters.saturating_add(n);
            let s = it.duration.seconds();
            seconds.push(s);
            rates.push(n as f64 / s.max(1e-3));
        }
    }
    (out.seconds, out.rate) = (quantile(&mut seconds, 0.5), quantile(&mut rates, 0.5));
    out
}

/// The sound clips that play: on tracks that are heard, themselves on.
fn heard(q: &Sequence) -> Vec<&TrackItem> {
    let solo = q.audio_tracks.iter().any(|t| t.solo);
    let tracks = q.audio_tracks.iter().filter(|t| t.enabled && !t.muted && (!solo || t.solo || t.mixer.solo_safe));
    tracks.flat_map(|t| t.items.iter()).filter(|it| it.enabled && it.duration > Tick::ZERO && !it.essential.as_ref().is_some_and(|e| e.mute)).collect()
}

fn span_of(it: &TrackItem) -> Span {
    Span::new(it.start, it.end())
}

/// What part of `whole` the sound of `q` takes up: music, speech and nothing.
fn listen(s: &Session, q: &Sequence, whole: Span, out: &mut Style) {
    let total = whole.len().seconds();
    if total <= 0.0 {
        return;
    }
    let part = |spans: Vec<Span>| Some(round3((covered(whole, spans) / total).clamp(0.0, 1.0)));
    let clips: Vec<&TrackItem> = heard(q).into_iter().filter(|it| span_of(it).overlaps(&whole)).collect();
    out.soundless = part(clips.iter().map(|it| span_of(it)).collect()).map(|x| round3(1.0 - x));
    let kind = |it: &TrackItem| it.essential.as_ref().map(|e| e.kind);
    let music: Vec<Span> = clips.iter().filter(|it| kind(it) == Some(AudioType::Music)).map(|it| span_of(it)).collect();
    let untyped = clips.iter().filter(|it| kind(it).is_none()).count();
    if untyped == 0 || !music.is_empty() {
        out.music = part(music);
    }
    if untyped > 0 {
        let known = if out.music.is_some() { "music may be more than is counted" } else { "how much is music is not known" };
        out.notes.push(format!("{untyped} sound clip(s) have no Essential Sound type (essentialSound.setType): {known}"));
    }
    let voices: Vec<&TrackItem> = clips.into_iter().filter(|it| kind(it).is_none_or(|k| k == AudioType::Dialogue)).collect();
    let seconds: f64 = voices.iter().map(|it| it.duration.seconds()).sum();
    if seconds > MAX_LISTEN {
        out.notes.push(format!("speech was not measured: {seconds:.0} s of sound is more than one call listens to; audio.speechSegments does it in parts"));
        return;
    }
    let provider = s.media.provider(s.project.clone(), s.services.clone());
    let sr = q.settings.sample_rate.clamp(8_000, 192_000);
    let (mut spoken, mut unread) = (Vec::new(), 0);
    for it in &voices {
        match crate::audio_check::clip_speech_whole(it, sr, &provider) {
            Some(a) => spoken.extend(a.segments.iter().map(|g| Span::new(Tick::from_seconds_f64(g.start_s), Tick::from_seconds_f64(g.end_s)))),
            None => unread += 1,
        }
    }
    if unread > 0 && unread == voices.len() {
        out.notes.push("speech was not measured: the sound could not be read (offline, or a nested sequence)".into());
        return;
    }
    out.speech = part(spoken);
    if !voices.is_empty() {
        let missed = if unread > 0 { format!("; {unread} clip(s) could not be read") } else { String::new() };
        out.notes.push(format!("speech comes from a detector, not a transcript: singing and some music can read as speech{missed}"));
    }
}

fn of_sequence(s: &Session, id: ItemId) -> Result<Style> {
    let q = s
        .project
        .sequence(id)
        .ok_or_else(|| bad(CMD, format!("no sequence {}: project.inspect lists them (a film imported as media goes in `item`)", id.0)))?;
    let all = shots(&s.project, q)?;
    let mut out = Style {
        of: json!({"sequence": id.0, "name": s.project.item(id).map(|i| short(&i.name, 200))}),
        shots: all.iter().map(|x| Span::new(x.start, x.end)).collect(),
        complete: true,
        cutting: Some(cutting(q, &all)),
        titles: Some(titles(&s.project, q)),
        ..Default::default()
    };
    let whole = out.whole().ok_or_else(|| bad(CMD, format!("sequence {} has no picture to measure", id.0)))?;
    if all.iter().any(|x| x.clip.is_none()) {
        out.notes.push("black between shots is counted as a shot".into());
    }
    if let Some(c) = out.cutting.as_ref().filter(|c| c.measured < c.cuts) {
        out.notes.push(format!("how cuts are made was read from {} of the {} cuts, evenly spread", c.measured, c.cuts));
    }
    listen(s, q, whole, &mut out);
    Ok(out)
}

// ---------- a finished film ----------

fn of_item(s: &mut Session, id: ItemId) -> Result<Style> {
    let item = s.project.item(id).ok_or_else(|| bad(CMD, format!("no project item {}: project.inspect lists them", id.0)))?;
    if item.as_sequence().is_some() {
        return Err(bad(CMD, format!("item {} is a sequence: pass it as `sequence`", id.0)));
    }
    let of = json!({"item": id.0, "name": short(&item.name, 200)});
    let no_picture = || bad(CMD, format!("item {} has no moving picture to measure", id.0));
    let (root, media, range) = s.project.resolve_media(id).ok_or_else(no_picture)?;
    let (duration, sound) = (media.info.duration, media.info.has_audio());
    let whole = range.map_or(Span::new(Tick::ZERO, duration), |r| Span::new(r.start.max(Tick::ZERO), r.end().min(duration)));
    if whole.is_empty() {
        return Err(no_picture());
    }
    // the last frame of the film, not the one after it
    let last = (whole.to - Tick(1)).max(whole.from);
    let (cuts, complete, _) = crate::source_cuts::known_cuts(s, id, whole.from, last).ok_or_else(no_picture)?;
    let mut out = Style { of, complete, ..Default::default() };
    let rate = crate::source_cuts::cached(s, id, 0, 0).ok_or_else(no_picture)?.rate;
    let through = if complete {
        whole.to
    } else {
        let seen = crate::source_cuts::cached(s, id, rate.frame_at(whole.from), rate.frame_at(last)).and_then(|f| f.checked);
        seen.map_or(whole.from, |(_, hi)| rate.tick_of(hi.saturating_add(1)).min(whole.to))
    };
    let mut edges: Vec<Tick> = cuts.into_iter().filter(|c| *c > whole.from && *c < through).collect();
    edges.insert(0, whole.from);
    // where the check stopped is not where a shot ends: the shot it stopped in is left out
    if complete {
        edges.push(whole.to);
    }
    out.shots = edges.windows(2).filter_map(|w| Some(Span::new(*w.first()?, *w.get(1)?))).collect();
    if !complete {
        out.notes.push(format!(
            "only {} of {} s have been searched for cuts; the figures describe the shots found in that part. Run media.sourceCuts {{\"item\":{},\"wait\":true}} (again until it says complete), then ask again",
            secs(through - whole.from),
            secs(whole.len()),
            id.0
        ));
    }
    out.notes.push("read from a finished picture: soft transitions can be missed or counted as cuts, and split edits, titles and how much is music cannot be told apart in it".into());
    if !sound {
        out.speech = None;
    } else if duration.seconds() > MAX_LISTEN {
        out.notes.push(format!("speech was not measured in a film longer than {MAX_LISTEN:.0} s: audio.speechSegments {{\"item\":{}}} does it", root.0));
    } else {
        match s.execute("audio.speechSegments", json!({"item": root.0})) {
            Ok(r) => {
                let at = |g: &Value, k: &str| g.get(k).and_then(Value::as_f64).map(Tick::from_seconds_f64);
                let spoken =
                    r["segments"].as_array().map(|a| a.iter().filter_map(|g| Some(Span::new(at(g, "start")?, at(g, "end")?))).collect()).unwrap_or_default();
                out.speech = Some(round3((covered(whole, spoken) / whole.len().seconds().max(1e-6)).clamp(0.0, 1.0)));
                out.notes.push("speech comes from a detector run on the finished mix: singing and some music can read as speech".into());
            }
            Err(_) => out.notes.push("speech was not measured: the sound could not be read".into()),
        }
    }
    Ok(out)
}

// ---------- what can be carried over ----------

fn tendency(what: String, question: &str) -> Value {
    json!({"tendency": what, "question": question})
}

/// What the figures suggest about the way it is cut, each with a question for another film.
fn transferable(st: &Style) -> Vec<Value> {
    if st.shots.len() < FEW_SHOTS {
        return Vec::new();
    }
    let mut out = pace_tendencies(st);
    if let Some(c) = st.cutting.as_ref().filter(|c| c.with_sound >= FEW_SHOTS - 1) {
        match c.split_share() {
            Some(x) if x >= 0.3 => out.push(tendency(
                format!("sound and picture change apart at {:.0}% of its cuts", x * 100.0),
                "where would hearing the next moment before seeing it, or staying with a voice over the listener, serve yours?",
            )),
            Some(x) if x < 0.05 => out.push(tendency(
                "sound and picture nearly always change together".into(),
                "does yours want that directness, or do its conversations need softer joins?",
            )),
            _ => {}
        }
    }
    if let Some(x) = st.cutting.as_ref().and_then(Cutting::transition_share) {
        out.push(if x < 0.05 {
            tendency("it is joined almost only by straight cuts".into(), "does each transition in yours mark something, such as time passing?")
        } else {
            tendency(format!("{:.0}% of its cuts sit in a transition", x * 100.0), "what would a transition say at that point in yours that a cut would not?")
        });
    }
    if let Some(t) = &st.titles {
        out.push(if t.count == 0 {
            tendency("it has no titles".into(), "can your pictures and sound carry what a title would say?")
        } else {
            tendency(
                format!("it has {} title(s), half of them up for {} s or longer", t.count, round3(t.seconds.unwrap_or(0.0))),
                "which words does a viewer of yours need, and is there time to read them twice?",
            )
        });
    }
    if let Some(m) = st.music.filter(|m| *m < 0.9) {
        out.push(tendency(format!("{:.0}% of it plays without music", (1.0 - m) * 100.0), "which moments of yours are stronger with only their own sound?"));
    }
    out
}

/// [`transferable`]: how shot lengths are spread, over the film and among themselves.
fn pace_tendencies(st: &Style) -> Vec<Value> {
    let mut out = Vec::new();
    let quarters = st.quarters();
    // the mean of the shots that begin in one quarter, against all others
    let against = |k: usize| -> Option<f64> {
        let own = quarters.get(k)?.mean?;
        let first: usize = quarters.iter().take(k).map(|q| q.cuts).sum::<usize>() + usize::from(k > 0);
        let n = quarters.get(k)?.cuts + usize::from(k == 0);
        let rest: Vec<f64> = st.lengths().into_iter().enumerate().filter(|(i, _)| *i < first || *i >= first + n).map(|x| x.1).collect();
        mean(&rest).filter(|m| *m > 0.0).map(|m| own / m)
    };
    match against(0) {
        Some(r) if r >= 1.3 => {
            out.push(tendency("it opens on longer shots than it continues with".into(), "what should a viewer of yours take in before the pace picks up?"));
        }
        Some(r) if r <= 1.0 / 1.3 => {
            out.push(tendency("it opens on shorter shots than it continues with".into(), "does yours need a quick way in, and what can it settle into?"));
        }
        _ => {}
    }
    match against(3) {
        Some(r) if r >= 1.3 => out.push(tendency("it lets its last shots run longer".into(), "which picture of yours deserves to stay on screen at the end?")),
        Some(r) if r <= 1.0 / 1.3 => out.push(tendency("it cuts faster towards the end".into(), "is there something in yours for the end to build to?")),
        _ => {}
    }
    let v = filmagic_render::story::rhythm(&st.lengths()).variation;
    if v >= 0.6 {
        out.push(tendency("shot lengths differ widely: long holds stand next to short shots".into(), "which moments of yours earn a hold?"));
    } else if v < 0.2 {
        out.push(tendency("shot lengths are nearly even".into(), "does an even pulse suit your material, or should its content set each length?"));
    }
    out
}

fn comparison(reference: &Style, other: &Style) -> Value {
    let rows = reference.figures().into_iter().zip(other.figures()).map(|((name, a), (_, b))| {
        let d = a.zip(b).map(|(a, b)| round3(b - a));
        (name.to_string(), json!({"reference": a.map(round3), "compared": b.map(round3), "difference": d}))
    });
    json!({
        "with": other.of,
        "figures": rows.collect::<serde_json::Map<_, _>>(),
        "profile": other.json(),
        "notes": other.notes,
        "note": "difference = compared minus reference. A difference is not a fault: match one only when it serves the film",
    })
}

fn id_p(p: &Value, key: &str) -> Result<Option<ItemId>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(|n| Some(ItemId(n))).ok_or_else(|| bad(CMD, format!("`{key}` must be a project item id"))),
    }
}

fn reference(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["sequence", "item", "compareWith"], CMD)?;
    let (sequence, item, with) = (id_p(p, "sequence")?, id_p(p, "item")?, id_p(p, "compareWith")?);
    if sequence.is_some() && item.is_some() {
        return Err(bad(CMD, "give `sequence` or `item`, not both"));
    }
    let id = item.or(sequence).or(s.state.active_sequence).ok_or(EngineError::NoSequence)?;
    if with == Some(id) {
        return Err(bad(CMD, "`compareWith` is the reference itself: name another sequence"));
    }
    let other = with.map(|w| of_sequence(s, w)).transpose()?;
    let st = if item.is_some() { of_item(s, id)? } else { of_sequence(s, id)? };
    let known = !st.shots.is_empty();
    let mut notes = st.notes.clone();
    if known && st.shots.len() < FEW_SHOTS {
        notes.push(format!("{} shot(s) are too few to call anything a tendency", st.shots.len()));
    }
    let mut out = json!({
        "reference": st.of,
        "complete": st.complete,
        "profile": known.then(|| st.json()),
        "transferable": transferable(&st),
        "notTransferable": [
            "its shots and compositions: yours come from your own footage",
            "its music, sound recordings and titles: they belong to somebody",
            "its story, order of events and exact cut points: they answer other material",
        ],
        "notes": notes,
        "note": "measurements only: they show what this edit does, not why it works or what it does to a viewer. Watch it for that, and take over a tendency only when it serves the film being made",
    });
    if let Some(o) = &other
        && known
    {
        out["comparison"] = comparison(&st, o);
    }
    if !st.complete {
        out["next"] = json!([super::suggest("media.sourceCuts", json!({"item": id.0, "wait": true}), "find the cuts in the rest of the film first")]);
    }
    Ok(guided(s, out))
}

#[cfg(test)]
mod tests {
    use filmagic_media::DemoScene;
    use serde_json::{Value, json};

    use super::*;
    use crate::media_test_util::{make_shots_movie, session_with, tmp_dir};

    fn demo() -> Session {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s
    }

    fn style(seconds: &[f64]) -> Style {
        let mut t = Tick::ZERO;
        let shots = seconds.iter().map(|x| {
            let from = t;
            t += Tick::from_seconds_f64(*x);
            Span::new(from, t)
        });
        Style { shots: shots.collect(), complete: true, ..Default::default() }
    }

    fn says(st: &Style) -> String {
        json!(transferable(st)).to_string()
    }

    #[test]
    fn a_sequence_is_profiled_as_story_rhythm_counts_it() {
        let mut s = demo();
        let rhythm = s.execute("story.rhythm", json!({})).unwrap();
        let undo = s.history.undo.len();
        let r = s.execute(CMD, json!({})).unwrap();
        let p = &r["profile"];
        assert_eq!((&p["shots"], &p["cuts"], &p["cutsPerMinute"]), (&rhythm["shots"], &rhythm["cuts"], &rhythm["cutsPerMinute"]), "{r}");
        assert_eq!(p["shotSeconds"]["median"], rhythm["shotSeconds"]["median"]);
        let quarters = p["quarters"].as_array().unwrap();
        assert_eq!(quarters.iter().map(|q| q["cuts"].as_u64().unwrap()).sum::<u64>(), rhythm["cuts"].as_u64().unwrap());
        assert_eq!(r["complete"], true);
        assert!(p["sound"]["withoutSoundShare"].as_f64().is_some_and(|x| (0.0..=1.0).contains(&x)), "{r}");
        assert_eq!(r["notTransferable"].as_array().unwrap().len(), 3);
        assert!(!r.to_string().contains("feels"), "measurements have no feelings");
        assert_eq!(s.history.undo.len(), undo);
        assert!(s.project.editorial.is_none());
    }

    #[test]
    fn split_edits_titles_and_types_are_counted() {
        let mut s = demo();
        let before = s.execute(CMD, json!({})).unwrap()["profile"].clone();
        s.execute("story.splitEdit", json!({"kind": "L", "frames": 6, "seconds": 0.0})).unwrap();
        s.execute("graphics.newText", json!({"text": "Hello there", "seconds": 1.0})).unwrap();
        let sounds: Vec<u64> = s.active_sequence().unwrap().audio_tracks.iter().flat_map(|t| t.items.iter()).map(|i| i.id.0).collect();
        s.execute("essentialSound.setType", json!({"clips": sounds, "type": "music"})).unwrap();
        let r = s.execute(CMD, json!({})).unwrap();
        let p = &r["profile"];
        let n = |v: &Value| v.as_u64().unwrap();
        assert_eq!(n(&p["cutting"]["splitEdits"]), n(&before["cutting"]["splitEdits"]) + 1, "{r}");
        assert_eq!(n(&p["titles"]["count"]), n(&before["titles"]["count"]) + 1);
        assert_eq!(n(&p["titles"]["characters"]), n(&before["titles"]["characters"]) + 11);
        // everything is music: its share is that of all sound, and nobody speaks
        let (music, none) = (p["sound"]["musicShare"].as_f64().unwrap(), p["sound"]["withoutSoundShare"].as_f64().unwrap());
        assert!((music + none - 1.0).abs() < 2e-3, "{r}");
        assert_eq!(p["sound"]["speechShare"], 0.0);
    }

    #[test]
    fn comparing_two_cuts_gives_differences() {
        let mut s = demo();
        let id = s.state.active_sequence.unwrap().0;
        let other = s.execute("story.shadowCut", json!({})).unwrap()["sequence"].as_u64().unwrap();
        let r = s.execute(CMD, json!({"sequence": id, "compareWith": other})).unwrap();
        let f = r["comparison"]["figures"].as_object().unwrap();
        assert_eq!(r["comparison"]["with"]["sequence"], other);
        assert!(f.values().all(|x| x["difference"].is_null() || x["difference"] == 0.0), "a copy differs in nothing: {r}");
        assert!(f["medianShotSeconds"]["difference"].is_number());
    }

    #[test]
    fn a_finished_film_is_measured_by_its_known_cuts_only() {
        let dir = tmp_dir("reference-film");
        let path = dir.join("film.mov");
        make_shots_movie(&path, &[(DemoScene::OceanSunset, 20), (DemoScene::CityNight, 16), (DemoScene::Forest, 14)], 160, 90);
        let (mut s, items, _) = session_with(&[&path]);
        s.source_cuts.hold(true);
        let r = s.execute(CMD, json!({"item": items[0].0})).unwrap();
        assert_eq!((&r["complete"], &r["profile"]), (&json!(false), &Value::Null), "nothing is known yet: {r}");
        assert_eq!(r["next"][0]["command"], "media.sourceCuts");
        s.source_cuts.hold(false);
        s.execute("media.sourceCuts", json!({"item": items[0].0, "wait": true})).unwrap();
        let r = s.execute(CMD, json!({"item": items[0].0})).unwrap();
        assert_eq!((&r["complete"], &r["profile"]["shots"]), (&json!(true), &json!(3)), "{r}");
        assert_eq!(r["profile"]["shotSeconds"]["longest"]["seconds"], 0.833);
        assert!(r["profile"]["cutting"].is_null() && r["profile"]["titles"].is_null() && r["profile"]["sound"]["musicShare"].is_null());
        assert_eq!(r["transferable"], json!([]), "three shots make no tendency");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn tendencies_follow_the_figures() {
        let long_open = style(&[8.0, 7.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0, 2.0]);
        assert!(says(&long_open).contains("opens on longer"), "{}", says(&long_open));
        let fast_end = style(&[6.0, 6.0, 6.0, 6.0, 2.0, 2.0, 2.0, 2.0]);
        assert!(says(&fast_end).contains("faster towards the end") && !says(&fast_end).contains("opens on shorter"), "{}", says(&fast_end));
        // a metronome opens and ends as it goes on, whatever the quarters cut through
        for n in FEW_SHOTS..30 {
            let even = says(&style(&vec![2.0; n]));
            assert!(even.contains("nearly even") && !even.contains("opens") && !even.contains("last shots"), "{n}: {even}");
        }
        assert_eq!(transferable(&style(&[1.0, 9.0])).len(), 0);
        let q = style(&[1.0, 3.0]).json();
        assert_eq!(q["shotSeconds"]["middleHalf"], json!([1.5, 2.5]));
        assert_eq!(q["shotSeconds"]["shortest"], json!({"seconds": 1.0, "atSeconds": 0.0}));
    }

    #[test]
    fn hostile_calls_are_refused() {
        let mut s = demo();
        let id = s.state.active_sequence.unwrap().0;
        let clip = s.project.items.iter().find(|(_, i)| i.as_media().is_some()).unwrap().0.0;
        for p in [
            json!([1]),
            json!({"seqence": id}),
            json!({"sequence": "main"}),
            json!({"sequence": -1}),
            json!({"sequence": 1e30}),
            json!({"sequence": u64::MAX}),
            json!({"sequence": clip}),
            json!({"item": id}),
            json!({"item": u64::MAX}),
            json!({"item": clip, "sequence": id}),
            json!({"compareWith": id}),
            json!({"compareWith": clip}),
        ] {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.execute(CMD, p.clone())));
            assert!(r.expect("no panic").is_err(), "accepted {p}");
        }
        let empty = s.execute("file.newSequence", json!({"name": "empty"}));
        assert!(empty.is_ok() && s.execute(CMD, json!({})).is_err(), "nothing to measure");
        assert!(Session::default().execute(CMD, json!({})).is_err());
    }
}
