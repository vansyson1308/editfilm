//! Editorial intelligence: from what somebody asked for to a cut that was made on purpose.
//!
//! The rest of the engine measures footage and executes edits. This layer holds what lies between:
//! what was asked ([`brief`]), what is known about the footage and how ([`notes`]), what the film
//! is and why each cut is where it is ([`plan`]), and what was wrong with it ([`review`]). The
//! split of work is strict:
//!
//! - **Filmagic** measures, keeps, validates and executes: exact, repeatable, no opinion.
//! - **The agent** (or person) looks, listens, interprets, decides and criticises. Nothing here
//!   guesses what a moment means, and no number is presented as a feeling.
//!
//! The notebook ([`filmagic_project::editorial`]) lives in the project, so work survives a restart
//! or an agent that lost its context: `editorial.status` says where things stand and what to do
//! next. Every reply carries the same `stage` and `next`, so an agent is led through
//! understanding, selecting, planning, assembling, reviewing and revising without having to know
//! the commands beforehand. Precise requests ("trim clip 12 by 4 frames") need none of this and
//! go straight to the commands they name.
//!
//! A plan is built through the ordinary commands ([`build`]) into a sequence of its own, as one
//! undo step; a revision copies the cut it improves and changes only what the new plan changes, so
//! edits made by hand and decisions nobody questioned stay as they are.

mod blind;
mod brief;
mod build;
mod delta;
mod direction;
mod genres;
mod inspect;
mod kept;
mod layout;
mod music;
mod notes;
mod plan;
mod playbook;
mod reference;
mod review;
mod taste;
mod wire;

#[cfg(test)]
mod tests;

pub use playbook::guide_text as playbook_text;

use std::sync::Arc;

use filmagic_project::editorial::{Editorial, Severity, Span, Verdict, Version};
use filmagic_project::{ItemId, Sequence};
use filmagic_time::Tick;
use serde_json::{Map, Value, json};

use crate::commands::{CommandSpec, NamedKeys, always, bad};
use crate::{Result, Session};

/// Revisions made before the person should be asked, unless the brief says otherwise.
const DEFAULT_CYCLES: u32 = 4;
/// Most entries of each kind the notebook takes: far past any film, short of filling memory.
const MAX_NOTES: usize = 20_000;
const MAX_VERSIONS: usize = 200;

/// Measuring footage and music: running jobs, finished answers, and what was measured so far.
#[derive(Default)]
pub struct State {
    inspect: inspect::State,
    music: music::State,
}

/// Take in finished analyses. Called wherever [`crate::highlights::poll`] is.
pub(crate) fn poll(s: &mut Session) {
    inspect::poll(s);
    music::poll(s);
}

type Run = fn(&mut Session, &Value) -> Result<Value>;

/// A command that writes the notebook or the timeline (`journal`), or only answers.
fn spec(id: &'static str, label: &'static str, params: &'static str, run: Run, journal: bool) -> CommandSpec {
    CommandSpec { id, label, menu: &[], shortcut: None, params, enabled: always, run, journal, named: NamedKeys::NONE }
}

pub(crate) fn commands() -> Vec<CommandSpec> {
    let mut v = vec![spec(
        "editorial.status",
        "Editorial Status",
        "{} -> {stage,brief,evidence,moments,plan,versions,openFindings,coverage,cycles,next:[{command,params,why}]} (where the edit stands and what to do next; call it after losing context)",
        status,
        false,
    )];
    v.extend(inspect::commands());
    v.extend(music::commands());
    v.extend(brief::commands());
    v.extend(notes::commands());
    v.extend(plan::commands());
    v.extend(build::commands());
    v.extend(review::commands());
    v.extend(playbook::commands());
    v.extend(taste::commands());
    v.extend(reference::commands());
    v.extend(blind::commands());
    v
}

// ---------- shared helpers ----------

/// Refuse any parameter `cmd` does not know: a misspelt one would otherwise be silently ignored.
fn only(p: &Value, keys: &[&str], cmd: &str) -> Result<()> {
    if p.is_null() {
        return Ok(());
    }
    let o = p.as_object().ok_or_else(|| bad(cmd, "params must be an object"))?;
    match o.keys().find(|k| !keys.contains(&k.as_str())) {
        Some(k) => Err(bad(cmd, format!("`{}` is not a parameter here; it takes {}", short(k, 40), keys.join(", ")))),
        None => Ok(()),
    }
}

/// At most `n` characters of `s`.
fn short(s: &str, n: usize) -> String {
    let mut out: String = s.chars().take(n).collect();
    if s.chars().nth(n).is_some() {
        out.push('…');
    }
    out
}

/// Plain text of at most `max` characters; control characters other than line breaks are refused.
fn text_p(p: &Value, key: &str, max: usize, cmd: &str) -> Result<Option<String>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) if t.chars().any(|c| c.is_control() && c != '\n' && c != '\t') => Err(bad(cmd, format!("`{key}` has control characters"))),
        Some(Value::String(t)) if t.chars().nth(max).is_some() => Err(bad(cmd, format!("`{key}` is longer than {max} characters"))),
        Some(Value::String(t)) => Ok(Some(t.trim().to_string())),
        Some(_) => Err(bad(cmd, format!("`{key}` must be text"))),
    }
}

fn need_text(p: &Value, key: &str, max: usize, what: &str, cmd: &str) -> Result<String> {
    text_p(p, key, max, cmd)?.filter(|t| !t.is_empty()).ok_or_else(|| bad(cmd, format!("need `{key}`: {what}")))
}

/// A list of short texts; a single string counts as a list of one.
fn texts_p(p: &Value, key: &str, cmd: &str) -> Result<Option<Vec<String>>> {
    let one = |v: &Value| match v {
        Value::String(t) if !t.chars().any(char::is_control) && t.chars().nth(400).is_none() => Ok(t.trim().to_string()),
        Value::Number(n) => Ok(n.to_string()),
        _ => Err(bad(cmd, format!("`{key}` must be text, or a list of texts of at most 400 characters"))),
    };
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Array(a)) if a.len() > 200 => Err(bad(cmd, format!("`{key}` lists more than 200 entries"))),
        Some(Value::Array(a)) => a.iter().map(one).collect::<Result<Vec<_>>>().map(|v| Some(v.into_iter().filter(|t| !t.is_empty()).collect())),
        Some(v) => one(v).map(|t| Some(if t.is_empty() { Vec::new() } else { vec![t] })),
    }
}

fn flag_p(p: &Value, key: &str, default: bool, cmd: &str) -> Result<bool> {
    crate::recipes::flag(p, key, default, cmd)
}

/// One of `names` (any case), as its value.
fn pick<T: Copy>(p: &Value, key: &str, names: &[(&str, T)], cmd: &str) -> Result<Option<T>> {
    let wrong = || bad(cmd, format!("`{key}` must be one of {}", names.iter().map(|n| n.0).collect::<Vec<_>>().join(", ")));
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(t)) => names.iter().find(|n| n.0.eq_ignore_ascii_case(t.trim())).map(|n| Some(n.1)).ok_or_else(wrong),
        Some(_) => Err(wrong()),
    }
}

/// `limit` and `offset` of a listing, and the page of `all` they name with where the next starts.
fn page<'a, T>(all: &'a [T], p: &Value, default: u64, cmd: &str) -> Result<(&'a [T], Value)> {
    let limit = crate::recipes::whole(p, "limit", 1, 500, default, cmd)? as usize;
    let from = (crate::recipes::whole(p, "offset", 0, u64::from(u32::MAX), 0, cmd)? as usize).min(all.len());
    let to = from.saturating_add(limit).min(all.len());
    Ok((all.get(from..to).unwrap_or_default(), json!({"total": all.len(), "from": from, "nextOffset": (to < all.len()).then_some(to)})))
}

fn round3(x: f64) -> f64 {
    // (+ 0.0: no "-0.0")
    if x.is_finite() { (x * 1000.0).round() / 1000.0 + 0.0 } else { 0.0 }
}

fn secs(t: Tick) -> f64 {
    round3(t.seconds())
}

/// FNV-1a, 64 bits: stable across runs and machines, for prints kept in the project.
fn fnv(parts: &[&[u8]]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for p in parts {
        for b in (p.len() as u64).to_le_bytes().iter().chain(p.iter()) {
            h = (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3);
        }
    }
    h
}

/// Identifies an item's media as it is now, wherever the file lies (a moved file keeps it): its
/// size and modification time, or the generator's settings. 0 when it cannot be read.
fn stamp(s: &Session, item: ItemId) -> u64 {
    let Some((_, media, _)) = s.project.resolve_media(item) else { return 0 };
    let filmagic_project::MediaRef::File { path } = &media.media else {
        return fnv(&[&serde_json::to_vec(&media.media).unwrap_or_default()]).max(1);
    };
    let Ok(m) = std::fs::metadata(path) else { return 0 };
    let when = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
    fnv(&[&m.len().to_le_bytes(), &when.to_le_bytes()]).max(1)
}

/// Whether a note made of `item` when its media was `then` no longer describes it.
fn stale(s: &Session, item: ItemId, then: u64) -> bool {
    let now = stamp(s, item);
    then != 0 && now != 0 && now != then
}

/// Identifies a cut as it is now: its tracks and frame, not what it is called.
fn print_of(q: &Sequence) -> u64 {
    let part = |v: serde_json::Result<Vec<u8>>| v.unwrap_or_default();
    fnv(&[
        &part(serde_json::to_vec(&q.video_tracks)),
        &part(serde_json::to_vec(&q.audio_tracks)),
        &part(serde_json::to_vec(&q.caption_tracks)),
        &part(serde_json::to_vec(&(q.settings.width, q.settings.height, q.settings.frame_rate))),
    ])
}

fn book(s: &Session) -> Option<Arc<Editorial>> {
    s.project.editorial.clone()
}

fn need_book(s: &Session, cmd: &str) -> Result<Arc<Editorial>> {
    book(s).filter(|b| b.brief.is_some()).ok_or_else(|| {
        bad(cmd, "there is no editorial brief yet: start with editorial.begin {\"request\": \"…the person's words…\"}. For a precise mechanical edit, run its command directly instead")
    })
}

/// Whether the sequence a version became is still in the project (undo may have taken it back).
fn present(s: &Session, v: &Version) -> bool {
    s.project.sequence(v.sequence).is_some()
}

/// The version `id` names; without one, the version of the active sequence, else the newest
/// whose sequence is there.
fn version_p<'a>(s: &Session, b: &'a Editorial, p: &Value, key: &str, cmd: &str) -> Result<&'a Version> {
    let list = || b.versions.iter().filter(|v| present(s, v)).map(|v| v.id.as_str()).collect::<Vec<_>>().join(", ");
    let v = match p.get(key) {
        None | Some(Value::Null) => {
            let active = s.state.active_sequence;
            let here = b.versions.iter().rev().find(|v| Some(v.sequence) == active && present(s, v));
            here.or_else(|| current(s, b)).ok_or_else(|| bad(cmd, "no version has been built yet: editorial.apply builds the plan"))?
        }
        Some(Value::String(id)) => b.version(id).ok_or_else(|| bad(cmd, format!("no version `{}`; there are {}", short(id, 40), list())))?,
        Some(_) => return Err(bad(cmd, format!("`{key}` must be a version id like \"v2\""))),
    };
    if !present(s, v) {
        return Err(bad(cmd, format!("version {} was undone or its sequence deleted; edit.redo brings an undone one back. There are {}", v.id, list())));
    }
    Ok(v)
}

/// The version work goes on from: the one on screen, else the newest that comes from the one
/// chosen as strongest, else the newest that was not turned down.
fn current<'a>(s: &Session, b: &'a Editorial) -> Option<&'a Version> {
    let there = || b.versions.iter().rev().filter(|v| present(s, v));
    let good = || there().filter(|v| v.verdict != Verdict::Rejected);
    let chosen = good().find(|v| matches!(v.verdict, Verdict::Keeper | Verdict::Final));
    good()
        .find(|v| Some(v.sequence) == s.state.active_sequence)
        .or_else(|| chosen.and_then(|k| good().find(|v| b.line_of(&v.id).contains(&k.id))))
        .or_else(|| good().next())
        .or_else(|| there().next())
}

/// After an undo that removed the sequence on screen: show the version it was made from rather
/// than whichever sequence comes first.
pub(crate) fn show_a_version(s: &mut Session, was: Option<ItemId>) {
    let Some(b) = book(s) else { return };
    if was.is_none() || s.state.active_sequence == was || was.is_some_and(|q| s.project.sequence(q).is_some()) {
        return;
    }
    let Some(gone) = b.versions.iter().rev().find(|v| Some(v.sequence) == was) else { return };
    let parent = gone.parent.as_deref().and_then(|id| b.version(id)).filter(|v| present(s, v));
    if let Some(v) = parent.or_else(|| current(s, &b)) {
        show(s, v.sequence);
    }
}

/// After a redo that built a version again: show it, as building it did.
pub(crate) fn show_the_redone(s: &mut Session, before: &filmagic_project::Project) {
    let Some(b) = book(s) else { return };
    if let Some(v) = b.versions.iter().rev().find(|v| present(s, v) && before.sequence(v.sequence).is_none()) {
        show(s, v.sequence);
    }
}

fn show(s: &mut Session, q: ItemId) {
    s.state.active_sequence = Some(q);
    if !s.state.open_sequences.contains(&q) {
        s.state.open_sequences.push(q);
    }
    s.fix_state();
}

/// `story.board` laid out frames of `item` (its media, or a sequence): remember it, so that a
/// review can say what was looked at and what was not. Only once there is a notebook.
pub(crate) fn looked(s: &mut Session, item: ItemId, from: Tick, to: Tick, frames: usize) {
    if s.project.editorial.is_none() || frames == 0 {
        return;
    }
    let print = s.project.sequence(item).map_or_else(|| stamp(s, item), print_of);
    let look = filmagic_project::editorial::Look { item, span: Span::new(from, to), frames: u32::try_from(frames).unwrap_or(u32::MAX), print };
    let _ = s.note(|b| {
        // the same frames again add nothing
        if !b.looks.contains(&look) {
            b.looks.push(look);
            let over = b.looks.len().saturating_sub(2000);
            b.looks.drain(..over);
        }
        Ok(())
    });
}

/// The spans in `spans` joined where they touch, in order.
fn joined(mut spans: Vec<Span>) -> Vec<Span> {
    spans.sort_by_key(|s| s.from);
    let mut out: Vec<Span> = Vec::new();
    for s in spans.into_iter().filter(|s| !s.is_empty()) {
        match out.last_mut() {
            Some(l) if s.from <= l.to => l.to = l.to.max(s.to),
            _ => out.push(s),
        }
    }
    out
}

/// Seconds of `whole` that `parts` cover.
fn covered(whole: Span, parts: Vec<Span>) -> f64 {
    let cut = parts.into_iter().map(|p| Span::new(p.from.max(whole.from), p.to.min(whole.to))).collect();
    joined(cut).iter().map(|s| s.len().seconds()).sum()
}

// ---------- where things stand ----------

/// What to do next.
struct Step {
    stage: &'static str,
    next: Vec<Value>,
    unresolved: Vec<String>,
}

fn suggest(command: &str, params: Value, why: &str) -> Value {
    json!({"command": command, "params": params, "why": why})
}

/// Footage the project holds: items with a file or generator behind them.
fn footage(s: &Session) -> Vec<ItemId> {
    s.project.items.iter().filter(|(_, i)| i.as_media().is_some()).map(|(id, _)| *id).collect()
}

/// The stage the work is in and the sensible next commands, from what the notebook holds.
fn advise(s: &Session) -> Step {
    let step = |stage, next: Vec<Value>| Step { stage, next, unresolved: Vec::new() };
    let Some(b) = book(s).filter(|b| b.brief.is_some()) else {
        return step("start", vec![suggest("editorial.begin", json!({"request": "…"}), "write down what was asked before touching the timeline")]);
    };
    let items = footage(s);
    if items.is_empty() {
        return step("understand", vec![suggest("file.import", json!({"paths": ["…"]}), "there is no footage in the project yet")]);
    }
    let planned = b.plan.as_ref().is_some_and(|p| !p.shots.is_empty());
    if b.observations.is_empty() && b.moments.is_empty() && !planned {
        return step(
            "understand",
            vec![
                suggest("editorial.inspect", json!({}), "an overview of all footage: lengths, sound, speech, where it changes"),
                suggest("story.board", json!({"item": items.first().map(|i| i.0), "path": "…png"}), "look at the footage (over MCP: the story_board tool)"),
                suggest("editorial.annotate", json!({"observations": []}), "write down what is there, with times and how you know"),
            ],
        );
    }
    if b.moments.is_empty() && !planned {
        return step("select", vec![suggest("editorial.moments", json!({"add": []}), "name the stretches that matter and why; protect what must survive")]);
    }
    let Some(plan) = b.plan.as_ref().filter(|p| !p.shots.is_empty()) else {
        return step("plan", vec![suggest("editorial.plan", json!({"set": {}}), "a premise, a few beats, and shots each with a reason")]);
    };
    let Some(v) = current(s, &b).filter(|v| v.plan.revision >= plan.revision) else {
        return Step {
            stage: "assemble",
            next: vec![
                suggest("editorial.validate", json!({}), "check the plan against the brief, the protected moments and the footage"),
                suggest("editorial.apply", json!({}), "build it into a sequence of its own (one undo step)"),
            ],
            unresolved: plan.open.clone(),
        };
    };
    after_build(s, &b, v)
}

/// [`advise`] once a version exists: review it, revise it, or finish.
fn after_build(s: &Session, b: &Editorial, v: &Version) -> Step {
    let open = review::open_findings(s, b, v);
    let unresolved: Vec<String> = v.plan.open.iter().cloned().chain(open.iter().map(|f| format!("{} ({}): {}", f.id, f.seat, short(&f.text, 160)))).collect();
    let print = s.project.sequence(v.sequence).map(print_of);
    let reviewed = b.reviews.iter().any(|r| r.version == v.id && Some(r.print) == print && !(r.findings.is_empty() && r.strengths.is_empty()));
    if !reviewed {
        let next = vec![
            suggest("editorial.review", json!({"version": v.id}), "what can be measured in this cut, and the questions to answer by looking at it"),
            suggest("story.board", json!({"path": "…png"}), "see the cut, one frame per shot (over MCP: the story_board tool)"),
        ];
        return Step { stage: "critique", next, unresolved };
    }
    let serious = open.iter().any(|f| f.severity != Severity::Minor);
    if serious && cycles_left(s, b) > 0 {
        let next = vec![suggest(
            "editorial.revise",
            json!({"version": v.id, "hypothesis": "…", "patch": []}),
            "change only what the open findings are about, and say what should get better",
        )];
        return Step { stage: "revise", next, unresolved };
    }
    let mut next = vec![suggest("editorial.finish", json!({"version": v.id}), "check it is ready to deliver and get a plain summary for the person")];
    if serious {
        next.insert(
            0,
            suggest("editorial.compare", json!({}), "the revision budget is spent: compare the versions, keep the strongest and ask the person about the rest"),
        );
    }
    Step { stage: "verify", next, unresolved }
}

/// Revisions made since the person last spoke, and how many are left.
fn cycles_left(s: &Session, b: &Editorial) -> u32 {
    let limit = if b.max_cycles == 0 { DEFAULT_CYCLES } else { b.max_cycles };
    // the person's own feedback starts a new count: only the agent's own rounds are bounded
    let own = b.versions.iter().rev().filter(|v| present(s, v)).take_while(|v| v.parent.is_some() && v.feedback.is_empty()).count();
    limit.saturating_sub(u32::try_from(own).unwrap_or(u32::MAX))
}

/// Put `stage`, `next` and what is unresolved into a reply.
fn guided(s: &Session, mut out: Value) -> Value {
    let step = advise(s);
    if let Some(o) = out.as_object_mut() {
        o.insert("stage".into(), json!(step.stage));
        if !step.unresolved.is_empty() {
            o.insert("unresolved".into(), json!(step.unresolved));
        }
        o.entry("next").or_insert_with(|| json!(step.next));
    }
    out
}

fn status(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &[], "editorial.status")?;
    let Some(b) = book(s).filter(|b| b.brief.is_some()) else {
        return Ok(guided(
            s,
            json!({
                "note": "no editorial work in this project yet. For a creative request (\"make a warm film of our trip\") begin with editorial.begin; a precise edit needs none of this: run its command",
            }),
        ));
    };
    let brief = b.brief.as_ref().map(brief::brief_json).unwrap_or(Value::Null);
    let mut standing: Map<String, Value> = Map::new();
    for m in &b.moments {
        let k = notes::standing_name(m.standing);
        let n = standing.get(k).and_then(Value::as_u64).unwrap_or(0);
        standing.insert(k.into(), json!(n + 1));
    }
    let gone = b.observations.iter().filter(|o| stale(s, o.item, o.stamp)).count();
    let cur = current(s, &b);
    let versions: Vec<Value> = b.versions.iter().map(|v| build::version_json(s, v)).collect();
    let open = cur.map(|v| review::open_findings(s, &b, v).into_iter().map(review::finding_json).collect::<Vec<_>>()).unwrap_or_default();
    let mut out = json!({
        "brief": brief,
        "evidence": {"observations": b.observations.len(), "outOfDate": gone},
        "coverage": notes::coverage(s, &b),
        "moments": {"total": b.moments.len(), "standing": standing, "protected": b.moments.iter().filter(|m| m.protect.is_some()).map(|m| json!({"moment": m.id, "title": m.title})).collect::<Vec<_>>()},
        "plan": b.plan.as_ref().map(|p| json!({"revision": p.revision, "premise": p.premise, "shots": p.shots.len(), "beats": p.beats.len(), "cues": p.cues.len(), "built": cur.is_some_and(|v| v.plan.revision >= p.revision)})),
        "versions": versions,
        "current": cur.map(|v| v.id.clone()),
        "openFindings": open,
        "cycles": {"left": cycles_left(s, &b), "note": "revisions of your own before asking the person; their feedback starts a new count"},
    });
    if gone > 0 {
        out["warnings"] =
            json!([format!("{gone} observations are about media that has changed since: look again before relying on them (editorial.annotate)")]);
    }
    Ok(guided(s, out))
}
