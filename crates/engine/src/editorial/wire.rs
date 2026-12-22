//! A plan as agents write it, and back.
//!
//! The JSON of `editorial.plan` is made for people and agents: seconds, names, sensible defaults
//! taken from the moment a shot shows. What is kept ([`filmagic_project::editorial`]) is exact.
//! Reading is strict: an unknown key, a missing reason or a time that cannot be meant is an error
//! that says what to send.

use filmagic_project::ItemId;
use filmagic_project::editorial::{
    Alternative, Anchor, Beat, Cue, Curve, Cut, CutKind, Cutaway, Editorial, FrameSpec, Plan, Role, Shot, Sound, Span, Title, Treatment,
};
use filmagic_time::Tick;
use serde_json::{Map, Value, json};

use super::{only, pick, round3, secs, short, text_p, texts_p};
use crate::commands::bad;
use crate::{EngineError, Result};

/// Most entries of one kind a plan takes.
pub(super) const MAX_PARTS: usize = 2000;
/// Longest time a parameter may name (about eleven days).
const MAX_SECONDS: f64 = 1.0e6;
const LONG: usize = 2000;

pub(super) const CUTS: &[(&str, CutKind)] =
    &[("straight", CutKind::Straight), ("j", CutKind::J), ("l", CutKind::L), ("dissolve", CutKind::Dissolve), ("fade", CutKind::Fade)];
pub(super) const ROLES: &[(&str, Role)] = &[("music", Role::Music), ("ambience", Role::Ambience), ("effect", Role::Effect), ("voice", Role::Voice)];

fn name_of<T: PartialEq + Copy>(names: &[(&'static str, T)], v: T) -> &'static str {
    names.iter().find(|n| n.1 == v).map_or("", |n| n.0)
}

pub(super) fn role_name(r: Role) -> &'static str {
    name_of(ROLES, r)
}

pub(super) fn cut_name(k: CutKind) -> &'static str {
    name_of(CUTS, k)
}

/// A number of seconds in `lo..=MAX_SECONDS`, exact to the tick.
pub(super) fn seconds_p(p: &Value, key: &str, lo: f64, cmd: &str) -> Result<Option<Tick>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v
            .as_f64()
            .filter(|x| x.is_finite() && (lo..=MAX_SECONDS).contains(x))
            .map(|x| Some(Tick::from_seconds_f64(x)))
            .ok_or_else(|| bad(cmd, format!("`{key}` must be a number of seconds{}", if lo >= 0.0 { ", not negative" } else { "" }))),
    }
}

fn number_p(p: &Value, key: &str, lo: f64, hi: f64, default: f64, cmd: &str) -> Result<f64> {
    crate::recipes::number(p, key, lo, hi, default, cmd)
}

/// `fromSeconds`/`toSeconds`, falling back to `like` for what is not given.
pub(super) fn span_p(p: &Value, like: Option<Span>, cmd: &str) -> Result<Span> {
    let need = || bad(cmd, "need `fromSeconds` and `toSeconds`: the stretch of the source, in seconds of the media");
    let from = seconds_p(p, "fromSeconds", 0.0, cmd)?.or(like.map(|s| s.from)).ok_or_else(need)?;
    let to = seconds_p(p, "toSeconds", 0.0, cmd)?.or(like.map(|s| s.to)).ok_or_else(need)?;
    if to <= from {
        return Err(bad(cmd, format!("`toSeconds` ({}) must be after `fromSeconds` ({})", secs(to), secs(from))));
    }
    Ok(Span::new(from, to))
}

/// The item and moment of a shot or cutaway, and the stretch it shows: what is not given comes
/// from the moment.
fn source_p(p: &Value, b: &Editorial, cmd: &str) -> Result<(Option<String>, ItemId, Span)> {
    let moment = text_p(p, "moment", 40, cmd)?.filter(|m| !m.is_empty());
    let m = match &moment {
        Some(id) => Some(b.moment(id).ok_or_else(|| bad(cmd, format!("no moment `{id}`: editorial.moments lists them")))?),
        None => None,
    };
    let item = match p.get("item") {
        None | Some(Value::Null) => m.map(|m| m.item).ok_or_else(|| bad(cmd, "need `item` (a project item) or `moment`"))?,
        Some(v) => ItemId(v.as_u64().ok_or_else(|| bad(cmd, "`item` must be a project item id"))?),
    };
    let like = m.filter(|m| m.item == item).map(|m| m.span);
    Ok((moment, item, span_p(p, like, cmd)?))
}

fn sound_p(p: &Value, default: Sound, cmd: &str) -> Result<Sound> {
    match p.get("sound") {
        None | Some(Value::Null) => Ok(default),
        Some(Value::String(t)) if t == "keep" => Ok(Sound { keep: true, gain_db: 0.0 }),
        Some(Value::String(t)) if t == "mute" => Ok(Sound { keep: false, gain_db: 0.0 }),
        Some(o @ Value::Object(_)) => {
            only(o, &["keep", "gainDb"], cmd)?;
            Ok(Sound { keep: super::flag_p(o, "keep", true, cmd)?, gain_db: number_p(o, "gainDb", -96.0, 24.0, 0.0, cmd)? })
        }
        Some(_) => Err(bad(cmd, "`sound` must be \"keep\", \"mute\" or {\"keep\":bool,\"gainDb\":n}")),
    }
}

fn sound_json(s: &Sound) -> Value {
    match (s.keep, s.gain_db == 0.0) {
        (true, true) => json!("keep"),
        (false, _) => json!("mute"),
        _ => json!({"keep": true, "gainDb": s.gain_db}),
    }
}

fn cut_p(p: &Value, key: &str, cmd: &str) -> Result<Cut> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Cut::default()),
        Some(Value::String(_)) => {
            let kind = pick(p, key, CUTS, cmd)?.unwrap_or_default();
            Ok(Cut { kind, frames: default_frames(kind), reason: String::new() })
        }
        Some(o @ Value::Object(_)) => {
            only(o, &["kind", "frames", "reason"], cmd)?;
            let kind = pick(o, "kind", CUTS, cmd)?.unwrap_or_default();
            let frames = crate::recipes::whole(o, "frames", 1, 1000, u64::from(default_frames(kind)).max(1), cmd)?;
            let frames = if kind == CutKind::Straight { 0 } else { u32::try_from(frames).unwrap_or(1) };
            Ok(Cut { kind, frames, reason: text_p(o, "reason", LONG, cmd)?.unwrap_or_default() })
        }
        Some(_) => Err(bad(cmd, format!("`{key}` must be \"straight\", \"J\", \"L\", \"dissolve\", \"fade\" or {{\"kind\",\"frames\",\"reason\"}}"))),
    }
}

fn default_frames(kind: CutKind) -> u32 {
    match kind {
        CutKind::Straight => 0,
        CutKind::J | CutKind::L => 12,
        CutKind::Dissolve | CutKind::Fade => 18,
    }
}

fn cut_json(c: &Cut) -> Value {
    if c.kind == CutKind::Straight && c.reason.is_empty() {
        return json!("straight");
    }
    json!({"kind": cut_name(c.kind), "frames": c.frames, "reason": c.reason})
}

fn anchor_p(p: &Value, key: &str, cmd: &str) -> Result<Anchor> {
    let need = || bad(cmd, format!("need `{key}`: {{\"shot\":id,\"edge\":\"start|end\",\"offsetSeconds\":n}} (a place tied to a shot, so it moves with it)"));
    match p.get(key) {
        Some(Value::String(shot)) => Ok(Anchor { shot: short(shot, 40), end: key == "to", offset: Tick::ZERO }),
        Some(o @ Value::Object(_)) => {
            only(o, &["shot", "edge", "offsetSeconds"], cmd)?;
            let shot = text_p(o, "shot", 40, cmd)?.filter(|t| !t.is_empty()).ok_or_else(need)?;
            let end = pick(o, "edge", &[("start", false), ("end", true)], cmd)?.unwrap_or(key == "to");
            Ok(Anchor { shot, end, offset: seconds_p(o, "offsetSeconds", -MAX_SECONDS, cmd)?.unwrap_or_default() })
        }
        _ => Err(need()),
    }
}

fn anchor_json(a: &Anchor) -> Value {
    json!({"shot": a.shot, "edge": if a.end { "end" } else { "start" }, "offsetSeconds": secs(a.offset)})
}

fn reason_p(p: &Value, what: &str, cmd: &str) -> Result<String> {
    text_p(p, "reason", LONG, cmd)?.filter(|r| !r.is_empty()).ok_or_else(|| bad(cmd, format!("need `reason`: {what}")))
}

/// An id as given (letters, digits, `-` and `_`), or empty to have one made.
fn id_p(p: &Value, cmd: &str) -> Result<String> {
    let id = text_p(p, "id", 40, cmd)?.unwrap_or_default();
    if id.chars().all(|c| c.is_alphanumeric() || c == '-' || c == '_') {
        return Ok(id);
    }
    Err(bad(cmd, "`id` may hold letters, digits, `-` and `_`"))
}

fn list_p<T>(p: &Value, key: &str, cmd: &str, one: impl Fn(&Value, &str) -> Result<T>) -> Result<Vec<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() > MAX_PARTS => Err(bad(cmd, format!("`{key}` lists more than {MAX_PARTS} entries"))),
        Some(Value::Array(a)) => a.iter().enumerate().map(|(i, v)| one(v, cmd).map_err(|e| place(e, cmd, &format!("{key}[{i}]"), v))).collect(),
        Some(_) => Err(bad(cmd, format!("`{key}` must be a list"))),
    }
}

/// An error about one entry of a list, saying which.
fn place(e: EngineError, cmd: &str, at: &str, v: &Value) -> EngineError {
    let id = v.get("id").and_then(Value::as_str).map(|i| format!(" (`{}`)", short(i, 40))).unwrap_or_default();
    match e {
        EngineError::BadParams { msg, .. } => bad(cmd, format!("{at}{id}: {msg}")),
        e => e,
    }
}

const SHOT: &[&str] = &["id", "beat", "moment", "item", "fromSeconds", "toSeconds", "reason", "sound", "speed", "cut", "treatments", "alternatives"];

fn shot_p(p: &Value, b: &Editorial, cmd: &str) -> Result<Shot> {
    only(p, SHOT, cmd)?;
    let (moment, item, span) = source_p(p, b, cmd)?;
    Ok(Shot {
        id: id_p(p, cmd)?,
        beat: text_p(p, "beat", 40, cmd)?.unwrap_or_default(),
        moment,
        item,
        span,
        reason: reason_p(p, "what this shot gives the viewer that another could not", cmd)?,
        sound: sound_p(p, Sound::default(), cmd)?,
        speed: number_p(p, "speed", 0.05, 20.0, 1.0, cmd)?,
        cut: cut_p(p, "cut", cmd)?,
        treatments: list_p(p, "treatments", cmd, treatment_p)?,
        alternatives: list_p(p, "alternatives", cmd, |v, cmd| {
            only(v, &["moment", "item", "fromSeconds", "toSeconds", "why"], cmd)?;
            let (_, item, span) = source_p(v, b, cmd)?;
            Ok(Alternative { item, span, why: text_p(v, "why", LONG, cmd)?.unwrap_or_default() })
        })?,
    })
}

fn treatment_p(p: &Value, cmd: &str) -> Result<Treatment> {
    only(p, &["command", "params", "reason"], cmd)?;
    let command = text_p(p, "command", 80, cmd)?.filter(|c| !c.is_empty()).ok_or_else(|| bad(cmd, "a treatment needs `command`: an engine command id"))?;
    let params = p.get("params").cloned().unwrap_or(Value::Null);
    if !params.is_object() || params.to_string().len() > 20_000 {
        return Err(bad(cmd, "a treatment needs `params`: an object in which \"$clip\" stands for the shot's clip"));
    }
    Ok(Treatment { command, params, reason: reason_p(p, "what artistic or explanatory problem this effect solves", cmd)? })
}

fn cutaway_p(p: &Value, b: &Editorial, cmd: &str) -> Result<Cutaway> {
    only(p, &["id", "at", "moment", "item", "fromSeconds", "toSeconds", "reason", "sound"], cmd)?;
    let (moment, item, span) = source_p(p, b, cmd)?;
    Ok(Cutaway {
        id: id_p(p, cmd)?,
        at: anchor_p(p, "at", cmd)?,
        moment,
        item,
        span,
        reason: reason_p(p, "what seeing this adds to what is being heard", cmd)?,
        sound: sound_p(p, Sound { keep: false, gain_db: 0.0 }, cmd)?,
    })
}

const CUE: &[&str] = &["id", "role", "item", "asset", "sourceSeconds", "from", "to", "gainDb", "fadeInSeconds", "fadeOutSeconds", "duck", "reason", "licence"];

fn cue_p(p: &Value, cmd: &str) -> Result<Cue> {
    only(p, CUE, cmd)?;
    let role = pick(p, "role", ROLES, cmd)?.ok_or_else(|| bad(cmd, "need `role`: music, ambience, effect or voice"))?;
    let item = match p.get("item") {
        None | Some(Value::Null) => None,
        Some(v) => Some(ItemId(v.as_u64().ok_or_else(|| bad(cmd, "`item` must be a project item id"))?)),
    };
    let asset = text_p(p, "asset", 200, cmd)?.filter(|a| !a.is_empty());
    if item.is_some() == asset.is_some() {
        return Err(bad(cmd, "give either `item` (a project item) or `asset` (\"pack/item\" from assets.search)"));
    }
    Ok(Cue {
        id: id_p(p, cmd)?,
        role,
        item,
        asset,
        source: seconds_p(p, "sourceSeconds", 0.0, cmd)?.unwrap_or_default(),
        from: anchor_p(p, "from", cmd)?,
        to: anchor_p(p, "to", cmd)?,
        gain_db: number_p(p, "gainDb", -96.0, 24.0, 0.0, cmd)?,
        fade_in: seconds_p(p, "fadeInSeconds", 0.0, cmd)?.unwrap_or_default(),
        fade_out: seconds_p(p, "fadeOutSeconds", 0.0, cmd)?.unwrap_or_default(),
        duck: super::flag_p(p, "duck", role == Role::Music, cmd)?,
        reason: reason_p(p, "what this sound does for the scene that its own sound does not", cmd)?,
        licence: text_p(p, "licence", LONG, cmd)?.unwrap_or_default(),
    })
}

fn title_p(p: &Value, cmd: &str) -> Result<Title> {
    only(p, &["id", "text", "at", "seconds", "place", "reason"], cmd)?;
    let length = seconds_p(p, "seconds", 0.1, cmd)?.ok_or_else(|| bad(cmd, "need `seconds`: how long the title stays"))?;
    let place = text_p(p, "place", 40, cmd)?.unwrap_or_default();
    if !PLACES.contains(&place.as_str()) {
        return Err(bad(cmd, format!("`place` must be one of {}", PLACES[1..].join(", "))));
    }
    Ok(Title {
        id: id_p(p, cmd)?,
        text: text_p(p, "text", 400, cmd)?.filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, "a title needs `text`"))?,
        at: anchor_p(p, "at", cmd)?,
        length,
        place,
        reason: reason_p(p, "what the viewer could not know without these words", cmd)?,
    })
}

/// Where a title sits; the first (empty) means `lower`.
pub(super) const PLACES: &[&str] = &["", "lower", "center", "upper", "lower-left", "lower-right", "upper-left", "upper-right"];

fn beat_p(p: &Value, cmd: &str) -> Result<Beat> {
    only(p, &["id", "title", "purpose", "feeling", "claim", "evidence"], cmd)?;
    let text = |k: &str| text_p(p, k, LONG, cmd).map(Option::unwrap_or_default);
    let id = id_p(p, cmd)?;
    if id.is_empty() {
        return Err(bad(cmd, "a beat needs `id`, which shots name in `beat`"));
    }
    let purpose = text("purpose")?;
    if purpose.is_empty() {
        return Err(bad(cmd, "a beat needs `purpose`: what changes for the viewer here"));
    }
    Ok(Beat {
        id,
        title: text("title")?,
        purpose,
        feeling: text("feeling")?,
        claim: text("claim")?,
        evidence: texts_p(p, "evidence", cmd)?.unwrap_or_default(),
    })
}

fn curve_p(p: &Value, cmd: &str) -> Result<Curve> {
    only(p, &["name", "points", "note"], cmd)?;
    let points = list_p(p, "points", cmd, |v, cmd| {
        only(v, &["beat", "level"], cmd)?;
        let beat = text_p(v, "beat", 40, cmd)?.ok_or_else(|| bad(cmd, "need `beat`"))?;
        Ok((beat, number_p(v, "level", 0.0, 1.0, 0.0, cmd)?))
    })?;
    let name = text_p(p, "name", 40, cmd)?.filter(|n| !n.is_empty()).ok_or_else(|| bad(cmd, "a curve needs `name` (tension, intimacy, energy, humour…)"))?;
    Ok(Curve { name, points, note: text_p(p, "note", LONG, cmd)?.unwrap_or_default() })
}

const META: &[&str] = &["premise", "structure", "frame", "ending", "beats", "curves", "open"];

/// What of a plan is not a shot, cutaway, cue or title. Keys not given keep what `plan` has.
fn meta(plan: &mut Plan, p: &Value, cmd: &str) -> Result<()> {
    if let Some(t) = text_p(p, "premise", LONG, cmd)? {
        plan.premise = t;
    }
    if let Some(t) = text_p(p, "structure", LONG, cmd)? {
        plan.structure = t;
    }
    if let Some(f) = p.get("frame").filter(|f| !f.is_null()) {
        only(f, &["width", "height", "fps"], cmd)?;
        let side = |k: &str| crate::recipes::whole(f, k, 16, 8192, 0, cmd).map(|v| u32::try_from(v).unwrap_or(0));
        let (width, height) = (side("width")?, side("height")?);
        if width == 0 || height == 0 {
            return Err(bad(cmd, "`frame` needs `width` and `height` in pixels"));
        }
        let fps = f.get("fps").filter(|v| !v.is_null()).map(|_| number_p(f, "fps", 1.0, 240.0, 24.0, cmd)).transpose()?;
        plan.frame = Some(FrameSpec { width, height, fps });
    }
    if p.get("ending").is_some() {
        plan.ending = cut_p(p, "ending", cmd)?;
        if !matches!(plan.ending.kind, CutKind::Straight | CutKind::Fade) {
            return Err(bad(cmd, "`ending` must be \"straight\" or a \"fade\""));
        }
    }
    if p.get("beats").is_some() {
        plan.beats = list_p(p, "beats", cmd, beat_p)?;
    }
    if p.get("curves").is_some() {
        plan.curves = list_p(p, "curves", cmd, curve_p)?;
    }
    if let Some(o) = texts_p(p, "open", cmd)? {
        plan.open = o;
    }
    Ok(())
}

/// A whole plan from its JSON. Decisions without an id get one.
pub(super) fn plan_p(p: &Value, b: &mut Editorial, cmd: &str) -> Result<Plan> {
    let keys: Vec<&str> = META.iter().copied().chain(["shots", "cutaways", "cues", "titles"]).collect();
    only(p, &keys, cmd)?;
    let mut plan = Plan::default();
    meta(&mut plan, p, cmd)?;
    plan.shots = list_p(p, "shots", cmd, |v, cmd| shot_p(v, b, cmd))?;
    plan.cutaways = list_p(p, "cutaways", cmd, |v, cmd| cutaway_p(v, b, cmd))?;
    plan.cues = list_p(p, "cues", cmd, cue_p)?;
    plan.titles = list_p(p, "titles", cmd, title_p)?;
    name_all(&mut plan, b);
    Ok(plan)
}

/// Give every decision without an id one that no other has.
fn name_all(plan: &mut Plan, b: &mut Editorial) {
    let mut taken: std::collections::HashSet<String> = plan.decisions().map(str::to_string).collect();
    let mut fill = |id: &mut String, prefix: &str| {
        while id.is_empty() {
            let next = b.fresh(prefix);
            if taken.insert(next.clone()) {
                *id = next;
            }
        }
    };
    plan.shots.iter_mut().for_each(|s| fill(&mut s.id, "s"));
    plan.cutaways.iter_mut().for_each(|c| fill(&mut c.id, "c"));
    plan.cues.iter_mut().for_each(|c| fill(&mut c.id, "q"));
    plan.titles.iter_mut().for_each(|t| fill(&mut t.id, "t"));
}

// ---------- writing ----------

fn drop_empty(v: Value) -> Value {
    match v {
        Value::Object(o) => Value::Object(
            o.into_iter()
                .filter(|(_, v)| !(v.is_null() || v.as_str().is_some_and(str::is_empty) || v.as_array().is_some_and(Vec::is_empty)))
                .collect::<Map<_, _>>(),
        ),
        v => v,
    }
}

pub(super) fn shot_json(s: &Shot) -> Value {
    drop_empty(json!({
        "id": s.id, "beat": s.beat, "moment": s.moment, "item": s.item.0,
        "fromSeconds": secs(s.span.from), "toSeconds": secs(s.span.to),
        "reason": s.reason, "sound": sound_json(&s.sound), "speed": s.speed, "cut": cut_json(&s.cut),
        "treatments": s.treatments.iter().map(|t| json!({"command": t.command, "params": t.params, "reason": t.reason})).collect::<Vec<_>>(),
        "alternatives": s.alternatives.iter().map(|a| drop_empty(json!({"item": a.item.0, "fromSeconds": secs(a.span.from), "toSeconds": secs(a.span.to), "why": a.why}))).collect::<Vec<_>>(),
    }))
}

fn cutaway_json(c: &Cutaway) -> Value {
    drop_empty(json!({
        "id": c.id, "at": anchor_json(&c.at), "moment": c.moment, "item": c.item.0,
        "fromSeconds": secs(c.span.from), "toSeconds": secs(c.span.to), "reason": c.reason, "sound": sound_json(&c.sound),
    }))
}

pub(super) fn cue_json(c: &Cue) -> Value {
    drop_empty(json!({
        "id": c.id, "role": role_name(c.role), "item": c.item.map(|i| i.0), "asset": c.asset, "sourceSeconds": secs(c.source),
        "from": anchor_json(&c.from), "to": anchor_json(&c.to), "gainDb": c.gain_db,
        "fadeInSeconds": secs(c.fade_in), "fadeOutSeconds": secs(c.fade_out), "duck": c.duck, "reason": c.reason, "licence": c.licence,
    }))
}

fn title_json(t: &Title) -> Value {
    drop_empty(json!({"id": t.id, "text": t.text, "at": anchor_json(&t.at), "seconds": secs(t.length), "place": t.place, "reason": t.reason}))
}

pub(super) fn plan_json(p: &Plan) -> Value {
    let mut out = meta_json(p);
    if let Some(o) = out.as_object_mut() {
        o.insert("shots".into(), p.shots.iter().map(shot_json).collect());
        o.insert("cutaways".into(), p.cutaways.iter().map(cutaway_json).collect());
        o.insert("cues".into(), p.cues.iter().map(cue_json).collect());
        o.insert("titles".into(), p.titles.iter().map(title_json).collect());
    }
    drop_empty(out)
}

pub(super) fn meta_json(p: &Plan) -> Value {
    drop_empty(json!({
        "premise": p.premise, "structure": p.structure,
        "frame": p.frame.as_ref().map(|f| json!({"width": f.width, "height": f.height, "fps": f.fps})),
        "ending": cut_json(&p.ending),
        "beats": p.beats.iter().map(|b| drop_empty(json!({"id": b.id, "title": b.title, "purpose": b.purpose, "feeling": b.feeling, "claim": b.claim, "evidence": b.evidence}))).collect::<Vec<_>>(),
        "curves": p.curves.iter().map(|c| drop_empty(json!({"name": c.name, "note": c.note, "points": c.points.iter().map(|(b, l)| json!({"beat": b, "level": round3(*l)})).collect::<Vec<_>>()}))).collect::<Vec<_>>(),
        "open": p.open,
    }))
}

// ---------- patching ----------

/// One decision, of any kind, as its JSON; None when the plan has no such id.
fn decision_json(plan: &Plan, id: &str) -> Option<(&'static str, Value)> {
    let shot = plan.shots.iter().find(|s| s.id == id).map(|s| ("shot", shot_json(s)));
    shot.or_else(|| plan.cutaways.iter().find(|c| c.id == id).map(|c| ("cutaway", cutaway_json(c))))
        .or_else(|| plan.cues.iter().find(|c| c.id == id).map(|c| ("cue", cue_json(c))))
        .or_else(|| plan.titles.iter().find(|t| t.id == id).map(|t| ("title", title_json(t))))
}

/// Where a shot goes: `after` a shot, `before` one, or `first`; None when nothing is said.
fn position(plan: &Plan, op: &Value, cmd: &str) -> Result<Option<usize>> {
    let find = |id: String| plan.shots.iter().position(|s| s.id == id).ok_or_else(|| bad(cmd, format!("no shot `{id}` in the plan")));
    if let Some(id) = text_p(op, "after", 40, cmd)? {
        return find(id).map(|i| Some(i + 1));
    }
    if let Some(id) = text_p(op, "before", 40, cmd)? {
        return find(id).map(Some);
    }
    Ok(super::flag_p(op, "first", false, cmd)?.then_some(0))
}

const WHERE: [&str; 3] = ["after", "before", "first"];

fn add(plan: &mut Plan, op: &Value, b: &mut Editorial, cmd: &str) -> Result<()> {
    let keys: Vec<&str> = ["op", "shot", "cutaway", "cue", "title"].into_iter().chain(WHERE).collect();
    only(op, &keys, cmd)?;
    let given = ["shot", "cutaway", "cue", "title"].into_iter().find_map(|k| op.get(k).map(|v| (k, v)));
    match given {
        Some(("shot", v)) => {
            let shot = shot_p(v, b, cmd)?;
            let at = position(plan, op, cmd)?.unwrap_or(plan.shots.len()).min(plan.shots.len());
            plan.shots.insert(at, shot);
        }
        Some(("cutaway", v)) => plan.cutaways.push(cutaway_p(v, b, cmd)?),
        Some(("cue", v)) => plan.cues.push(cue_p(v, cmd)?),
        Some((_, v)) => plan.titles.push(title_p(v, cmd)?),
        None => return Err(bad(cmd, "`add` needs a `shot`, `cutaway`, `cue` or `title`")),
    }
    name_all(plan, b);
    Ok(())
}

/// Change fields of a decision: the ones given replace, `null` returns one to its default.
fn change(plan: &mut Plan, op: &Value, b: &Editorial, cmd: &str) -> Result<()> {
    let id = text_p(op, "id", 40, cmd)?.unwrap_or_default();
    let (kind, mut full) = decision_json(plan, &id).ok_or_else(|| bad(cmd, format!("no decision `{id}` in the plan")))?;
    let (Some(to), Some(given)) = (full.as_object_mut(), op.as_object()) else { return Err(bad(cmd, "a change is an object")) };
    for (k, v) in given.iter().filter(|(k, _)| !matches!(k.as_str(), "op" | "id")) {
        if v.is_null() {
            to.remove(k)
        } else {
            to.insert(k.clone(), v.clone())
        };
    }
    // what a new source replaces does not have to be taken out by hand
    let replaced: &[(&str, &[&str])] =
        &[("moment", &["item", "fromSeconds", "toSeconds"]), ("item", &["moment", "asset"]), ("asset", &["item", "sourceSeconds"])];
    for (_, stale) in replaced.iter().filter(|r| given.get(r.0).is_some_and(|v| !v.is_null())) {
        for k in stale.iter().filter(|k| !given.contains_key(**k)) {
            to.remove(*k);
        }
    }
    match kind {
        "shot" => {
            let old = plan.shots.iter().position(|s| s.id == id);
            let mut new = shot_p(&full, b, cmd)?;
            if let Some(slot) = old.and_then(|i| plan.shots.get_mut(i)) {
                keep_exact(&mut new.span, slot.span);
                *slot = new;
            }
        }
        "cutaway" => {
            let mut new = cutaway_p(&full, b, cmd)?;
            if let Some(slot) = plan.cutaways.iter_mut().find(|c| c.id == id) {
                keep_exact(&mut new.span, slot.span);
                *slot = new;
            }
        }
        "cue" => {
            let new = cue_p(&full, cmd)?;
            if let Some(slot) = plan.cues.iter_mut().find(|c| c.id == id) {
                *slot = new;
            }
        }
        _ => {
            let new = title_p(&full, cmd)?;
            if let Some(slot) = plan.titles.iter_mut().find(|t| t.id == id) {
                *slot = new;
            }
        }
    }
    Ok(())
}

/// Times are shown rounded to a millisecond: an edge that came back unchanged keeps its exact value.
fn keep_exact(new: &mut Span, old: Span) {
    let ms = Tick::from_seconds_f64(0.001);
    if (new.from - old.from).abs() < ms {
        new.from = old.from;
    }
    if (new.to - old.to).abs() < ms {
        new.to = old.to;
    }
}

/// Apply a patch to a plan: `add`, `change`, `remove`, `move` a decision, or `set` the premise,
/// beats and the like. Errors say which entry was wrong; `plan` is then only partly changed, so
/// callers patch a copy.
pub(super) fn patch(plan: &mut Plan, ops: &Value, b: &mut Editorial, cmd: &str) -> Result<()> {
    let ops = ops.as_array().filter(|o| o.len() <= MAX_PARTS).ok_or_else(|| {
        bad(cmd, "`patch` must be a list of {\"op\":\"add\",\"shot|cutaway|cue|title\":{…},\"after\":id}, {\"op\":\"change\",\"id\",…}, {\"op\":\"remove\",\"id\"}, {\"op\":\"move\",\"id\",\"after|before\":id|\"first\":true} or {\"op\":\"set\",\"premise\",\"beats\",…}")
    })?;
    for (i, op) in ops.iter().enumerate() {
        patch_one(plan, op, b, cmd).map_err(|e| place(e, cmd, &format!("patch[{i}]"), op))?;
    }
    Ok(())
}

fn patch_one(plan: &mut Plan, op: &Value, b: &mut Editorial, cmd: &str) -> Result<()> {
    match op.get("op").and_then(Value::as_str) {
        Some("add") => add(plan, op, b, cmd),
        Some("change") => change(plan, op, b, cmd),
        Some("remove") => {
            only(op, &["op", "id"], cmd)?;
            let id = text_p(op, "id", 40, cmd)?.unwrap_or_default();
            let before = plan.decisions().count();
            plan.shots.retain(|s| s.id != id);
            plan.cutaways.retain(|c| c.id != id);
            plan.cues.retain(|c| c.id != id);
            plan.titles.retain(|t| t.id != id);
            if plan.decisions().count() == before { Err(bad(cmd, format!("no decision `{id}` in the plan"))) } else { Ok(()) }
        }
        Some("move") => {
            only(op, &["op", "id", "after", "before", "first"], cmd)?;
            let id = text_p(op, "id", 40, cmd)?.unwrap_or_default();
            let i = plan.shots.iter().position(|s| s.id == id).ok_or_else(|| bad(cmd, format!("no shot `{id}` in the plan")))?;
            let shot = plan.shots.remove(i);
            let to = position(plan, op, cmd)?.ok_or_else(|| bad(cmd, "`move` needs `after`, `before` or `first`"))?;
            plan.shots.insert(to.min(plan.shots.len()), shot);
            Ok(())
        }
        Some("set") => {
            let keys: Vec<&str> = META.iter().copied().chain(["op"]).collect();
            only(op, &keys, cmd)?;
            meta(plan, op, cmd)
        }
        _ => Err(bad(cmd, "`op` must be add, change, remove, move or set")),
    }
}
