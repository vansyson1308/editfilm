//! `editorial.review`, `.revise`, `.compare` and `.finish`: look at the cut, say what is wrong,
//! change only that, keep the strongest, and hand it over honestly.
//!
//! Filmagic measures what can be measured and asks the questions; the findings are the
//! reviewer's, each with what it rests on. There is no score: a number for a film would be made up.

use std::collections::BTreeSet;
use std::sync::Arc;

use filmagic_project::editorial::{Basis, CutKind, Editorial, Finding, Plan, Review, Role, Severity, Span, Verdict, Version};
use filmagic_project::{Sequence, TrackItem};
use filmagic_time::Tick;
use serde_json::{Map, Value, json};

use super::kept::protected_in;
use super::notes::{bases_p, basis_name};
use super::plan::{next_revision, rate_of, tidy, validate};
use super::{
    brief, build, covered, cycles_left, genres, guided, need_book, need_text, notes, only, pick, present, print_of, round3, secs, short, spec, text_p, texts_p,
    version_p, wire,
};
use crate::commands::{CommandSpec, bad};
use crate::{EngineError, Result, Session};

/// Who sits in the review, and what each asks. The words of the questions are the point: they are
/// answered by looking and listening, not by a command.
const SEATS: &[(&str, &str, &[&str])] = &[
    (
        "viewer",
        "somebody who has never seen the footage",
        &["After one viewing: what is this about, and who?", "Where did you get lost, or stop caring?", "What do you remember a minute later?"],
    ),
    (
        "editor",
        "a film editor",
        &[
            "At each cut: what changed that makes this the right moment to cut?",
            "Which shot could go without anyone missing it?",
            "Is a reaction cut off before it has happened?",
            "Does the last shot end the film, or does the film just stop?",
        ],
    ),
    (
        "sound",
        "a sound designer",
        &[
            "What is already in the original sound, and can it be heard?",
            "Does music tell the viewer what to feel before they could feel it?",
            "Does a silence that matters stay silent?",
            "Can you hear any cut?",
        ],
    ),
    (
        "director",
        "the creative director, holding the brief",
        &[
            "Is this the film the person asked for, in their words?",
            "Is anything here because it was available rather than needed?",
            "Would the people in it recognise themselves?",
        ],
    ),
    (
        "technical",
        "technical quality control",
        &[
            "Black or repeated frames, wrong exposure, clipped sound?",
            "Is every word on screen spelled right, and long enough to read?",
            "Does it play in the frame it will be watched in?",
        ],
    ),
];

const SEVERITIES: &[(&str, Severity)] = &[("blocking", Severity::Blocking), ("important", Severity::Important), ("minor", Severity::Minor)];
const REVIEW: &str = "editorial.review";
const REVISE: &str = "editorial.revise";
/// Longest cut whose sound a review measures without being asked.
const MAX_MIX_SECONDS: f64 = 600.0;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        spec(
            REVIEW,
            "Review Cut",
            r#"{"version":id?} (what is measured in the cut, how much of it was looked at, and what each seat asks) | {"version":id?,"findings":[{"seat":"viewer|editor|sound|director|technical","severity":"blocking|important|minor"="important","text":str,"basis":"frames|watched|listened|transcript|measured|told|reasoned"|[…],"fromSeconds":f64?,"toSeconds":f64? (in the cut),"decisions":[id]?,"suggestion":str?}],"strengths":[str]? (what must survive the next revision),"settle":[{"id":findingId,"how":str}]?} | "sound":bool=true (measure the mix)"#,
            review,
            true,
        ),
        spec(
            REVISE,
            "Revise Cut",
            r#"{"patch":[…] (as in editorial.plan: only what changes),"hypothesis":str (what gets better, and how one would tell),"feedback":str? (the person's words, when they asked for it),"version":id? (the cut to improve),"settles":[findingId]?,"name":str?,"hands":"stop|keep|replace"="stop"} -> a new version; every decision the patch does not name keeps its clips, and the version before stays"#,
            revise,
            true,
        ),
        spec(
            "editorial.compare",
            "Compare Versions",
            r#"{"a":versionId?,"b":versionId? (default: the current cut and the one it came from),"choose":versionId? (make it the strongest and show it),"reject":versionId?,"why":str?} -> the decisions that differ, and what that does to length, cuts, music and silence"#,
            compare,
            true,
        ),
        spec(
            "editorial.finish",
            "Finish Edit",
            r#"{"version":id?,"exported":str? (name of the file you exported),"anyway":bool=false (deliver with what is open, which is then said)} -> {ready,stands,summary (what to tell the person, in plain words),checked,notChecked,rights,export}"#,
            finish,
            true,
        ),
    ]
}

/// Findings about a version or the ones it came from that nothing settled.
pub(super) fn open_findings<'a>(s: &Session, b: &'a Editorial, v: &Version) -> Vec<&'a Finding> {
    let line = b.line_of(&v.id);
    // what a version settled is open again where that version is not: undone, or on another branch
    let there = |id: &String| line.contains(id) && b.version(id).is_some_and(|v| present(s, v));
    let settled = |f: &Finding| !f.settled.is_empty() && (f.settled_in.is_empty() || f.settled_in.iter().any(there));
    let of = b.reviews.iter().filter(|r| line.contains(&r.version));
    let mut out: Vec<&Finding> = of.flat_map(|r| r.findings.iter()).filter(|f| !settled(f)).collect();
    out.sort_by_key(|f| f.severity);
    out
}

pub(super) fn finding_json(f: &Finding) -> Value {
    let mut v = json!({
        "id": f.id, "seat": f.seat, "severity": SEVERITIES.iter().find(|s| s.1 == f.severity).map(|s| s.0), "text": f.text,
        "basis": f.basis.iter().map(|b| basis_name(*b)).collect::<Vec<_>>(),
    });
    if let Some(s) = f.span {
        (v["fromSeconds"], v["toSeconds"]) = (json!(secs(s.from)), json!(secs(s.to)));
    }
    for (k, x) in [("decisions", json!(f.decisions)), ("suggestion", json!(f.suggestion)), ("settled", json!(f.settled))] {
        if !(x == json!("") || x == json!([])) {
            v[k] = x;
        }
    }
    v
}

fn finding_p(v: &Value, plan: &Plan) -> Result<Finding> {
    only(v, &["seat", "severity", "text", "basis", "fromSeconds", "toSeconds", "decisions", "suggestion"], REVIEW)?;
    let seats: Vec<(&str, &str)> = SEATS.iter().map(|s| (s.0, s.0)).collect();
    let basis = bases_p(v, REVIEW)?;
    if basis.is_empty() {
        return Err(bad(REVIEW, "a finding needs `basis`: what it rests on (frames, watched, listened, transcript, measured, told or reasoned)"));
    }
    let decisions = texts_p(v, "decisions", REVIEW)?.unwrap_or_default();
    if let Some(d) = decisions.iter().find(|d| !plan.decisions().any(|x| x == d.as_str())) {
        return Err(bad(REVIEW, format!("`decisions`: `{}` is not in the plan of this version", short(d, 40))));
    }
    let timed = ["fromSeconds", "toSeconds"].iter().any(|k| v.get(k).is_some_and(|x| !x.is_null()));
    Ok(Finding {
        id: String::new(),
        seat: pick(v, "seat", &seats, REVIEW)?.ok_or_else(|| bad(REVIEW, "a finding needs `seat`: viewer, editor, sound, director or technical"))?.to_string(),
        severity: pick(v, "severity", SEVERITIES, REVIEW)?.unwrap_or_default(),
        text: need_text(v, "text", 2000, "what is wrong, where, and for whom", REVIEW)?,
        span: timed.then(|| wire::span_p(v, None, REVIEW)).transpose()?,
        decisions,
        basis,
        suggestion: text_p(v, "suggestion", 2000, REVIEW)?.unwrap_or_default(),
        settled: String::new(),
        settled_in: Vec::new(),
    })
}

fn review(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["version", "findings", "strengths", "settle", "sound"], REVIEW)?;
    let b = need_book(s, REVIEW)?;
    let v = version_p(s, &b, p, "version", REVIEW)?.clone();
    let sound = super::flag_p(p, "sound", true, REVIEW)?;
    let writes = ["findings", "strengths", "settle"].iter().any(|k| p.get(k).is_some_and(|x| !x.is_null()));
    if !writes {
        return ask(s, &b, &v, sound);
    }
    let list = |k: &str| -> Result<Vec<Value>> {
        match p.get(k) {
            None | Some(Value::Null) => Ok(Vec::new()),
            Some(Value::Array(a)) if a.len() <= 200 => Ok(a.clone()),
            Some(_) => Err(bad(REVIEW, format!("`{k}` must be a list of at most 200 entries"))),
        }
    };
    let findings = list("findings")?.iter().map(|f| finding_p(f, &v.plan)).collect::<Result<Vec<_>>>()?;
    let settle = list("settle")?.iter().map(settle_p).collect::<Result<Vec<_>>>()?;
    let known = |id: &str| b.reviews.iter().any(|r| r.findings.iter().any(|f| f.id == id));
    if let Some((id, _)) = settle.iter().find(|x| !known(&x.0)) {
        return Err(bad(REVIEW, format!("no finding `{}`", short(id, 40))));
    }
    let strengths = texts_p(p, "strengths", REVIEW)?.unwrap_or_default();
    let print = s.project.sequence(v.sequence).map_or(0, print_of);
    let seen = frames_seen(s, &b, &v);
    let mut warnings = Vec::new();
    if seen == 0 && findings.iter().any(|f| f.basis.contains(&Basis::Frames)) {
        warnings.push("no frames of this version, as it is now, were laid out: look at it (story.board) before saying what is seen in it");
    }
    if findings.iter().any(|f| f.basis.contains(&Basis::Listened) || f.basis.contains(&Basis::Watched)) {
        warnings.push("“listened” and “watched” are your word: Filmagic hands out frames and measurements, not sound");
    }
    let ids = s.note(|e| {
        for (id, how) in &settle {
            for f in e.reviews.iter_mut().flat_map(|r| r.findings.iter_mut()).filter(|f| f.id == *id) {
                settle_in(f, how.clone(), &v.id);
            }
        }
        if findings.is_empty() && strengths.is_empty() {
            return Ok(Vec::new());
        }
        let mut ids = Vec::new();
        let mut findings = findings;
        for f in &mut findings {
            f.id = e.fresh("f");
            ids.push(f.id.clone());
        }
        let id = e.fresh("r");
        e.reviews.push(Review { id, version: v.id.clone(), print, findings, strengths, measured: Value::Null });
        Ok(ids)
    })?;
    let b = need_book(s, REVIEW)?;
    let mut out = json!({"version": v.id, "added": ids, "open": open_findings(s, &b, &v).into_iter().map(finding_json).collect::<Vec<_>>()});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(guided(s, out))
}

fn settle_in(f: &mut Finding, how: String, version: &str) {
    f.settled = how;
    if !f.settled_in.iter().any(|v| v == version) {
        f.settled_in.push(version.to_string());
    }
}

fn settle_p(v: &Value) -> Result<(String, String)> {
    only(v, &["id", "how"], REVIEW)?;
    Ok((need_text(v, "id", 40, "the finding", REVIEW)?, need_text(v, "how", 1000, "how it was settled, or why it is left", REVIEW)?))
}

/// Frames of this very cut that were laid out to be looked at.
fn frames_seen(s: &Session, b: &Editorial, v: &Version) -> u64 {
    let now = s.project.sequence(v.sequence).map(print_of);
    b.looks.iter().filter(|l| l.item == v.sequence && Some(l.print) == now).map(|l| u64::from(l.frames)).sum()
}

/// What can be measured, and what has to be asked.
fn ask(s: &mut Session, b: &Editorial, v: &Version, sound: bool) -> Result<Value> {
    let q = s.project.sequence(v.sequence).ok_or(EngineError::NoSequence)?.clone();
    let measured = measure(s, b, v, &q, sound)?;
    let frames = frames_seen(s, b, v);
    let mut seats: Vec<Value> = SEATS.iter().map(|(seat, who, asks)| json!({"seat": seat, "who": who, "asks": asks})).collect();
    let of = b.brief.as_ref().map(|x| x.genres.clone()).unwrap_or_default();
    for g in genres::GENRES.iter().filter(|g| of.iter().any(|x| x == g.id)) {
        seats.push(json!({"seat": "director", "who": format!("somebody who knows a good {}", g.title.to_lowercase()), "asks": g.questions}));
    }
    let beats: Vec<Value> = v
        .plan
        .beats
        .iter()
        .map(|x| json!({"beat": x.id, "ask": format!("Does it do this: {}{}", x.purpose, if x.feeling.is_empty() { String::new() } else { format!(" (meant to feel: {})", x.feeling) })}))
        .collect();
    let curves: Vec<Value> = v
        .plan
        .curves
        .iter()
        .map(|c| json!({"curve": c.name, "note": c.note, "ask": "watch for it: these levels are what the author meant, not something measured"}))
        .collect();
    let mut checked = vec!["lengths, joins, gaps, titles' safety, protected moments: measured".to_string()];
    checked.push(if frames > 0 {
        format!("{frames} frames of this cut were laid out to be looked at")
    } else {
        "nobody has looked at this cut yet: story.board lays it out".into()
    });
    let out = json!({
        "version": v.id,
        "sequence": v.sequence.0,
        "askedFor": brief::asked_for(b, v),
        "hypothesis": v.hypothesis,
        "measured": measured,
        "coverage": {"framesOfThisCut": frames, "note": checked},
        "seats": seats,
        "beats": beats,
        "curves": curves,
        "open": open_findings(s, b, v).into_iter().map(finding_json).collect::<Vec<_>>(),
        "how": "look at the cut, answer as each seat in turn, and send what you find as `findings`: where, what is wrong for whom, what it rests on. Say what you could not check. Send `strengths` too: the next revision must not lose them",
    });
    Ok(guided(s, out))
}

fn measure(s: &mut Session, b: &Editorial, v: &Version, q: &Sequence, sound: bool) -> Result<Value> {
    let shots = crate::story::shots(&s.project, q)?;
    let flash: Vec<Value> =
        shots.iter().filter(|x| x.clip.is_some() && x.end - x.start < q.frame_rate().tick_of(6)).take(20).map(|x| json!(secs(x.start))).collect();
    let black: Vec<Value> = shots.iter().filter(|x| x.clip.is_none()).take(20).map(|x| json!([secs(x.start), secs(x.end)])).collect();
    let mut out = json!({"figures": figures(q, &v.plan)});
    for (k, x) in [("shotsOfLessThanSixFramesAt", flash), ("blackAt", black)] {
        if !x.is_empty() {
            out[k] = json!(x);
        }
    }
    let protected = protected_in(s, b, q);
    if !protected.is_empty() {
        out["protected"] = json!(protected);
    }
    let was = s.state.active_sequence;
    if was != Some(v.sequence) {
        s.execute("sequence.open", json!({"item": v.sequence.0}))?;
    }
    if !q.video_tracks.iter().skip(1).all(|t| t.items.is_empty()) || !q.caption_tracks.is_empty() {
        match s.execute("layout.check", json!({})) {
            Ok(r) => out["layout"] = json!({"warnings": r["warnings"]}),
            Err(e) => out["layout"] = json!({"notMeasured": e.to_string()}),
        }
    }
    if sound {
        let heard = q.audio_tracks.iter().any(|t| !t.items.is_empty());
        out["mix"] = match (heard, q.duration().seconds() <= MAX_MIX_SECONDS) {
            (false, _) => json!({"note": "the cut has no sound at all"}),
            (_, false) => json!({"notMeasured": "a cut of more than ten minutes: run mix.check on parts of it"}),
            _ => match s.execute("mix.check", json!({})) {
                Ok(r) => json!({"mix": r["mix"], "roles": r["roles"], "warnings": r["warnings"]}),
                Err(e) => json!({"notMeasured": e.to_string()}),
            },
        };
    }
    if let Some(w) = was.filter(|w| *w != v.sequence) {
        s.execute("sequence.open", json!({"item": w.0}))?;
    }
    out["note"] = json!("figures, not a judgement: a slow cut is not a dull one, and a loud moment is not an important one");
    Ok(out)
}

/// The shape of a cut in numbers.
fn figures(q: &Sequence, plan: &Plan) -> Value {
    let whole = Span::new(Tick::ZERO, q.duration());
    let len = whole.len().seconds().max(0.001);
    let of = |role: Role| -> f64 {
        let ids: BTreeSet<_> = plan.cues.iter().filter(|c| c.role == role).filter_map(|c| c.item).collect();
        let kind = filmagic_project::essential::AudioType::Music;
        let is = |i: &&TrackItem| i.enabled && (ids.contains(&i.item) || (role == Role::Music && i.essential.as_ref().is_some_and(|e| e.kind == kind)));
        covered(whole, q.audio_tracks.iter().flat_map(|t| t.items.iter()).filter(is).map(|i| Span::new(i.start, i.end())).collect())
    };
    let story: Vec<f64> = q.video_tracks.first().map(|t| t.items.iter().map(|i| i.duration.seconds()).collect()).unwrap_or_default();
    let split = plan.shots.iter().filter(|x| matches!(x.cut.kind, CutKind::J | CutKind::L)).count();
    json!({
        "seconds": round3(len),
        "shots": story.len(),
        "averageShotSeconds": round3(story.iter().sum::<f64>() / story.len().max(1) as f64),
        "longestShotSeconds": round3(story.iter().copied().fold(0.0, f64::max)),
        "shotsWithTheirOwnSound": plan.shots.iter().filter(|x| x.sound.keep).count(),
        "musicShare": round3(of(Role::Music) / len),
        "splitEdits": split,
        "transitions": q.video_tracks.iter().map(|t| t.transitions.len()).sum::<usize>(),
        "titles": plan.titles.len(),
        "treatedShots": plan.shots.iter().filter(|x| !x.treatments.is_empty()).count(),
    })
}

// ---------- revising ----------

fn revise(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["patch", "hypothesis", "feedback", "version", "settles", "name", "hands"], REVISE)?;
    let b = need_book(s, REVISE)?;
    let base = version_p(s, &b, p, "version", REVISE)?.clone();
    let hypothesis = need_text(p, "hypothesis", 2000, "what should get better, and how one would tell", REVISE)?;
    let feedback = text_p(p, "feedback", 20_000, REVISE)?.unwrap_or_default();
    let ops =
        p.get("patch").filter(|v| v.as_array().is_some_and(|a| !a.is_empty())).ok_or_else(|| bad(REVISE, "need `patch`: the changes, as in editorial.plan"))?;
    if feedback.is_empty() && cycles_left(s, &b) == 0 {
        return Err(bad(
            REVISE,
            "the revisions agreed for this brief are used up. Compare the versions (editorial.compare), keep the strongest, show it to the person and ask: their words, as `feedback`, open a new round (editorial.brief {\"maxCycles\": n} changes the limit)",
        ));
    }
    if let Some(plan) = unbuilt(&b) {
        return Err(bad(
            REVISE,
            format!(
                "the plan was changed (revision {}) and never built, and a revision starts from the plan of a version, so those changes would be lost. Build them with editorial.apply, or drop them with editorial.compare {{\"choose\": \"{}\"}}",
                plan.revision, base.id
            ),
        ));
    }
    let settles = texts_p(p, "settles", REVISE)?.unwrap_or_default();
    let open: BTreeSet<String> = open_findings(s, &b, &base).into_iter().map(|f| f.id.clone()).collect();
    if let Some(id) = settles.iter().find(|id| !open.contains(*id)) {
        return Err(bad(REVISE, format!("`settles`: no open finding `{}` about this version", short(id, 40))));
    }
    let about = build::About { name: build::name_p(p, REVISE)?, hypothesis, feedback: feedback.clone(), hands: build::policy_p(p, REVISE)? };
    // worked out on a copy of the notebook: a revision that cannot be made leaves no trace
    let mut e = (*b).clone();
    if !feedback.is_empty() {
        brief::hear(&mut e, &feedback, &base.id);
    }
    let mut plan = (*base.plan).clone();
    wire::patch(&mut plan, ops, &mut e, REVISE)?;
    if same_film(&plan, &base.plan) {
        return Err(bad(REVISE, "the patch changes nothing"));
    }
    let rate = rate_of(s, &e, &plan);
    tidy(s, &mut plan, rate);
    plan.revision = next_revision(&e);
    let mut out = build::make(s, &e, &Arc::new(plan), Some(&base), about, REVISE)?;
    let made = out["version"].as_str().unwrap_or_default().to_string();
    s.note(|x| {
        (x.next, x.brief) = (e.next, e.brief);
        for f in x.reviews.iter_mut().flat_map(|r| r.findings.iter_mut()).filter(|f| settles.contains(&f.id)) {
            settle_in(f, format!("meant to be settled by {made}"), &made);
        }
        Ok(())
    })?;
    let b = need_book(s, REVISE)?;
    out["from"] = json!(base.id);
    out["cyclesLeft"] = json!(cycles_left(s, &b));
    let strong: Vec<String> = b.reviews.iter().filter(|r| r.version == base.id).flat_map(|r| r.strengths.iter().cloned()).collect();
    if !strong.is_empty() {
        out["mustStillHold"] = json!(strong);
    }
    out["check"] = json!(format!("did it do what it was for? review {made}, and compare it with {}: if it is not better, choose {} again", base.id, base.id));
    Ok(guided(s, out))
}

/// The plan, when it was changed since any version was built from it.
fn unbuilt(b: &Editorial) -> Option<&Plan> {
    b.plan.as_deref().filter(|p| b.versions.iter().all(|v| v.plan.revision < p.revision && !same_film(p, &v.plan)))
}

fn same_film(a: &Plan, b: &Plan) -> bool {
    let mut a = a.clone();
    a.revision = b.revision;
    a == *b
}

// ---------- comparing ----------

/// Decisions of one plan that the other lacks or has otherwise.
fn differences(a: &Plan, b: &Plan) -> Map<String, Value> {
    let index = |p: &Plan| -> Vec<(String, Value)> {
        let v = wire::plan_json(p);
        ["shots", "cutaways", "cues", "titles"]
            .iter()
            .flat_map(|k| v[*k].as_array().cloned().unwrap_or_default())
            .map(|d| (d["id"].as_str().unwrap_or_default().to_string(), d))
            .collect()
    };
    let (x, y) = (index(a), index(b));
    let find = |l: &[(String, Value)], id: &str| l.iter().find(|d| d.0 == id).map(|d| d.1.clone());
    let mut changed = Vec::new();
    for (id, old) in &x {
        let Some(new) = find(&y, id) else { continue };
        if new == *old {
            continue;
        }
        let keys: BTreeSet<&String> = old.as_object().into_iter().chain(new.as_object()).flat_map(|o| o.keys()).collect();
        let fields: Map<String, Value> =
            keys.into_iter().filter(|k| old[k.as_str()] != new[k.as_str()]).map(|k| (k.clone(), json!({"a": old[k.as_str()], "b": new[k.as_str()]}))).collect();
        changed.push(json!({"id": id, "changed": fields}));
    }
    let lone = |l: &[(String, Value)], o: &[(String, Value)]| -> Vec<Value> { l.iter().filter(|d| find(o, &d.0).is_none()).map(|d| d.1.clone()).collect() };
    let order = |p: &Plan, o: &Plan| -> Vec<String> { p.shots.iter().map(|s| s.id.clone()).filter(|id| o.shots.iter().any(|s| s.id == *id)).collect() };
    let mut out = Map::new();
    out.insert("onlyInA".into(), json!(lone(&x, &y)));
    out.insert("onlyInB".into(), json!(lone(&y, &x)));
    out.insert("changed".into(), json!(changed));
    out.insert("sameOrder".into(), json!(order(a, b) == order(b, a)));
    if a.premise != b.premise {
        out.insert("premise".into(), json!({"a": a.premise, "b": b.premise}));
    }
    out
}

/// How much of the footage two cuts share, 0 to 1.
fn shared_footage(a: &Plan, b: &Plan) -> f64 {
    let items: BTreeSet<_> = a.shots.iter().chain(&b.shots).map(|s| s.item).collect();
    let (mut both, mut either) = (0.0, 0.0);
    for i in items {
        let of = |p: &Plan| super::joined(p.shots.iter().filter(|s| s.item == i).map(|s| s.span).collect());
        let (x, y) = (of(a), of(b));
        let sum = |v: &[Span]| v.iter().map(|s| s.len().seconds()).sum::<f64>();
        let common: f64 = x.iter().map(|s| covered(*s, y.clone())).sum();
        both += common;
        either += sum(&x) + sum(&y) - common;
    }
    if either > 0.0 { both / either } else { 0.0 }
}

fn compare(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.compare";
    only(p, &["a", "b", "choose", "reject", "why"], CMD)?;
    let b = need_book(s, CMD)?;
    let why = text_p(p, "why", 1000, CMD)?.unwrap_or_default();
    let given = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    if given("choose") || given("reject") {
        return choose(s, &b, p, &why, CMD);
    }
    let second = version_p(s, &b, p, "b", CMD)?;
    let first = if given("a") {
        version_p(s, &b, p, "a", CMD)?
    } else {
        let parent = second.parent.as_deref().and_then(|id| b.version(id)).filter(|v| present(s, v));
        let other = || b.versions.iter().rev().find(|v| v.id != second.id && present(s, v));
        parent.or_else(other).ok_or_else(|| bad(CMD, "there is only one version: nothing to compare it with"))?
    };
    let q = |v: &Version| s.project.sequence(v.sequence).ok_or(EngineError::NoSequence);
    let (qa, qb) = (q(first)?, q(second)?);
    let shared = shared_footage(&first.plan, &second.plan);
    let mut out = json!({
        "a": {"version": first.id, "name": first.name, "sequence": first.sequence.0, "figures": figures(qa, &first.plan), "protected": protected_in(s, &b, qa)},
        "b": {"version": second.id, "name": second.name, "sequence": second.sequence.0, "figures": figures(qb, &second.plan), "protected": protected_in(s, &b, qb), "hypothesis": second.hypothesis},
        "decisions": differences(&first.plan, &second.plan),
        "sharedFootage": round3(shared),
        "identical": print_of(qa) == print_of(qb),
        "ask": "Which would the person rather keep, and why? Look at both (story.board on each; story.compare {\"with\": sequence} goes shot by shot), then say so with `choose`",
    });
    let line = second.parent.as_deref() == Some(first.id.as_str()) || first.parent.as_deref() == Some(second.id.as_str());
    let d = &out["decisions"];
    if !line && shared > 0.9 && d["sameOrder"] == json!(true) {
        out["warning"] =
            json!("as alternatives these are nearly the same film: a real alternative differs in what it shows, in what order, or in what it lets be heard");
    }
    Ok(guided(s, out))
}

fn choose(s: &mut Session, b: &Editorial, p: &Value, why: &str, cmd: &str) -> Result<Value> {
    let given = |k: &str| -> Result<Option<Version>> {
        if p.get(k).is_some_and(|v| !v.is_null()) { version_p(s, b, p, k, cmd).map(|v| Some(v.clone())) } else { Ok(None) }
    };
    let (keep, drop) = (given("choose")?, given("reject")?);
    let lost = keep.as_ref().and_then(|_| unbuilt(b)).map(|p| p.revision);
    if keep.as_ref().zip(drop.as_ref()).is_some_and(|(k, d)| k.id == d.id) {
        return Err(bad(cmd, "a version cannot be chosen and rejected at once"));
    }
    s.note(|e| {
        for v in &mut e.versions {
            if keep.as_ref().is_some_and(|k| k.id == v.id) {
                v.verdict = Verdict::Keeper;
            } else if keep.is_some() && v.verdict == Verdict::Keeper {
                v.verdict = Verdict::Draft;
            }
            if drop.as_ref().is_some_and(|d| d.id == v.id) {
                v.verdict = Verdict::Rejected;
            }
        }
        // work goes on from the plan of the version that was chosen
        if let Some(k) = &keep {
            let mut plan = (*k.plan).clone();
            if e.plan.as_ref().is_some_and(|now| now.revision > plan.revision) {
                plan.revision = next_revision(e);
                if let Some(v) = e.versions.iter_mut().find(|v| v.id == k.id) {
                    v.plan = Arc::new(plan.clone());
                }
            }
            e.plan = Some(Arc::new(plan));
        }
        Ok(())
    })?;
    if let Some(k) = &keep
        && s.state.active_sequence != Some(k.sequence)
    {
        s.execute("sequence.open", json!({"item": k.sequence.0}))?;
    }
    let mut out = json!({"chosen": keep.map(|k| k.id), "rejected": drop.map(|d| d.id), "why": why});
    if let Some(r) = lost {
        out["warning"] =
            json!(format!("the plan had changes that were never built (revision {r}): they were dropped, and work goes on from the chosen version's plan"));
    }
    Ok(guided(s, out))
}

// ---------- finishing ----------

fn finish(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.finish";
    only(p, &["version", "exported", "anyway"], CMD)?;
    let b = need_book(s, CMD)?;
    let v = version_p(s, &b, p, "version", CMD)?.clone();
    let anyway = super::flag_p(p, "anyway", false, CMD)?;
    let exported = text_p(p, "exported", 1000, CMD)?.filter(|e| !e.is_empty());
    let q = s.project.sequence(v.sequence).ok_or(EngineError::NoSequence)?.clone();
    let stands = standing_in_the_way(s, &b, &v, &q);
    let ready = stands.is_empty();
    let mut out = json!({"version": v.id, "sequence": v.sequence.0, "ready": ready, "stands": stands});
    let (checked, not) = honesty(s, &b, &v, &q);
    out["summary"] = summary(s, &b, &v, &q);
    (out["checked"], out["notChecked"]) = (json!(checked), json!(not));
    out["rights"] = json!(rights(&v.plan));
    if !(ready || anyway) {
        out["note"] = json!("not marked as final: settle what stands in the way, or say `anyway` and tell the person what is open");
        return Ok(guided(s, out));
    }
    s.note(|e| {
        for x in &mut e.versions {
            if x.id == v.id {
                x.verdict = Verdict::Final;
                // the name only: a folder says things about the machine it is on
                if let Some(name) = exported.as_deref().map(file_name)
                    && !x.exports.contains(&name)
                {
                    x.exports.push(name);
                }
            } else if x.verdict == Verdict::Final {
                x.verdict = Verdict::Draft;
            }
        }
        Ok(())
    })?;
    if s.state.active_sequence != Some(v.sequence) {
        s.execute("sequence.open", json!({"item": v.sequence.0}))?;
    }
    out["export"] = json!({"command": "file.exportMedia", "params": {"path": "…/film.mp4"}, "why": "deliver it (over MCP without `wait` for a long film: poll jobs.list), then look at a frame of the file and call editorial.finish {\"exported\": \"film.mp4\"}"});
    out["then"] = json!(
        "tell the person in a few plain sentences what the film is, two or three choices that matter and what was not checked; ask what feels wrong to them"
    );
    Ok(guided(s, out))
}

fn file_name(path: &str) -> String {
    path.rsplit(['/', '\\']).next().unwrap_or(path).to_string()
}

fn standing_in_the_way(s: &Session, b: &Editorial, v: &Version, q: &Sequence) -> Vec<String> {
    let mut out: Vec<String> = validate(s, b, &v.plan).errors.iter().map(|e| e.text.clone()).collect();
    let broken = protected_in(s, b, q);
    out.extend(broken.iter().filter(|m| m["ok"] == json!(false)).map(|m| {
        let why: Vec<&str> = m["why"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        format!("protected moment {} is not whole in the cut as it is now: {}", m["title"], why.join(", "))
    }));
    let print = print_of(q);
    let last = b.reviews.iter().rev().find(|r| r.version == v.id && !(r.findings.is_empty() && r.strengths.is_empty()));
    match last {
        None => out.push("nobody has reviewed this version (editorial.review)".into()),
        Some(r) if build::edited_since(s, v, r.print) && r.print != print => out.push("it was edited after its last review: look at it again".into()),
        _ => {}
    }
    out.extend(open_findings(s, b, v).iter().filter(|f| f.severity == Severity::Blocking).map(|f| format!("open: {}", f.text)));
    out.sort();
    out.dedup();
    out
}

/// What was checked, and what was not: said to the person as it is.
fn honesty(s: &Session, b: &Editorial, v: &Version, q: &Sequence) -> (Vec<String>, Vec<String>) {
    let (mut yes, mut no) = (vec!["the plan against the brief and the protected moments".to_string()], Vec::new());
    let frames = frames_seen(s, b, v);
    if frames > 0 {
        yes.push(format!("{frames} still frames of the finished cut"))
    } else {
        no.push("nobody looked at frames of the finished cut".into())
    }
    let of = || b.reviews.iter().filter(|r| r.version == v.id).flat_map(|r| r.findings.iter());
    if of().any(|f| f.basis.contains(&Basis::Watched)) {
        yes.push("it was watched in motion, by the reviewer's account".into())
    } else {
        no.push("it was not watched in motion: only a person can say how it plays".into())
    }
    let sound = q.audio_tracks.iter().any(|t| !t.items.is_empty());
    if of().any(|f| f.basis.contains(&Basis::Listened)) {
        yes.push("it was listened to, by the reviewer's account".into());
    } else if sound {
        no.push("nobody listened to it: levels can be measured, how it sounds cannot".into());
    }
    let cover = notes::coverage(s, b);
    if cover["itemsNeverLookedAt"].as_u64().unwrap_or(0) > 0 {
        no.push(format!("{} pieces of footage were never looked at", cover["itemsNeverLookedAt"]));
    }
    no.extend(open_findings(s, b, v).iter().filter(|f| f.severity != Severity::Blocking).take(10).map(|f| format!("still open: {}", short(&f.text, 200))));
    (yes, no)
}

/// The choices of a cut in the words they were made with: raw material for a few plain sentences.
fn summary(s: &Session, b: &Editorial, v: &Version, q: &Sequence) -> Value {
    let used: BTreeSet<&str> =
        v.plan.shots.iter().filter_map(|x| x.moment.as_deref()).chain(v.plan.cutaways.iter().filter_map(|x| x.moment.as_deref())).collect();
    let left: Vec<Value> = b
        .moments
        .iter()
        .filter(|m| !used.contains(m.id.as_str()) && m.standing <= filmagic_project::editorial::Standing::Supporting)
        .take(10)
        .map(|m| json!({"moment": m.title, "standing": notes::standing_name(m.standing)}))
        .collect();
    let music: Vec<&str> = v.plan.cues.iter().filter(|c| c.role == Role::Music).map(|c| c.reason.as_str()).collect();
    let kept: Vec<Value> = protected_in(s, b, q).into_iter().filter(|m| m["ok"] == json!(true)).map(|m| m["title"].clone()).collect();
    let mut out = json!({
        "askedFor": brief::asked_for(b, v),
        "about": v.plan.premise,
        "seconds": secs(q.duration()),
        "how": v.plan.beats.iter().map(|x| x.purpose.as_str()).collect::<Vec<_>>(),
        "keptWhole": kept,
        "music": if music.is_empty() { json!("none: the film stands on its own sound") } else { json!(music) },
        "leftOut": left,
    });
    if let Some(parent) = v.parent.as_deref().and_then(|id| b.version(id)) {
        let d = differences(&parent.plan, &v.plan);
        let n = |k: &str| d.get(k).and_then(Value::as_array).map_or(0, Vec::len);
        out["sinceTheVersionBefore"] = json!({"for": v.hypothesis, "changed": n("changed"), "added": n("onlyInB"), "removed": n("onlyInA")});
    }
    out
}

fn rights(plan: &Plan) -> Vec<Value> {
    plan.cues
        .iter()
        .filter(|c| matches!(c.role, Role::Music | Role::Ambience | Role::Effect))
        .map(|c| {
            let known =
                if c.licence.is_empty() && c.asset.is_some() { "as stated by the installed pack: assets.search shows its licence" } else { c.licence.as_str() };
            let says = if known.is_empty() { "nothing is known: do not say it may be published" } else { known };
            json!({"cue": c.id, "role": wire::role_name(c.role), "licence": says})
        })
        .collect()
}
