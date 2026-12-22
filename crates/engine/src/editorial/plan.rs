//! `editorial.plan` and `editorial.validate`: the film as decisions, each with a reason, checked
//! before anything is built.
//!
//! Validation is the part of taste that can be checked: the brief's stated rules, protected
//! moments, claims without evidence, footage that has changed, sounds without a licence. Whether
//! the film is any good is for whoever watches it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;

use filmagic_project::editorial::{Cue, CutKind, Editorial, Moment, Origin, Plan, Role, Span, Standing};
use filmagic_project::{ItemId, ItemKind};
use filmagic_time::{FrameRate, Tick};
use serde_json::{Value, json};

use super::layout::{self, Layout};
use super::{brief, guided, need_book, notes, only, secs, short, spec, stale, wire};
use crate::commands::{CommandSpec, bad};
use crate::{Result, Session};

pub(super) const PLAN_DOC: &str = r#"{} (read it; "part":"shots|cutaways|cues|titles","limit","offset" for a long one) | {"set":{"premise":str (one sentence: what the film says),"structure":str,"frame":{"width","height","fps"?}?,"ending":"straight"|"fade"?,"beats":[{"id":str,"title":str?,"purpose":str (what changes for the viewer),"feeling":str?,"claim":str? (what it asserts happened),"evidence":[observationId|momentId]?}],"shots":[{"id":str?,"beat":beatId?,"moment":momentId? (gives item and times),"item":id?,"fromSeconds":f64?,"toSeconds":f64? (source time),"reason":str,"sound":"keep|mute"|{"keep":bool,"gainDb":n}="keep","speed":f64=1,"cut":"straight|J|L|dissolve|fade"|{"kind","frames","reason"} (how it is entered),"treatments":[{"command":id,"params":{… "$clip" …},"reason":str}]?,"alternatives":[{"moment"|"item","fromSeconds","toSeconds","why"}]?}] (in playing order),"cutaways":[{"id"?,"at":{"shot":id,"edge":"start|end","offsetSeconds":f64},"moment"|"item","fromSeconds","toSeconds","reason":str,"sound":"mute"}]?,"cues":[{"id"?,"role":"music|ambience|effect|voice","item":id|"asset":"pack/item","sourceSeconds":f64=0,"from":{"shot","edge","offsetSeconds"},"to":{…},"gainDb":f64=0,"fadeInSeconds":f64=0,"fadeOutSeconds":f64=0,"duck":bool (music: true),"reason":str,"licence":str?}]?,"titles":[{"id"?,"text":str,"at":{…},"seconds":f64,"place":"lower|center|upper|lower-left|lower-right|upper-left|upper-right"?,"reason":str}]?,"curves":[{"name":str,"points":[{"beat":id,"level":0..1}],"note":str?}]?,"open":[str]? (decisions still open)}} | {"patch":[{"op":"add","shot|cutaway|cue|title":{…},"after|before":shotId|"first":true},{"op":"change","id":str,…fields},{"op":"remove","id":str},{"op":"move","id":shotId,"after|before":shotId|"first":true},{"op":"set","premise"|"beats"|"open"|…}]}"#;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        spec("editorial.plan", "Edit Plan", PLAN_DOC, plan_cmd, true),
        spec(
            "editorial.validate",
            "Validate Edit Plan",
            r#"{"dryRun":bool=false (also build it, answer the commands that ran, and take it all back)} -> {ok,errors:[{code,decision,text}],warnings,length,shots:[{id,fromSeconds,toSeconds}]}"#,
            validate_cmd,
            false,
        ),
    ]
}

fn plan_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.plan";
    only(p, &["set", "patch", "part", "limit", "offset"], CMD)?;
    let book = need_book(s, CMD)?;
    let (set, patch) = (p.get("set").filter(|v| !v.is_null()), p.get("patch").filter(|v| !v.is_null()));
    match (set, patch) {
        (None, None) => return read_plan(s, &book, p, CMD),
        (Some(_), Some(_)) => return Err(bad(CMD, "give `set` (a whole plan) or `patch` (changes to it), not both")),
        _ => {}
    }
    let mut e = (*book).clone();
    let mut new = match (set, patch) {
        (Some(v), _) => wire::plan_p(v, &mut e, CMD)?,
        (_, Some(ops)) => {
            let mut plan = e.plan.as_deref().cloned().ok_or_else(|| bad(CMD, "there is no plan to patch yet: give a whole one with `set`"))?;
            wire::patch(&mut plan, ops, &mut e, CMD)?;
            plan
        }
        _ => Plan::default(),
    };
    let rate = rate_of(s, &e, &new);
    tidy(s, &mut new, rate);
    new.revision = next_revision(&e);
    s.note(|x| {
        x.next = e.next;
        x.plan = Some(Arc::new(new));
        Ok(())
    })?;
    let book = need_book(s, CMD)?;
    let plan = book.plan.clone().unwrap_or_default();
    let check = validate(s, &book, &plan);
    Ok(guided(s, check.json(&plan)))
}

/// A length read from a container is often a frame off, and a stretch given to the last
/// millisecond rounds past the end: pull such ends back to the last whole frame there is.
pub(super) fn tidy(s: &Session, plan: &mut Plan, rate: FrameRate) {
    let frame = rate.frame_duration();
    let shots = plan.shots.iter_mut().map(|x| (x.item, &mut x.span));
    for (item, span) in shots.chain(plan.cutaways.iter_mut().map(|x| (x.item, &mut x.span))) {
        let Some(len) = notes::media_len(s, item) else { continue };
        let over = span.from + rate.snap_nearest(span.len()).max(frame) - len;
        if over > Tick::ZERO && over <= frame + frame && len - span.from >= frame {
            span.to = span.from + rate.snap(len - span.from);
        }
    }
}

/// Past every plan so far, built or not.
pub(super) fn next_revision(e: &Editorial) -> u32 {
    let last = e.versions.iter().map(|v| v.plan.revision).chain(e.plan.iter().map(|p| p.revision)).max().unwrap_or(0);
    last.saturating_add(1)
}

fn read_plan(s: &Session, book: &Editorial, p: &Value, cmd: &str) -> Result<Value> {
    let Some(plan) = &book.plan else {
        return Ok(guided(s, json!({"plan": null, "note": "no plan yet: write one with `set`"})));
    };
    let mut full = wire::plan_json(plan);
    let part = super::text_p(p, "part", 20, cmd)?.filter(|t| !t.is_empty());
    let out = match part.as_deref() {
        Some(k @ ("shots" | "cutaways" | "cues" | "titles")) => {
            let all = full.get_mut(k).and_then(Value::as_array_mut).map(std::mem::take).unwrap_or_default();
            let (some, paging) = super::page(&all, p, 50, cmd)?;
            json!({"part": k, k: some, "page": paging, "revision": plan.revision})
        }
        Some(_) => return Err(bad(cmd, "`part` must be shots, cutaways, cues or titles")),
        None if plan.shots.len() > 60 => {
            json!({"plan": wire::meta_json(plan), "revision": plan.revision, "shots": plan.shots.len(), "note": "a long plan: read its shots with `part`, `limit` and `offset`"})
        }
        None => json!({"plan": full, "revision": plan.revision}),
    };
    Ok(guided(s, out))
}

// ---------- validation ----------

pub(super) struct Issue {
    pub code: &'static str,
    pub decision: Option<String>,
    pub text: String,
}

impl Issue {
    fn json(&self) -> Value {
        json!({"code": self.code, "decision": self.decision, "text": self.text})
    }
}

/// What is wrong with a plan (`errors`: it cannot or must not be built) and what to think about.
#[derive(Default)]
pub(super) struct Check {
    pub errors: Vec<Issue>,
    pub warnings: Vec<Issue>,
    pub layout: Layout,
}

impl Check {
    fn error(&mut self, code: &'static str, decision: &str, text: impl Into<String>) {
        self.errors.push(Issue { code, decision: (!decision.is_empty()).then(|| decision.to_string()), text: text.into() });
    }
    fn warn(&mut self, code: &'static str, decision: &str, text: impl Into<String>) {
        self.warnings.push(Issue { code, decision: (!decision.is_empty()).then(|| decision.to_string()), text: text.into() });
    }
    /// A rule of the brief is broken: an error when the person stated it, else a warning.
    fn rule(&mut self, origin: Origin, decision: &str, text: impl Into<String>) {
        if origin == Origin::Stated { self.error("brief", decision, text) } else { self.warn("brief", decision, text) }
    }

    pub fn json(&self, plan: &Plan) -> Value {
        let list = |v: &[Issue]| v.iter().take(60).map(Issue::json).collect::<Vec<_>>();
        json!({
            "revision": plan.revision,
            "ok": self.errors.is_empty(),
            "errors": list(&self.errors),
            "warnings": list(&self.warnings),
            "seconds": secs(self.layout.end()),
            "shots": self.layout.shots.iter().take(120).map(|(id, s)| json!({"id": id, "fromSeconds": secs(s.from), "toSeconds": secs(s.to)})).collect::<Vec<_>>(),
        })
    }

    /// The errors as one message, for a command that cannot go on.
    pub fn refusal(&self) -> String {
        let all: Vec<String> =
            self.errors.iter().take(8).map(|e| format!("{}{}", e.decision.as_ref().map(|d| format!("{d}: ")).unwrap_or_default(), e.text)).collect();
        let more = self.errors.len().saturating_sub(8);
        format!("the plan cannot be built as it is: {}{}", all.join("; "), if more > 0 { format!("; and {more} more") } else { String::new() })
    }
}

/// The frame rate the plan will be built at: its own, the current cut's, or its first footage's.
pub(super) fn rate_of(s: &Session, book: &Editorial, plan: &Plan) -> FrameRate {
    if let Some(f) = plan.frame.as_ref().and_then(|f| f.fps) {
        return FrameRate::from_f64(f);
    }
    let of_cut = super::current(s, book).and_then(|v| s.project.sequence(v.sequence)).map(|q| q.settings.frame_rate);
    let first = plan.shots.iter().find_map(|x| s.project.item(x.item));
    of_cut.or_else(|| first.map(|i| i.frame_rate())).unwrap_or(FrameRate::FPS_24)
}

pub(super) fn validate(s: &Session, book: &Editorial, plan: &Plan) -> Check {
    let rate = rate_of(s, book, plan);
    let mut c = Check { layout: layout::planned(plan, rate), ..Check::default() };
    if plan.shots.is_empty() {
        c.error("empty", "", "the plan has no shots");
        return c;
    }
    names(&mut c, plan);
    sources(&mut c, s, book, plan);
    anchors(&mut c, s, plan, rate);
    protected(&mut c, book, plan, rate);
    rules(&mut c, book, plan);
    story(&mut c, book, plan);
    sound(&mut c, s, book, plan);
    words(&mut c, book, plan);
    c
}

/// Ids are unique, and what is referred to exists.
fn names(c: &mut Check, plan: &Plan) {
    let mut seen = HashSet::new();
    for id in plan.decisions() {
        if !seen.insert(id) {
            c.error("id", id, "this id is used twice: every decision needs its own");
        }
    }
    let beats: HashSet<&str> = plan.beats.iter().map(|b| b.id.as_str()).collect();
    if beats.len() < plan.beats.len() {
        c.error("id", "", "two beats have the same id");
    }
    for x in plan.shots.iter().filter(|x| !x.beat.is_empty() && !beats.contains(x.beat.as_str())) {
        c.error("beat", &x.id, format!("there is no beat `{}`", x.beat));
    }
    for (name, b) in plan.curves.iter().flat_map(|v| v.points.iter().map(move |p| (&v.name, &p.0))).filter(|(_, b)| !beats.contains(b.as_str())) {
        c.error("beat", "", format!("the {name} curve names a beat `{b}` that is not there"));
    }
}

/// Every stretch of source the plan plays: (decision, item, span, moment).
fn played(plan: &Plan) -> impl Iterator<Item = (&str, ItemId, Span, Option<&str>)> {
    let shots = plan.shots.iter().map(|x| (x.id.as_str(), x.item, x.span, x.moment.as_deref()));
    shots.chain(plan.cutaways.iter().map(|x| (x.id.as_str(), x.item, x.span, x.moment.as_deref())))
}

fn sources(c: &mut Check, s: &Session, book: &Editorial, plan: &Plan) {
    let mut lens: HashMap<ItemId, Option<Tick>> = HashMap::new();
    for (id, item, span, moment) in played(plan) {
        let Some(pi) = s.project.item(item) else {
            c.error("source", id, format!("there is no project item {}", item.0));
            continue;
        };
        if s.project.source_streams(item).0 || matches!(pi.kind, ItemKind::Sequence(_)) {
            let slack = pi.frame_rate().frame_duration();
            let len = *lens.entry(item).or_insert_with(|| notes::media_len(s, item));
            if len.is_some_and(|l| span.to > l + slack) {
                c.error("source", id, format!("`{}` is {} s long; this reaches to {} s", pi.name, secs(len.unwrap_or_default()), secs(span.to)));
            }
        } else {
            c.error("source", id, format!("`{}` has no picture; sound alone belongs in `cues`", pi.name));
        }
        if pi.as_media().is_some_and(|m| m.offline) || s.source(item).is_none() && pi.as_media().is_some() {
            c.error("offline", id, format!("`{}` is offline: media.findMissing relinks it", pi.name));
        }
        if !notes::known_about(book, item, &span) {
            c.warn("unseen", id, "nobody has looked at this stretch or written anything about it: look before using it");
        }
        // turned down is turned down, also when the shot gives only times
        let unnamed = || book.moments.iter().find(|m| m.standing == Standing::Rejected && m.item == item && span.covers(&m.span, Tick::ZERO));
        match moment.map_or_else(unnamed, |m| book.moment(m)) {
            Some(m) if m.standing == Standing::Rejected => {
                c.warn("rejected", id, format!("moment {} (“{}”) was rejected; change its standing if you changed your mind", m.id, m.title))
            }
            Some(m) if stale(s, m.item, m.stamp) => c.warn("stale", id, format!("the media of moment {} changed since it was described: look again", m.id)),
            None if moment.is_some() => c.warn("moment", id, "the moment it names is gone"),
            _ => {}
        }
    }
    repeats(c, plan);
}

/// The same picture shown twice, which viewers notice.
fn repeats(c: &mut Check, plan: &Plan) {
    let mut by_item: BTreeMap<ItemId, Vec<(&str, Span)>> = BTreeMap::new();
    for (id, item, span, _) in played(plan) {
        by_item.entry(item).or_default().push((id, span));
    }
    for list in by_item.values_mut() {
        list.sort_by_key(|x| x.1.from);
        for w in list.windows(2) {
            if let [a, b] = w
                && a.1.overlaps(&b.1)
                && (a.1.to.min(b.1.to) - b.1.from).seconds() > 0.25
            {
                c.warn("repeat", b.0, format!("shows some of the same footage as {}: a repeat should be meant", a.0));
            }
        }
    }
}

fn anchors(c: &mut Check, s: &Session, plan: &Plan, rate: FrameRate) {
    let shots: HashSet<&str> = plan.shots.iter().map(|x| x.id.as_str()).collect();
    let named = plan
        .cutaways
        .iter()
        .map(|x| (x.id.as_str(), &x.at))
        .chain(plan.cues.iter().flat_map(|x| [(x.id.as_str(), &x.from), (x.id.as_str(), &x.to)]))
        .chain(plan.titles.iter().map(|x| (x.id.as_str(), &x.at)));
    for (id, a) in named {
        if !shots.contains(a.shot.as_str()) {
            c.error("anchor", id, format!("it hangs on shot `{}`, which is not in the plan", short(&a.shot, 40)));
        }
    }
    let end = c.layout.end();
    let hung = c.layout.hung.clone();
    for (id, span) in &hung {
        if span.len() < rate.frame_duration() {
            c.error("anchor", id, "it would end before it starts");
        } else if span.from >= end {
            c.error("anchor", id, "it would start after the film has ended");
        } else if span.to > end && !plan.cues.iter().any(|q| q.id == *id) {
            c.warn("anchor", id, "it runs on past the last shot, over black");
        }
    }
    // cutaways share a track, as do cues of one role: a later one would cut into the earlier
    let lanes = plan
        .cutaways
        .iter()
        .map(|x| ("cutaways", x.id.as_str()))
        .chain(plan.cues.iter().map(|x| (wire::role_name(x.role), x.id.as_str())))
        .chain(plan.titles.iter().map(|x| ("titles", x.id.as_str())));
    let mut by_lane: BTreeMap<&str, Vec<(&str, Span)>> = BTreeMap::new();
    for (lane, id) in lanes {
        if let Some(span) = hung.get(id) {
            by_lane.entry(lane).or_default().push((id, *span));
        }
    }
    for (lane, list) in &mut by_lane {
        list.sort_by_key(|x| x.1.from);
        for w in list.windows(2) {
            if let [a, b] = w
                && a.1.overlaps(&b.1)
            {
                c.error("overlap", b.0, format!("overlaps {} ({lane} share one track)", a.0));
            }
        }
    }
    for q in &plan.cues {
        let (Some(item), Some(span)) = (q.item, hung.get(&q.id)) else { continue };
        let Some(pi) = s.project.item(item) else {
            c.error("source", &q.id, format!("there is no project item {}", item.0));
            continue;
        };
        if !s.project.source_streams(item).1 {
            c.error("source", &q.id, format!("`{}` has no sound", pi.name));
        } else if let Some(len) = notes::media_len(s, item)
            && q.source + span.len() > len + rate.frame_duration()
        {
            let left = (len - q.source).max(Tick::ZERO);
            c.error(
                "source",
                &q.id,
                format!("it needs {} s of `{}` and there are {} s from there: end it sooner, or start earlier in it", secs(span.len()), pi.name, secs(left)),
            );
        }
    }
}

/// The part of `m` that `shots` of the plan show, joined; and whether each keeps its sound and speed.
fn protected(c: &mut Check, book: &Editorial, plan: &Plan, rate: FrameRate) {
    let slack = rate.frame_duration();
    for m in &book.moments {
        let Some(pr) = &m.protect else { continue };
        let why = if pr.reason.is_empty() { String::new() } else { format!(" ({})", pr.reason) };
        let whole = |span: &Span| span.covers(&m.span, slack);
        let shot = plan.shots.iter().find(|x| x.item == m.item && whole(&x.span));
        let cut_up = plan.shots.iter().find(|x| x.item == m.item && x.span.overlaps(&m.span));
        let id = shot.or(cut_up).map(|x| x.id.clone()).unwrap_or_default();
        let shown = shot.is_some() || (!pr.sound && plan.cutaways.iter().any(|x| x.item == m.item && whole(&x.span)));
        let alone = plan.cues.iter().find(|q| !pr.picture && q.role == Role::Voice && heard_whole(c, q, m, slack).is_some());
        if !shown && alone.is_none() {
            let how = if cut_up.is_some() { "is only shown in part" } else { "is not in the plan" };
            c.error(
                "protected",
                &id,
                format!("protected moment {} (“{}”){why} {how}: keep all of it, or lift the protection if the person agrees", m.id, m.title),
            );
            continue;
        }
        let Some(x) = shot else {
            if let Some(q) = alone {
                sound_alone(c, plan, m, q, &why, rate);
            }
            continue;
        };
        if x.speed != 1.0 {
            c.error("protected", &x.id, format!("protected moment {} (“{}”){why} must play at its own speed", m.id, m.title));
        }
        if pr.sound {
            sound_of(c, plan, m, &x.id, &why, rate);
        }
        if pr.picture {
            covered_up(c, plan, m, &x.id);
        }
    }
}

/// Where a cue plays the whole of a moment.
fn heard_whole(c: &Check, q: &Cue, m: &Moment, slack: Tick) -> Option<Span> {
    let at = c.layout.hung.get(&q.id)?;
    let has = Span::new(q.source, q.source + at.len());
    let from = (at.from + (m.span.from - q.source)).max(at.from);
    (q.item == Some(m.item) && has.covers(&m.span, slack)).then(|| Span::new(from, (from + m.span.len()).min(at.to)))
}

fn sound_alone(c: &mut Check, plan: &Plan, m: &Moment, q: &Cue, why: &str, rate: FrameRate) {
    if q.gain_db < -12.0 {
        c.error("protected", &q.id, format!("the sound of protected moment {} (“{}”){why} must be heard", m.id, m.title));
    }
    if let Some(here) = heard_whole(c, q, m, rate.frame_duration()) {
        over_sound(c, plan, m, here, rate);
    }
}

/// Where in the film a moment shown by shot `id` plays.
fn place(c: &Check, plan: &Plan, m: &Moment, id: &str) -> Option<Span> {
    let x = plan.shots.iter().find(|x| x.id == id)?;
    let at = c.layout.shot(id)?;
    let from = at.from + (m.span.from - x.span.from).max(Tick::ZERO);
    Some(Span::new(from, (from + m.span.len()).min(at.to)))
}

fn sound_of(c: &mut Check, plan: &Plan, m: &Moment, id: &str, why: &str, rate: FrameRate) {
    let Some(x) = plan.shots.iter().find(|x| x.id == id) else { return };
    if !x.sound.keep || x.sound.gain_db < -12.0 {
        c.error("protected", id, format!("the sound of protected moment {} (“{}”){why} must be heard", m.id, m.title));
    }
    if let Some(here) = place(c, plan, m, id) {
        over_sound(c, plan, m, here, rate);
    }
}

/// Music and effects over the sound of a protected moment have to give way.
fn over_sound(c: &mut Check, plan: &Plan, m: &Moment, here: Span, rate: FrameRate) {
    let slack = rate.frame_duration();
    for q in plan.cues.iter().filter(|q| matches!(q.role, Role::Music | Role::Effect)) {
        let over = c.layout.hung.get(&q.id).is_some_and(|s| Span::new(s.from + slack, s.to).overlaps(&here));
        if over && !q.duck {
            c.error(
                "protected",
                &q.id,
                format!("plays over the sound of protected moment {} (“{}”): end it before, start it after, or `duck` it", m.id, m.title),
            );
        } else if over {
            c.warn("protected", &q.id, format!("plays under protected moment {} (“{}”): consider leaving that moment on its own", m.id, m.title));
        }
    }
}

fn covered_up(c: &mut Check, plan: &Plan, m: &Moment, id: &str) {
    let Some(here) = place(c, plan, m, id) else { return };
    for x in &plan.cutaways {
        if c.layout.hung.get(&x.id).is_some_and(|s| s.overlaps(&here)) {
            c.error("protected", &x.id, format!("covers the picture of protected moment {} (“{}”)", m.id, m.title));
        }
    }
}

/// The value of a text rule and who said it.
fn said<'a>(book: &'a Editorial, key: &str) -> Option<(&'a str, Origin)> {
    brief::rule(book, key).and_then(|r| Some((r.value.as_str()?, r.origin)))
}

fn rules(c: &mut Check, book: &Editorial, plan: &Plan) {
    if let Some((v, o)) = said(book, "music") {
        for q in plan.cues.iter().filter(|q| q.role == Role::Music) {
            if v == "none" {
                c.rule(o, &q.id, "the brief says no music");
            } else if v == "restrained" && !q.duck {
                c.rule(Origin::Inferred, &q.id, "the brief asks for restrained music: `duck` it under the film's own sound");
            }
        }
    }
    if let Some(("keep", o)) = said(book, "originalSound") {
        for x in plan.shots.iter().filter(|x| !x.sound.keep) {
            c.rule(o, &x.id, "the brief says to keep the original sound");
        }
    }
    if let Some((v @ ("none" | "restrained"), o)) = said(book, "effects") {
        let treated = plan.shots.iter().filter(|x| !x.treatments.is_empty());
        for x in treated {
            // colour and level corrections serve the footage; they are not what "no effects" means
            let loud = x.treatments.iter().any(|t| !(t.command.starts_with("color.") || t.command.starts_with("lumetri.") || t.command.starts_with("audio.")));
            if v == "none" && loud {
                c.rule(o, &x.id, "the brief says no effects");
            }
        }
        let many = plan.shots.iter().filter(|x| !x.treatments.is_empty()).count();
        if v == "restrained" && many * 4 > plan.shots.len() && many > 1 {
            c.warn("brief", "", format!("the brief asks for restraint and {many} of {} shots carry an effect", plan.shots.len()));
        }
    }
    if let Some(("no", o)) = said(book, "slowMotion") {
        for x in plan.shots.iter().filter(|x| x.speed < 1.0) {
            c.rule(o, &x.id, "the brief says no slow motion");
        }
    }
    if let Some(("no", o)) = said(book, "titles") {
        for t in &plan.titles {
            c.rule(o, &t.id, "the brief says no titles");
        }
    }
    order(c, book, plan);
    let length = c.layout.end().seconds();
    if let Some(r) = brief::rule(book, "maxSeconds")
        && let Some(max) = r.value.as_f64()
        && length > max + 0.5
    {
        c.rule(r.origin, "", format!("the film runs {length:.1} s and may be at most {max} s long"));
    }
    if let Some(target) = brief::rule(book, "targetSeconds").and_then(|r| r.value.as_f64())
        && (length < target * 0.7 || length > target * 1.3)
    {
        c.warn(
            "length",
            "",
            format!("the film runs {length:.1} s and about {target} s were asked for; a film that ends when it is over beats one that fills its time"),
        );
    }
}

/// Footage of one item shown out of the order it was filmed in.
fn order(c: &mut Check, book: &Editorial, plan: &Plan) {
    let chronological = said(book, "order").filter(|r| r.0 == "chronological");
    let claimed = plan.structure.to_lowercase().contains("chronolog");
    if chronological.is_none() && !claimed {
        return;
    }
    let mut last: HashMap<ItemId, (&str, Tick)> = HashMap::new();
    for x in &plan.shots {
        if let Some((id, t)) = last.get(&x.item)
            && x.span.from < *t
        {
            let text = format!("was filmed before {id}, and is shown after it, though the film is to be chronological");
            match chronological {
                Some((_, o)) => c.rule(o, &x.id, text),
                None => c.warn("order", &x.id, text),
            }
        }
        last.insert(x.item, (&x.id, x.span.from));
    }
}

/// Beats without shots, and claims nothing supports.
fn story(c: &mut Check, book: &Editorial, plan: &Plan) {
    if plan.premise.is_empty() {
        c.warn("premise", "", "there is no premise: one sentence that says what this film is about");
    }
    for b in &plan.beats {
        if !plan.shots.iter().any(|x| x.beat == b.id) {
            c.warn("beat", "", format!("beat `{}` has no shot", b.id));
        }
        for e in &b.evidence {
            if book.moment(e).is_none() && !book.observations.iter().any(|o| o.id == *e) {
                c.error("evidence", "", format!("beat `{}` rests on `{e}`, which is not in the notebook", b.id));
            }
        }
        if b.claim.is_empty() {
            continue;
        }
        // an interpretation says what something might mean: it cannot show that it happened
        let shown = b.evidence.iter().any(|e| match book.observations.iter().find(|o| o.id == *e) {
            Some(o) => o.claim != filmagic_project::editorial::Claim::Interpretation,
            None => book.moment(e).is_some(),
        });
        if !shown {
            c.warn(
                "claim",
                "",
                format!(
                    "beat `{}` claims “{}” and nothing seen, heard, measured or told supports it: a cut must not make a viewer believe what did not happen",
                    b.id,
                    short(&b.claim, 120)
                ),
            );
        }
    }
}

fn sound(c: &mut Check, s: &Session, book: &Editorial, plan: &Plan) {
    for q in plan.cues.iter().filter(|q| q.role == Role::Music) {
        if q.licence.is_empty() && q.asset.is_none() {
            c.warn(
                "licence",
                &q.id,
                "nothing is known about the right to use this music: fine for private viewing, not for publishing. Record what you know in `licence`",
            );
        }
    }
    let end = c.layout.end();
    let music: Vec<Span> = plan.cues.iter().filter(|q| q.role == Role::Music).filter_map(|q| c.layout.hung.get(&q.id).copied()).collect();
    let share = super::covered(Span::new(Tick::ZERO, end), music) / end.seconds().max(0.001);
    if share > 0.98 && plan.shots.len() > 3 && said(book, "music").is_none_or(|m| m.0 != "featured") {
        c.warn("music", "", "music plays from the first frame to the last: what would be lost if some of it were silent?");
    }
    for x in &plan.shots {
        let silent = !s.project.source_streams(x.item).1;
        if matches!(x.cut.kind, CutKind::J | CutKind::L) && (silent || !x.sound.keep) && x.cut.kind == CutKind::J {
            c.warn("cut", &x.id, "a J cut lets its sound lead, and this shot has none");
        }
        if x.cut.kind != CutKind::Straight && x.cut.reason.is_empty() {
            c.warn("reason", &x.id, "why not a straight cut? say what this transition does, in `cut.reason`");
        }
        for t in &x.treatments {
            if let Err(why) = super::build::treatment_allowed(&t.command) {
                c.error("treatment", &x.id, why);
            }
        }
    }
    for a in plan.cues.iter().filter_map(|q| q.asset.as_ref().map(|a| (q, a))) {
        if !crate::editorial::build::asset_known(s, a.1) {
            c.error("asset", &a.0.id, format!("no installed asset `{}`: assets.search lists them", short(a.1, 80)));
        }
    }
}

/// Titles: time to read them, and their language.
fn words(c: &mut Check, book: &Editorial, plan: &Plan) {
    let vietnamese = book.brief.as_ref().and_then(|b| b.fields.get("language")).is_some_and(|f| {
        let said = f.value.join(" ").to_lowercase();
        ["viet", "việt", "vi-vn"].iter().any(|w| said.contains(w)) && !said.contains("english") && !said.contains("anh")
    });
    for t in &plan.titles {
        let chars = t.text.chars().filter(|x| !x.is_whitespace()).count() as f64;
        // about fifteen characters a second, and time to notice that there are words at all
        let need = 0.7 + chars / 15.0;
        if t.length.seconds() + 0.05 < need {
            c.warn("reading", &t.id, format!("“{}” needs about {need:.1} s to read and stays {} s", short(&t.text, 40), secs(t.length)));
        }
        let ascii = t.text.is_ascii() && t.text.split_whitespace().count() > 2;
        if vietnamese && ascii {
            c.warn("language", &t.id, "the film is in Vietnamese and this title has no Vietnamese letters: is it English, or missing its diacritics?");
        }
    }
}

fn validate_cmd(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.validate";
    only(p, &["dryRun"], CMD)?;
    let dry = super::flag_p(p, "dryRun", false, CMD)?;
    let book = need_book(s, CMD)?;
    let plan = book.plan.clone().ok_or_else(|| bad(CMD, "there is no plan yet: write one with editorial.plan {\"set\": …}"))?;
    let check = validate(s, &book, &plan);
    let mut out = check.json(&plan);
    if dry && check.errors.is_empty() {
        out["dryRun"] = super::build::dry_run(s, &book, &plan)?;
    }
    Ok(guided(s, out))
}
