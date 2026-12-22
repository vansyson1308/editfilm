//! `editorial.apply`: a plan becomes a real, editable sequence, through the ordinary commands.
//!
//! The first build makes a new sequence. Every later one copies the cut it improves and changes
//! only what the plan changes ([`super::delta`]): the version before stays as it was, hand edits
//! come along, and one undo takes the whole step back. If any step fails, nothing has changed.

use std::collections::BTreeMap;
use std::sync::Arc;

use filmagic_project::editorial::{Built, Editorial, Plan, Verdict, Version};
use filmagic_project::{ClipId, ItemId, TrackId, TrackItem};
use serde_json::{Value, json};

use super::delta::{self, Hands};
use super::plan::{Check, rate_of, validate};
use super::{MAX_VERSIONS, brief, current, fnv, guided, need_book, only, pick, present, print_of, secs, short, spec, text_p, version_p};
use crate::commands::{CommandSpec, bad};
use crate::recipes::Steps;
use crate::{EngineError, Result, Session};

pub(super) const APPLY: &str = "editorial.apply";

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        APPLY,
        "Build Edit Plan",
        r#"{"name":str? (the sequence's name),"base":versionId? (the cut to change; default the current one),"fresh":bool=false (a cut of its own, from nothing: an alternative),"hypothesis":str? (what this version should do better, and how one would tell),"hands":"stop|keep|replace"="stop" (what to do when the plan changes something that was edited by hand)} -> {version,sequence,changed,kept,seconds,steps}. One undo step; the base version is untouched"#,
        apply,
        true,
    )]
}

/// Commands a shot's `treatments` may run: ones that change how its clip looks or sounds and
/// touch nothing else. A plan is data that may come from a stranger's project file, so nothing
/// here reads or writes files, reaches the network or edits other clips.
const TREATMENTS: &[&str] = &[
    "effects.apply",
    "effects.setParam",
    "effects.addKeyframe",
    "effects.setKeyframe",
    "effects.setInterpolation",
    "effects.toggleAnimation",
    "lumetri.applyPreset",
    "lumetri.setSection",
    "lumetri.applyMatch",
    "clip.fillFrame",
    "clip.fitToFrame",
    "clip.scaleToFrameSize",
    "clip.setTimeInterpolation",
    "essentialSound.setType",
    "essentialSound.set",
    "essentialSound.applyPreset",
];

pub(super) fn treatment_allowed(command: &str) -> std::result::Result<(), String> {
    if TREATMENTS.contains(&command) {
        return Ok(());
    }
    Err(format!(
        "`{}` cannot be a treatment; these can: {}. For anything else build the cut, then run the command on the clip",
        short(command, 60),
        TREATMENTS.join(", ")
    ))
}

pub(super) fn asset_known(s: &Session, asset: &str) -> bool {
    crate::assets::known(s, asset)
}

/// Identifies a clip as it is, wherever it lies: what it shows and what was done to it.
pub(super) fn clip_print(it: &TrackItem) -> u64 {
    let mut it = it.clone();
    (it.id, it.start, it.link, it.group, it.custom_label_color) = (ClipId(0), filmagic_time::Tick::ZERO, None, None, None);
    it.name.clear();
    it.label = filmagic_project::Label::Violet;
    fnv(&[&serde_json::to_vec(&it).unwrap_or_default()])
}

pub(super) fn version_json(s: &Session, v: &Version) -> Value {
    let q = s.project.sequence(v.sequence);
    let mut out = json!({
        "version": v.id, "name": v.name, "sequence": v.sequence.0, "planRevision": v.plan.revision,
        "verdict": serde_json::to_value(v.verdict).unwrap_or_default(),
    });
    match q {
        Some(q) => {
            out["seconds"] = json!(secs(q.duration()));
            let hands = delta::Places::of(q, v);
            let hand: Vec<&String> = v.built.iter().filter(|(id, b)| hands.hands(q, id, b) != Hands::Off).map(|(id, _)| id).collect();
            if !hand.is_empty() {
                out["editedByHand"] = json!(hand);
            }
        }
        None => out["undone"] = json!(true),
    }
    for (k, x) in [("parent", json!(v.parent)), ("hypothesis", json!(v.hypothesis)), ("feedback", json!(v.feedback)), ("exports", json!(v.exports))] {
        if !(x.is_null() || x == json!("") || x == json!([])) {
            out[k] = x;
        }
    }
    out
}

/// What a build is asked to do.
pub(super) struct Job<'a> {
    pub plan: &'a Plan,
    /// The cut it starts from, or a new one.
    pub base: Option<&'a Version>,
    pub name: String,
    pub hands: Policy,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Policy {
    /// Refuse, and say what stands in the way.
    #[default]
    Stop,
    /// The hand edit wins; the plan's change to that decision is not made.
    Keep,
    /// The plan wins.
    Replace,
}

pub(super) fn policy_p(p: &Value, cmd: &str) -> Result<Policy> {
    Ok(pick(p, "hands", &[("stop", Policy::Stop), ("keep", Policy::Keep), ("replace", Policy::Replace)], cmd)?.unwrap_or_default())
}

/// What a build made.
pub(super) struct Made {
    pub sequence: ItemId,
    pub built: BTreeMap<String, Vec<Built>>,
    pub tracks: BTreeMap<String, TrackId>,
    pub report: delta::Report,
    pub steps: Steps,
}

/// Build in the open undo group. The new sequence is active afterwards.
pub(super) fn build(s: &mut Session, book: &Editorial, job: &Job<'_>, cmd: &'static str) -> Result<Made> {
    let mut st = Steps { by: cmd, ..Steps::default() };
    let same_frame = |v: &&Version| {
        let q = s.project.sequence(v.sequence);
        job.plan.frame.as_ref().is_none_or(|f| {
            q.is_some_and(|q| {
                let fps = f.fps.is_none_or(|x| filmagic_time::FrameRate::from_f64(x) == q.settings.frame_rate);
                (q.settings.width, q.settings.height) == (f.width, f.height) && fps
            })
        })
    };
    let reused = job.base.filter(same_frame);
    if let Some(v) = job.base.filter(|_| reused.is_none()) {
        let q = s.project.sequence(v.sequence).ok_or(EngineError::NoSequence)?;
        let hands = delta::Places::of(q, v);
        let hand: Vec<&str> = v.built.iter().filter(|(id, b)| hands.hands(q, id, b) != Hands::Off).map(|(id, _)| id.as_str()).collect();
        if !hand.is_empty() && job.hands != Policy::Replace {
            return Err(bad(
                cmd,
                format!(
                    "another frame shape or rate means a new cut from the plan, without the hand edits to {}: say `hands`: \"replace\" if that is meant",
                    hand.join(", ")
                ),
            ));
        }
        st.notes.push("the frame shape or rate changed, so the cut was built anew".into());
    }
    let sequence = match reused {
        Some(v) => copy_of(s, &mut st, v, &job.name)?,
        None => new_sequence(s, &mut st, book, job)?,
    };
    let empty = Version::none();
    let mut d = delta::Delta::new(s, book, reused.unwrap_or(&empty), job.plan, job.hands)?;
    d.run(s, &mut st)?;
    let (built, tracks, report) = d.finish(s)?;
    Ok(Made { sequence, built, tracks, report, steps: st })
}

trait Nothing {
    fn none() -> Self;
}

impl Nothing for Version {
    /// The version before the first: nothing built.
    fn none() -> Self {
        Version {
            id: String::new(),
            name: String::new(),
            sequence: ItemId(0),
            plan: Arc::new(Plan::default()),
            brief_revision: 0,
            parent: None,
            hypothesis: String::new(),
            feedback: String::new(),
            built: BTreeMap::new(),
            tracks: BTreeMap::new(),
            verdict: Verdict::Draft,
            exports: Vec::new(),
        }
    }
}

fn opened(s: &mut Session, st: &mut Steps, r: &Value) -> Result<ItemId> {
    let id = r["sequence"].as_u64().or_else(|| r["item"].as_u64()).map(ItemId).ok_or(EngineError::NoSequence)?;
    if s.state.active_sequence != Some(id) {
        st.must(s, "work in it", "sequence.open", json!({"item": id.0}))?;
    }
    Ok(id)
}

fn copy_of(s: &mut Session, st: &mut Steps, v: &Version, name: &str) -> Result<ItemId> {
    if s.state.active_sequence != Some(v.sequence) {
        st.must(s, "the cut to improve", "sequence.open", json!({"item": v.sequence.0}))?;
    }
    let r = st.must(s, "keep the version before as it is", "story.shadowCut", json!({"name": name}))?;
    opened(s, st, &r)
}

fn new_sequence(s: &mut Session, st: &mut Steps, book: &Editorial, job: &Job<'_>) -> Result<ItemId> {
    let rate = rate_of(s, book, job.plan);
    let mut p = json!({"name": job.name, "place": false, "video": 3, "audio": 1, "fps": rate.as_f64()});
    let first = job.plan.shots.first().map(|x| x.item).ok_or_else(|| bad(APPLY, "the plan has no shots"))?;
    let media = s.project.item(first).is_some_and(|i| !matches!(i.kind, filmagic_project::ItemKind::Sequence(_)));
    if media {
        p["fromItem"] = json!(first.0);
    }
    let size = job.plan.frame.as_ref().map(|f| (f.width, f.height)).or_else(|| if media { None } else { filmagic_render::source_size(&s.project, first) });
    if let Some((w, h)) = size {
        (p["width"], p["height"]) = (json!(w), json!(h));
    }
    let r = st.must(s, "a sequence of its own", "file.newSequence", p)?;
    opened(s, st, &r)
}

/// Build the plan, answer what it did, and take it all back.
pub(super) fn dry_run(s: &mut Session, book: &Editorial, plan: &Plan) -> Result<Value> {
    let clean = !s.is_dirty();
    let base = current(s, book).cloned();
    let mut answer = Value::Null;
    let r: Result<()> = s.edit_group("Dry Run", |s| {
        let job = Job { plan, base: base.as_ref(), name: "Dry run".into(), hands: Policy::Stop };
        let made = build(s, book, &job, "editorial.validate")?;
        answer = json!({"wouldBuild": made.report.json(), "steps": made.steps.list, "notes": made.steps.notes, "warnings": made.steps.warnings});
        // an error is what takes a group back
        Err(EngineError::Other(TAKEN_BACK.into()))
    });
    if clean {
        s.saved_revision = s.revision;
    }
    match r {
        Err(EngineError::Other(m)) if m == TAKEN_BACK => {
            answer["note"] = json!("built to see whether it can be, and taken back: nothing has changed");
            Ok(answer)
        }
        Err(e) => Ok(json!({"fails": e.to_string(), "note": "nothing has changed"})),
        Ok(()) => Ok(answer),
    }
}

const TAKEN_BACK: &str = "dry run taken back";

/// What is said about a new version besides its plan.
#[derive(Default)]
pub(super) struct About {
    pub name: Option<String>,
    pub hypothesis: String,
    pub feedback: String,
    pub hands: Policy,
}

/// Validate a plan, build it as one undo step, and write the version down.
pub(super) fn make(s: &mut Session, book: &Editorial, plan: &Arc<Plan>, base: Option<&Version>, about: About, cmd: &'static str) -> Result<Value> {
    if book.versions.len() >= MAX_VERSIONS {
        return Err(bad(cmd, format!("the notebook holds at most {MAX_VERSIONS} versions")));
    }
    let check: Check = validate(s, book, plan);
    if !check.errors.is_empty() {
        return Err(bad(cmd, check.refusal()));
    }
    let id = format!("v{}", book.versions.iter().filter_map(|v| v.id.strip_prefix('v')?.parse::<u32>().ok()).max().unwrap_or(0).saturating_add(1));
    let name = about.name.unwrap_or_else(|| format!("Edit {id}"));
    let job = Job { plan, base, name: name.clone(), hands: about.hands };
    let label = format!("Build {name}");
    let clean = !s.is_dirty();
    let made = s.edit_group(&label, |s| build(s, book, &job, cmd));
    if made.is_err() && clean {
        // it was all taken back: what was saved is still what there is
        s.saved_revision = s.revision;
    }
    let made = made?;
    let version = Version {
        id: id.clone(),
        name,
        sequence: made.sequence,
        plan: plan.clone(),
        brief_revision: book.brief.as_ref().map_or(0, |b| b.revision),
        parent: base.map(|b| b.id.clone()),
        hypothesis: about.hypothesis,
        feedback: about.feedback,
        built: made.built,
        tracks: made.tracks,
        verdict: Verdict::Draft,
        exports: Vec::new(),
    };
    let asked = brief::asked_for(book, &version);
    s.note(|e| {
        e.versions.push(version);
        // the plan that is worked on is the one that was built
        if e.plan.as_ref().is_none_or(|p| p.revision <= plan.revision) {
            e.plan = Some(plan.clone());
        }
        Ok(())
    })?;
    let q = s.project.sequence(made.sequence).ok_or(EngineError::NoSequence)?;
    let mut out = json!({
        "version": id,
        "sequence": made.sequence.0,
        "seconds": secs(q.duration()),
        "for": short(&asked, 300),
        "steps": made.steps.list.len(),
        "undo": "edit.undo takes the whole version back; the one before is untouched either way",
    });
    if let (Some(o), Some(r)) = (out.as_object_mut(), made.report.json().as_object()) {
        o.extend(r.clone());
    }
    let mut warnings: Vec<String> =
        check.warnings.iter().map(|w| format!("{}{}", w.decision.as_ref().map(|d| format!("{d}: ")).unwrap_or_default(), w.text)).collect();
    warnings.extend(made.steps.warnings);
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings.iter().take(40).collect::<Vec<_>>());
    }
    if !made.steps.notes.is_empty() {
        out["notes"] = json!(made.steps.notes);
    }
    Ok(out)
}

fn apply(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["name", "base", "fresh", "hypothesis", "hands"], APPLY)?;
    let book = need_book(s, APPLY)?;
    let plan = book.plan.clone().ok_or_else(|| bad(APPLY, "there is no plan yet: write one with editorial.plan {\"set\": …}"))?;
    let fresh = super::flag_p(p, "fresh", false, APPLY)?;
    let name = name_p(p, APPLY)?;
    let base = match (fresh, p.get("base").is_some_and(|v| !v.is_null())) {
        (true, true) => return Err(bad(APPLY, "`fresh` starts from nothing: leave `base` out")),
        (true, false) => None,
        (false, true) => Some(version_p(s, &book, p, "base", APPLY)?.clone()),
        (false, false) => current(s, &book).cloned(),
    };
    // asked again after an interruption: what is there is the answer, not a second copy
    if !fresh && let Some(v) = book.versions.iter().rev().find(|v| v.plan.revision == plan.revision && present(s, v)) {
        if s.state.active_sequence != Some(v.sequence) {
            s.execute("sequence.open", json!({"item": v.sequence.0}))?;
        }
        let mut out = version_json(s, v);
        out["note"] = json!("this plan is already built: nothing was done. Change the plan first, or build a separate cut with `fresh`");
        return Ok(guided(s, out));
    }
    let about = About { name, hypothesis: text_p(p, "hypothesis", 2000, APPLY)?.unwrap_or_default(), feedback: String::new(), hands: policy_p(p, APPLY)? };
    let out = make(s, &book, &plan, base.as_ref(), about, APPLY)?;
    Ok(guided(s, out))
}

pub(super) fn name_p(p: &Value, cmd: &str) -> Result<Option<String>> {
    let name = text_p(p, "name", 120, cmd)?.filter(|n| !n.is_empty());
    if name.as_ref().is_some_and(|n| n.contains(['\n', '\t'])) {
        return Err(bad(cmd, "`name` must be one line"));
    }
    Ok(name)
}

/// Whether the cut of a version is as it was built, or was edited since.
pub(super) fn edited_since(s: &Session, v: &Version, then: u64) -> bool {
    s.project.sequence(v.sequence).is_none_or(|q| print_of(q) != then)
}
