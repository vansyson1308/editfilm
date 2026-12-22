//! From the cut that is there to the one the plan asks for, touching nothing else.
//!
//! A first build is the same work as a revision, starting from an empty cut. The rules:
//!
//! - A decision that did not change keeps its clips, with whatever was done to them by hand.
//! - A clip nobody planned (added by hand) stays with the shot it starts in.
//! - A decision that changed *and* was edited by hand is a conflict, settled by [`Policy`].
//! - A cut (join) is laid again only where one of its two shots, or the cut itself, changed.
//!
//! Work goes in an order in which nothing collides: shorten, clear, move everything at once,
//! lengthen, place what is new, then joins, sound and titles.

use std::collections::{BTreeMap, BTreeSet};

use filmagic_project::editorial::{Built, Cue, Cut, CutKind, Cutaway, Editorial, Plan, Role, Shot, Span, Title, Version};
use filmagic_project::{ClipId, ItemId, Sequence, TrackId, TrackItem, TrackKind};
use filmagic_time::{FrameRate, Tick};
use serde_json::{Value, json};

use super::build::{Policy, clip_print};
use super::layout::{self, Layout, shot_len};
use super::{secs, wire};
use crate::commands::bad;
use crate::recipes::Steps;
use crate::{EngineError, Result, Session};

/// What hands did to a decision's clips since they were built.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hands {
    /// Nothing.
    Off,
    Changed,
    /// All its clips were deleted.
    Deleted,
}

/// The old plan's hung decisions on the shots as they are now, and the tracks of each kind of
/// decision: where clips would be if hands had not moved them.
pub(super) struct Places<'a> {
    v: &'a Version,
    layout: Layout,
}

impl<'a> Places<'a> {
    pub fn of(q: &Sequence, v: &'a Version) -> Self {
        let was = shots_in(q, v).into_iter().map(|x| (x.id, x.span)).collect();
        Places { v, layout: layout::hang(&v.plan, was, q.frame_rate()) }
    }

    /// The name of the track a decision's picture goes on, and the kind of track of its sound.
    fn tracks_of(&self, id: &str) -> (&'static str, &'static str) {
        let p = &self.v.plan;
        if p.cutaways.iter().any(|x| x.id == id) {
            return ("cutaways", "cutawaySound");
        }
        if p.titles.iter().any(|x| x.id == id) {
            return ("titles", "");
        }
        match p.cues.iter().find(|x| x.id == id) {
            Some(c) => ("", wire::role_name(c.role)),
            None => ("story", "sound"),
        }
    }

    fn moved(&self, q: &Sequence, id: &str, track: TrackId, it: &TrackItem) -> bool {
        // where a shot is in the film is its order, which is looked at apart
        if self.layout.hung.get(id).is_some_and(|w| w.from != it.start) {
            return true;
        }
        let (picture, sound) = self.tracks_of(id);
        let role = if q.track(track).is_some_and(|t| t.kind == TrackKind::Video) { picture } else { sound };
        let own = |name: &str| name.strip_prefix(role).is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()));
        !self.v.tracks.iter().any(|(name, t)| *t == track && own(name))
    }

    pub fn hands(&self, q: &Sequence, id: &str, built: &[Built]) -> Hands {
        let now: Vec<_> = built.iter().map(|b| (b, q.find_item(b.clip))).collect();
        let as_built = |(b, n): &(&Built, Option<(TrackId, &TrackItem)>)| n.is_some_and(|(t, it)| clip_print(it) == b.print && !self.moved(q, id, t, it));
        if !built.is_empty() && now.iter().all(|x| x.1.is_none()) {
            Hands::Deleted
        } else if now.iter().all(as_built) && in_sync(q.frame_rate(), now.iter().filter_map(|x| x.1.map(|n| n.1))) {
            Hands::Off
        } else {
            Hands::Changed
        }
    }
}

/// Whether the clips of a decision show and sound the same instant: a picture moved without its
/// sound is an edit, though neither clip changed.
fn in_sync<'a>(rate: FrameRate, clips: impl Iterator<Item = &'a TrackItem>) -> bool {
    let zero: Vec<Tick> = clips.filter(|i| i.speed == 1.0).map(|i| i.start - i.source_in).collect();
    let (least, most) = (zero.iter().min(), zero.iter().max());
    least.zip(most).is_none_or(|(a, b)| *b - *a < rate.frame_duration())
}

/// A shot that has a place in the film as it is now.
struct Placed {
    id: String,
    span: Span,
}

/// Where the shots of a version are, in the order they play. A shot whose picture hands took off
/// the story's track, or deleted, keeps its place in the film as long as no other shot plays there.
fn shots_in(q: &Sequence, v: &Version) -> Vec<Placed> {
    let v1 = v.tracks.get("story").and_then(|t| q.track(*t));
    let mut out = Vec::new();
    let mut off = Vec::new();
    for x in &v.plan.shots {
        let built = v.built.get(&x.id).map(Vec::as_slice).unwrap_or_default();
        let own = |i: &&TrackItem| built.iter().any(|b| b.clip == i.id);
        if let Some(i) = v1.and_then(|t| t.items.iter().find(own)) {
            out.push(Placed { id: x.id.clone(), span: Span::new(i.start, i.end()) });
        } else if let Some(i) = q.video_tracks.iter().chain(&q.audio_tracks).flat_map(|t| t.items.iter()).find(own) {
            off.push(Placed { id: x.id.clone(), span: Span::new(i.start, i.end()) });
        }
    }
    out.sort_by_key(|x| x.span.from);
    for mut x in off {
        let middle = x.span.from + Tick(x.span.len().0 / 2);
        let i = out.partition_point(|p| p.span.from <= middle);
        let before = i.checked_sub(1).and_then(|i| out.get(i)).map_or(Tick::ZERO, |p| p.span.to);
        if before > middle {
            continue;
        }
        x.span = Span::new(x.span.from.max(before), out.get(i).map_or(x.span.to, |n| x.span.to.min(n.span.from)));
        out.insert(i, x);
    }
    out
}

/// What happens to a decision.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Act {
    Keep,
    /// Deleted by hand, and it stays so.
    Gone,
    /// The same clip with other ends.
    Trim,
    /// Only its level.
    Level,
    /// More effects on the same clip, from this one on.
    Treat(usize),
    Place,
}

impl Act {
    /// Whether the clip that is there stays in the cut.
    fn stays(self) -> bool {
        !matches!(self, Act::Place | Act::Gone)
    }
    /// Whether its ends are where they were.
    fn same_ends(self) -> bool {
        matches!(self, Act::Keep | Act::Level | Act::Treat(_))
    }
}

/// What a build did, by decision id.
#[derive(Default)]
pub(super) struct Report {
    pub kept: usize,
    pub changed: Vec<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub by_hand: Vec<String>,
}

impl Report {
    pub fn json(&self) -> Value {
        json!({"kept": self.kept, "changed": self.changed, "added": self.added, "removed": self.removed, "keptAsEditedByHand": self.by_hand})
    }
}

/// Finished: the clips of each decision, the tracks by name, and what was done.
type Finished = (BTreeMap<String, Vec<Built>>, BTreeMap<String, TrackId>, Report);

pub(super) struct Delta<'a> {
    book: &'a Editorial,
    old: &'a Version,
    plan: &'a Plan,
    rate: FrameRate,
    acts: BTreeMap<String, Act>,
    /// Shots in the order they will play.
    order: Vec<String>,
    /// Space kept before a shot.
    lead: BTreeMap<String, Tick>,
    /// Shots the plan drops that had clips of somebody's own before them: the shot that now
    /// follows those clips (or none), and how long before it they begin.
    orphans: BTreeMap<String, (Option<String>, Tick)>,
    /// Shots whose clips stay, but that hands took out of the film's order.
    loose: BTreeSet<String>,
    /// Where the shots are now, and where everything will be.
    was: Vec<(String, Span)>,
    now: Layout,
    clips: BTreeMap<String, Vec<ClipId>>,
    tracks: BTreeMap<String, TrackId>,
    /// Shots whose first or last join is laid again.
    dirty_in: BTreeSet<String>,
    dirty_out: BTreeSet<String>,
    report: Report,
    /// Decisions edited by hand: they keep the print they were built with, so they stay known as such.
    held: BTreeSet<String>,
}

fn seq(s: &Session) -> Result<&Sequence> {
    s.active_sequence().ok_or(EngineError::NoSequence)
}

fn clip(s: &Session, c: ClipId) -> Option<&TrackItem> {
    s.active_sequence()?.find_item(c).map(|(_, it)| it)
}

fn is_video(s: &Session, c: ClipId) -> bool {
    s.active_sequence().and_then(|q| q.find_item(c).and_then(|(t, _)| q.track(t))).is_some_and(|t| t.kind == TrackKind::Video)
}

fn shots_by_id(p: &Plan) -> BTreeMap<&str, &Shot> {
    p.shots.iter().map(|x| (x.id.as_str(), x)).collect()
}

/// How a shot differs from what was built, as far as its clip goes.
fn shot_act(old: &Shot, new: &Shot) -> Act {
    let heard = old.sound.keep == new.sound.keep;
    let same_footage = old.item == new.item && old.speed == new.speed && heard;
    let fewer = !new.treatments.starts_with(&old.treatments);
    if !same_footage || fewer {
        return Act::Place;
    }
    let (ends, level, more) = (old.span != new.span, old.sound.gain_db != new.sound.gain_db, new.treatments.len() > old.treatments.len());
    match (ends, level, more) {
        (false, false, false) => Act::Keep,
        (true, false, false) if new.speed == 1.0 && old.span.overlaps(&new.span) => Act::Trim,
        (false, true, false) => Act::Level,
        (false, false, true) => Act::Treat(old.treatments.len()),
        _ => Act::Place,
    }
}

impl<'a> Delta<'a> {
    pub fn new(s: &Session, book: &'a Editorial, old: &'a Version, plan: &'a Plan, policy: Policy) -> Result<Self> {
        let q = seq(s)?;
        let mut d = Delta {
            book,
            old,
            plan,
            rate: q.settings.frame_rate,
            acts: BTreeMap::new(),
            order: Vec::new(),
            lead: BTreeMap::new(),
            orphans: BTreeMap::new(),
            loose: BTreeSet::new(),
            was: Vec::new(),
            now: Layout::default(),
            clips: old.built.iter().map(|(k, v)| (k.clone(), v.iter().map(|b| b.clip).filter(|c| q.find_item(*c).is_some()).collect())).collect(),
            tracks: old.tracks.iter().filter(|(_, t)| q.track(**t).is_some()).map(|(k, t)| (k.clone(), *t)).collect(),
            dirty_in: BTreeSet::new(),
            dirty_out: BTreeSet::new(),
            report: Report::default(),
            held: BTreeSet::new(),
        };
        d.classify(q, policy)?;
        d.find_shots(q);
        d.put_in_order(policy)?;
        d.lay_out(s);
        d.find_dirty();
        Ok(d)
    }

    /// What the new plan wants of each decision, before hands are considered.
    fn wanted(&self) -> Vec<(&'a str, Option<Act>)> {
        let (old, plan) = (&self.old.plan, self.plan);
        let was = shots_by_id(old);
        let mut v: Vec<(&str, Option<Act>)> = plan.shots.iter().map(|x| (x.id.as_str(), was.get(x.id.as_str()).map(|o| shot_act(o, x)))).collect();
        let same = |b: bool| if b { Act::Keep } else { Act::Place };
        v.extend(plan.cutaways.iter().map(|x| {
            let o = old.cutaways.iter().find(|o| o.id == x.id);
            (x.id.as_str(), o.map(|o| same((o.item, o.span, &o.sound, &o.at) == (x.item, x.span, &x.sound, &x.at))))
        }));
        v.extend(plan.cues.iter().map(|x| {
            let o = old.cues.iter().find(|o| o.id == x.id);
            (x.id.as_str(), o.map(|o| cue_act(o, x)))
        }));
        v.extend(plan.titles.iter().map(|x| {
            let o = old.titles.iter().find(|o| o.id == x.id);
            (x.id.as_str(), o.map(|o| same((&o.text, o.length, &o.place, &o.at) == (&x.text, x.length, &x.place, &x.at))))
        }));
        v
    }

    fn classify(&mut self, q: &Sequence, policy: Policy) -> Result<()> {
        let mut conflicts = Vec::new();
        let places = Places::of(q, self.old);
        for (id, want) in self.wanted() {
            let built = self.old.built.get(id).map(Vec::as_slice).unwrap_or_default();
            let (Some(want), h) = (want, places.hands(q, id, built)) else {
                self.acts.insert(id.into(), Act::Place);
                self.report.added.push(id.into());
                continue;
            };
            if h != Hands::Off {
                self.held.insert(id.into());
            }
            let stay = if h == Hands::Deleted { Act::Gone } else { Act::Keep };
            let act = match (want, h, policy) {
                (Act::Keep, _, _) => stay,
                (w, Hands::Off, _) => w,
                (_, _, Policy::Keep) => {
                    self.report.by_hand.push(id.into());
                    stay
                }
                (_, _, Policy::Replace) => {
                    self.held.remove(id);
                    Act::Place
                }
                _ => {
                    conflicts.push(format!("{id} ({})", if h == Hands::Deleted { "deleted by hand" } else { "edited by hand" }));
                    stay
                }
            };
            if act == Act::Keep {
                self.report.kept += 1
            } else if act != Act::Gone {
                self.report.changed.push(id.into())
            }
            self.acts.insert(id.into(), act);
        }
        for id in self.old.plan.decisions().filter(|id| !self.acts.contains_key(*id)).collect::<Vec<_>>() {
            let h = places.hands(q, id, self.old.built.get(id).map(Vec::as_slice).unwrap_or_default());
            match (h, policy) {
                (Hands::Changed, Policy::Stop) => conflicts.push(format!("{id} (edited by hand, and the plan drops it)")),
                // it stays, as a clip nobody planned
                (Hands::Changed, Policy::Keep) => {
                    self.clips.remove(id);
                    self.report.by_hand.push(id.into());
                }
                _ => self.report.removed.push(id.into()),
            }
        }
        if conflicts.is_empty() {
            return Ok(());
        }
        Err(EngineError::Other(format!(
            "the plan changes what was also changed by hand since this cut was built: {}. Nothing was done. Leave those decisions as they are in the plan, or say `hands`: \"keep\" (the hand edits win) or \"replace\" (the plan wins)",
            conflicts.join(", ")
        )))
    }

    /// The picture clip of a shot that is in the cut, on the story's track if it is there.
    fn picture(&self, q: &Sequence, id: &str) -> Option<Span> {
        let ids = self.clips.get(id)?;
        let on = |t: &filmagic_project::Track| t.items.iter().find(|i| ids.contains(&i.id)).map(|i| Span::new(i.start, i.end()));
        let story = self.tracks.get("story").and_then(|t| q.track(*t));
        story.and_then(on).or_else(|| q.video_tracks.iter().find_map(on))
    }

    /// Where the shots of the old plan are, in the order they play, and the space before them.
    fn find_shots(&mut self, q: &Sequence) {
        // (what hands changed and the plan drops is a clip nobody planned by now)
        self.was = shots_in(q, self.old).into_iter().filter(|x| self.clips.contains_key(&x.id)).map(|x| (x.id, x.span)).collect();
        let stay = self.old.plan.shots.iter().filter(|x| self.acts.get(&x.id).is_some_and(|a| a.stays()));
        self.loose = stay.filter(|x| self.was_at(&x.id).is_none()).map(|x| x.id.clone()).collect();
        let v1 = self.tracks.get("story").and_then(|t| q.track(*t));
        let mut end = Tick::ZERO;
        let mut before: Option<&str> = None;
        // clips of somebody's own whose next shot is dropped go with the shot before them
        let mut owed = Tick::ZERO;
        let mut waiting: Vec<(String, Tick)> = Vec::new();
        for (id, span) in &self.was {
            // a clip added by hand between two shots keeps its place before the second
            let filled = v1.is_some_and(|t| t.items.iter().any(|i| i.start < span.from && i.end() > end));
            let place = self.plan.shots.iter().position(|x| x.id == *id);
            let follows = place.is_some_and(|i| i.checked_sub(1).and_then(|i| self.plan.shots.get(i)).map(|x| x.id.as_str()) == before);
            let gap = span.from - end;
            let gap = if gap > Tick::ZERO && (filled || follows) { gap } else { Tick::ZERO };
            if place.is_some() {
                let lead = owed + gap;
                if lead > Tick::ZERO {
                    self.lead.insert(id.clone(), lead);
                }
                self.orphans.extend(waiting.drain(..).map(|(o, at)| (o, (Some(id.clone()), lead - at))));
                owed = Tick::ZERO;
            } else if gap > Tick::ZERO {
                waiting.push((id.clone(), owed));
                owed += gap;
            }
            end = end.max(span.to);
            before = Some(id);
        }
        // nothing follows them any more: they come after the last shot
        self.orphans.extend(waiting.into_iter().map(|(o, at)| (o, (None, -at))));
    }

    /// The new plan's order, with shots that were put in another order by hand left in it.
    fn put_in_order(&mut self, policy: Policy) -> Result<()> {
        let in_new = |id: &str| self.plan.shots.iter().any(|x| x.id == id);
        let planned: Vec<&str> = self.old.plan.shots.iter().map(|x| x.id.as_str()).filter(|id| in_new(id) && self.was.iter().any(|w| w.0 == *id)).collect();
        let actual: Vec<&str> = self.was.iter().map(|x| x.0.as_str()).filter(|id| in_new(id)).collect();
        let wanted: Vec<&str> = self.plan.shots.iter().map(|x| x.id.as_str()).filter(|id| planned.contains(id)).collect();
        let mut order: Vec<String> = self.plan.shots.iter().map(|x| x.id.clone()).collect();
        if actual != planned && policy != Policy::Replace {
            if wanted != planned && policy == Policy::Stop {
                return Err(EngineError::Other(
                    "shots were put in another order by hand, and the plan reorders them too. Nothing was done: say `hands`: \"keep\" or \"replace\"".into(),
                ));
            }
            let mut by_hand = actual.iter();
            for slot in order.iter_mut().filter(|id| planned.contains(&id.as_str())) {
                if let Some(id) = by_hand.next() {
                    *slot = (*id).to_string();
                }
            }
        }
        self.order = order;
        Ok(())
    }

    fn act(&self, id: &str) -> Act {
        self.acts.get(id).copied().unwrap_or(Act::Place)
    }

    /// Whether a shot has a place in the film: hands neither deleted it nor took it out of the order.
    fn in_film(&self, id: &str) -> bool {
        self.act(id) != Act::Gone && !self.loose.contains(id)
    }

    fn was_at(&self, id: &str) -> Option<Span> {
        self.was.iter().find(|x| x.0 == id).map(|x| x.1)
    }

    fn lay_out(&mut self, _: &Session) {
        let shots = shots_by_id(self.plan);
        let mut t = Tick::ZERO;
        let mut spans = Vec::new();
        for id in &self.order {
            let act = self.act(id);
            let len = match (act, self.was_at(id), shots.get(id.as_str())) {
                (Act::Gone, ..) => Tick::ZERO,
                _ if self.loose.contains(id) => Tick::ZERO,
                (a, Some(w), _) if a.same_ends() => w.len(),
                (_, _, Some(x)) => shot_len(x, self.rate),
                _ => Tick::ZERO,
            };
            t += self.lead.get(id).copied().unwrap_or_default();
            if !act.same_ends() {
                // hands may have left an end between two frames; what is placed starts on a frame
                let whole = self.rate.snap(t);
                t = if whole < t { whole + self.rate.frame_duration() } else { t };
            }
            spans.push((id.clone(), Span::new(t, t + len)));
            t += len;
        }
        self.now = layout::hang(self.plan, spans, self.rate);
    }

    fn find_dirty(&mut self) {
        let (old, new) = (shots_by_id(&self.old.plan), shots_by_id(self.plan));
        let before = |list: &[String], id: &str| list.iter().position(|x| x == id).and_then(|i| i.checked_sub(1)).and_then(|i| list.get(i)).cloned();
        let was: Vec<String> = self.was.iter().map(|x| x.0.clone()).collect();
        let is: Vec<String> = self.order.iter().filter(|id| self.in_film(id)).cloned().collect();
        let whole = |id: &str| self.act(id).same_ends();
        let clean_in = |id: &str| {
            let prev = before(&is, id);
            let cut = old.get(id).map(|x| &x.cut) == new.get(id).map(|x| &x.cut);
            whole(id) && cut && prev == before(&was, id) && prev.as_deref().is_none_or(&whole)
        };
        let dirty_in: BTreeSet<String> = is.iter().filter(|id| !clean_in(id)).cloned().collect();
        let mut dirty_out: BTreeSet<String> = is.iter().filter(|id| dirty_in.contains(*id)).filter_map(|id| before(&is, id)).collect();
        // the shot that something no longer follows, and the end of the film
        dirty_out.extend(was.iter().zip(was.iter().skip(1)).filter(|(a, b)| is.contains(a) && before(&is, b).as_ref() != Some(a)).map(|(a, _)| a.clone()));
        if let Some(last) = is.last()
            && (was.last() != Some(last) || !whole(last) || self.old.plan.ending != self.plan.ending)
        {
            dirty_out.insert(last.clone());
        }
        (self.dirty_in, self.dirty_out) = (dirty_in, dirty_out);
    }

    // ---------- doing it ----------

    pub fn run(&mut self, s: &mut Session, st: &mut Steps) -> Result<()> {
        if !self.tracks.contains_key("story") {
            let v = &seq(s)?.video_tracks;
            for (name, t) in ["story", "cutaways", "titles"].iter().zip(v) {
                self.tracks.insert((*name).into(), t.id);
            }
            if let Some(a) = seq(s)?.audio_tracks.first() {
                self.tracks.insert("sound".into(), a.id);
            }
        }
        self.loosen(s, st)?;
        self.clear(s, st)?;
        let staged = self.stage(s, st)?;
        self.shorten_cues(s, st)?;
        self.shift(s, st, staged)?;
        self.square(s, st, true)?;
        self.lengthen_cues(s, st)?;
        self.place_shots(s, st)?;
        self.join_all(s, st)?;
        self.hang_all(s, st)?;
        self.duck(s, st);
        self.check(s, st)
    }

    /// Take transitions off joins that are laid again, and pull sound that runs past them back.
    fn loosen(&mut self, s: &mut Session, st: &mut Steps) -> Result<()> {
        let of = |set: &BTreeSet<String>| -> BTreeSet<ClipId> { set.iter().filter_map(|id| self.clips.get(id)).flatten().copied().collect() };
        let (mut into, out) = (of(&self.dirty_in), of(&self.dirty_out));
        into.extend(self.report.removed.iter().filter_map(|id| self.clips.get(id)).flatten());
        let ids: Vec<u64> = seq(s)?
            .all_tracks()
            .flat_map(|t| t.transitions.iter())
            .filter(|t| t.to.is_some_and(|c| into.contains(&c)) || t.from.is_some_and(|c| out.contains(&c)))
            .map(|t| t.id.0)
            .collect();
        if !ids.is_empty() {
            st.must(s, "these joins are laid again", "sequence.removeTransition", json!({"transitions": ids}))?;
        }
        self.square(s, st, false)
    }

    /// Bring the sound of shots at relaid joins to the ends of their picture: only shorten, or
    /// (`grow`) only lengthen.
    fn square(&self, s: &mut Session, st: &mut Steps, grow: bool) -> Result<()> {
        for (set, edge) in [(&self.dirty_in, "in"), (&self.dirty_out, "out")] {
            for id in set.iter().filter(|id| self.act(id).stays()) {
                self.square_one(s, st, id, edge, grow)?;
            }
        }
        Ok(())
    }

    fn square_one(&self, s: &mut Session, st: &mut Steps, id: &str, edge: &str, grow: bool) -> Result<()> {
        let Some(pic) = self.picture(seq(s)?, id) else { return Ok(()) };
        for c in self.clips.get(id).into_iter().flatten() {
            let Some(it) = clip(s, *c).filter(|_| !is_video(s, *c)) else { continue };
            let delta = if edge == "in" { pic.from - it.start } else { pic.to - it.end() };
            let shorter = (edge == "in") == (delta > Tick::ZERO);
            if delta != Tick::ZERO && shorter != grow {
                let mut delta = delta;
                if grow && self.held.contains(id) {
                    // what hands cut off stays off; what the old split edit took comes back
                    let took = self.split_before(id, edge).min(delta.abs());
                    delta = if delta < Tick::ZERO { -took } else { took };
                }
                trim(s, st, *c, edge, delta, false, "sound back to its picture before the join is laid again")?;
            }
        }
        Ok(())
    }

    /// How much a split edit may have taken off the sound at an edge of a shot when it was built.
    fn split_before(&self, id: &str, edge: &str) -> Tick {
        let shots = &self.old.plan.shots;
        let at = shots.iter().position(|x| x.id == id);
        let entered = if edge == "in" { at } else { at.map(|i| i + 1) }.and_then(|i| shots.get(i));
        // an L cut is taken from the head of the shot that comes, a J cut from the tail of the one that goes
        let kind = if edge == "in" { CutKind::L } else { CutKind::J };
        entered.filter(|x| x.cut.kind == kind).map_or(Tick::ZERO, |x| self.rate.tick_of(i64::from(x.cut.frames)))
    }

    fn clear(&mut self, s: &mut Session, st: &mut Steps) -> Result<()> {
        let old = |id: &&String| self.old.built.contains_key(id.as_str());
        let gone: Vec<String> = self.report.removed.iter().chain(self.acts.iter().filter(|a| *a.1 == Act::Place).map(|a| a.0)).filter(old).cloned().collect();
        let ids: Vec<u64> = gone.iter().filter_map(|id| self.clips.get(id)).flatten().filter(|c| clip(s, **c).is_some()).map(|c| c.0).collect();
        if !ids.is_empty() {
            st.must(s, "what the plan drops or replaces", "edit.clear", json!({"clips": ids}))?;
        }
        for id in &gone {
            self.clips.remove(id);
        }
        Ok(())
    }

    /// Room past the end of everything, where a clip can be reshaped without touching another.
    fn yard(&self, s: &Session) -> Result<Tick> {
        let end = seq(s)?.duration().max(self.now.end());
        let longest = self.plan.shots.iter().map(|x| x.span.len()).max().unwrap_or_default();
        Ok(self.rate.snap_nearest(end + longest + Tick::from_seconds_f64(60.0)))
    }

    /// Give shots with new ends those ends, away from the rest. Returns where their clips then go.
    fn stage(&mut self, s: &mut Session, st: &mut Steps) -> Result<Vec<(ClipId, TrackId, Tick)>> {
        let mut moves = Vec::new();
        let (old, new) = (shots_by_id(&self.old.plan), shots_by_id(self.plan));
        let ids: Vec<&String> = self.order.iter().filter(|id| self.act(id) == Act::Trim).collect();
        for id in ids {
            let (Some(o), Some(n), Some(to)) = (old.get(id.as_str()), new.get(id.as_str()), self.now.shot(id)) else { continue };
            let list = self.clips.get(id).cloned().unwrap_or_default();
            let yard = self.yard(s)?;
            let Some(pic) = self.picture(seq(s)?, id) else { continue };
            let out: Vec<Value> = list
                .iter()
                .filter_map(|c| seq(s).ok()?.find_item(*c).map(|(t, it)| json!({"clip": c.0, "track": t.0, "time": (yard + (it.start - pic.from)).0})))
                .collect();
            st.must(s, "aside, to be trimmed", "timeline.move", json!({"moves": out, "linked": false}))?;
            self.square_one(s, st, id, "in", true)?;
            self.square_one(s, st, id, "out", true)?;
            let Some(v) = list.iter().copied().find(|c| is_video(s, *c)) else { continue };
            let head = self.rate.snap_nearest(n.span.from - o.span.from);
            trim(s, st, v, "in", head, true, &n.reason)?;
            fit_len(s, st, v, shot_len(n, self.rate), &n.reason)?;
            let start = clip(s, v).map(|it| it.start).unwrap_or(yard);
            for c in &list {
                if let Some((t, it)) = seq(s)?.find_item(*c) {
                    moves.push((*c, t, to.from + (it.start - start)));
                }
            }
        }
        Ok(moves)
    }

    /// The old plan's hung decisions, placed on the shots as they are now.
    fn hung_before(&self) -> Layout {
        layout::hang(&self.old.plan, self.was.clone(), self.rate)
    }

    /// How far a clip nobody planned, starting at `t`, goes along.
    fn along(&self, t: Tick) -> Tick {
        let shots = shots_by_id(self.plan);
        let olds = shots_by_id(&self.old.plan);
        // the shot it starts in; in a gap, the one after; past the end, the end
        let i = self.was.iter().position(|(_, w)| t < w.to).unwrap_or(self.was.len().saturating_sub(1));
        let Some((id, w)) = self.was.get(i) else { return Tick::ZERO };
        if t >= w.to {
            return self.now.end() - w.to;
        }
        let Some(n) = self.now.shot(id) else { return self.along_dropped(t, i, id, *w) };
        if t < w.from {
            return n.from - w.from;
        }
        // over the same frames of the shot, when its head was trimmed
        let head = match (self.act(id), olds.get(id.as_str()), shots.get(id.as_str())) {
            (Act::Trim, Some(o), Some(x)) => self.rate.snap_nearest(x.span.from - o.span.from),
            _ => Tick::ZERO,
        };
        (n.from - w.from - head).max(n.from - t)
    }

    /// [`Self::along`] for a clip whose shot the plan drops.
    fn along_dropped(&self, t: Tick, i: usize, id: &str, w: Span) -> Tick {
        if let Some((next, back)) = self.orphans.get(id).filter(|_| t < w.from) {
            let from = next.as_ref().and_then(|n| self.now.shot(n)).map_or(self.now.end(), |n| n.from) - *back;
            let was = i.checked_sub(1).and_then(|i| self.was.get(i)).map_or(Tick::ZERO, |p| p.1.to);
            return from - was;
        }
        // to the next one that is still there
        let next = self.was.iter().skip(i + 1).find_map(|(id, _)| self.now.shot(id)).map(|n| n.from);
        next.unwrap_or(self.now.end()) - w.from
    }

    /// Move everything that has to move, at once, so that nothing runs over anything.
    fn shift(&mut self, s: &mut Session, st: &mut Steps, staged: Vec<(ClipId, TrackId, Tick)>) -> Result<()> {
        let hung = self.hung_before();
        let mut owner: BTreeMap<ClipId, Tick> = BTreeMap::new();
        for (id, clips) in &self.clips {
            // what hung on a shot that was deleted by hand goes along like any other clip
            let (Some(n), Some(w)) = (self.now.get(id), self.was_at(id).or_else(|| hung.get(id))) else { continue };
            let delta = n.from - w.from;
            owner.extend(clips.iter().map(|c| (*c, delta)));
        }
        let staged_ids: BTreeSet<ClipId> = staged.iter().map(|m| m.0).collect();
        let q = seq(s)?;
        let mut moves: Vec<(ClipId, TrackId, Tick)> = staged;
        for t in q.all_tracks() {
            for it in t.items.iter().filter(|i| !staged_ids.contains(&i.id)) {
                let delta = owner.get(&it.id).copied().unwrap_or_else(|| self.along(it.start));
                if delta != Tick::ZERO {
                    moves.push((it.id, t.id, (it.start + delta).max(Tick::ZERO)));
                }
            }
        }
        let captions: Vec<(ClipId, Tick, Tick)> =
            q.caption_tracks.iter().flat_map(|t| t.captions.iter()).map(|c| (c.id, c.start, self.along(c.start))).filter(|c| c.2 != Tick::ZERO).collect();
        if !moves.is_empty() {
            let list: Vec<Value> = moves.iter().map(|(c, t, at)| json!({"clip": c.0, "track": t.0, "time": at.0})).collect();
            // clips that hands put where they are may now meet others: whatever is cut into is named
            let lengths = |q: &Sequence| -> BTreeMap<ClipId, Tick> { q.all_tracks().flat_map(|t| t.items.iter()).map(|i| (i.id, i.duration)).collect() };
            let before = lengths(seq(s)?);
            st.must(s, "the rest of the cut follows", "timeline.move", json!({"moves": list, "linked": false}))?;
            let after = lengths(seq(s)?);
            let cut: Vec<u64> = before.iter().filter(|(c, len)| after.get(c) != Some(len)).map(|(c, _)| c.0).collect();
            if !cut.is_empty() {
                st.warnings.push(format!("clips placed by hand met others on their track as the cut moved, and these were cut into: {cut:?}"));
            }
        }
        self.shift_captions(s, st, captions)
    }

    /// Captions keep to the words they belong to. Later ones go first when moving later.
    fn shift_captions(&self, s: &mut Session, st: &mut Steps, mut list: Vec<(ClipId, Tick, Tick)>) -> Result<()> {
        list.sort_by_key(|c| if c.2 > Tick::ZERO { (0, -c.1.0) } else { (1, c.1.0) });
        let mut i = 0;
        while let Some(first) = list.get(i) {
            let run: Vec<u64> = list.iter().skip(i).take_while(|c| c.2 == first.2).map(|c| c.0.0).collect();
            let r = st.must(s, "captions follow their words", "captions.move", json!({"captions": run, "delta": first.2.0}))?;
            if r["applied"].as_i64() != Some(first.2.0) {
                st.warnings.push(format!("captions {run:?} could not follow all the way: check their times"));
            }
            i += run.len().max(1);
        }
        Ok(())
    }

    /// How much longer each cue that stays has to run. One whose length was set by hand keeps it.
    fn cue_growth(&self, s: &Session) -> Vec<(ClipId, Tick)> {
        let hung = self.hung_before();
        let mut out = Vec::new();
        for c in self.plan.cues.iter().filter(|c| self.act(&c.id).stays()) {
            let (Some(n), Some(w)) = (self.now.get(&c.id), hung.get(&c.id)) else { continue };
            let by = n.len() - w.len();
            let own = |x: &ClipId| self.held.contains(&c.id) && clip(s, *x).is_none_or(|it| it.duration != w.len());
            let clips = self.clips.get(&c.id).into_iter().flatten();
            out.extend(clips.filter(|x| by != Tick::ZERO && !own(x)).map(|x| (*x, by)));
        }
        out
    }

    fn shorten_cues(&self, s: &mut Session, st: &mut Steps) -> Result<()> {
        for (c, by) in self.cue_growth(s).into_iter().filter(|x| x.1 < Tick::ZERO) {
            trim(s, st, c, "out", by, false, "it ends where its scene now ends")?;
        }
        Ok(())
    }

    fn lengthen_cues(&self, s: &mut Session, st: &mut Steps) -> Result<()> {
        for (c, by) in self.cue_growth(s).into_iter().filter(|x| x.1 > Tick::ZERO) {
            let got = trim(s, st, c, "out", by, false, "it runs on to where its scene now ends")?;
            if got < by {
                let name = self.clips.iter().find(|x| x.1.contains(&c)).map(|x| x.0.as_str()).unwrap_or_default();
                st.warnings.push(format!("cue {name} ends {} s before its scene does: there is no more of its sound", secs(by - got)));
            }
        }
        Ok(())
    }

    // ---------- shots ----------

    /// `n` audio tracks for `role`, one below the other.
    fn lanes(&mut self, s: &mut Session, st: &mut Steps, role: &str, n: usize) -> Result<Option<TrackId>> {
        let name = |i: usize| if i == 0 { role.to_string() } else { format!("{role}{}", i + 1) };
        for i in 0..n.min(64) {
            if self.tracks.contains_key(&name(i)) {
                continue;
            }
            let q = seq(s)?;
            let after = i.checked_sub(1).and_then(|p| self.tracks.get(&name(p))).and_then(|t| q.audio_tracks.iter().position(|x| x.id == *t)).map(|p| p + 1);
            let had: BTreeSet<TrackId> = q.audio_tracks.iter().map(|t| t.id).collect();
            let mut p = json!({"video": 0, "audio": 1});
            if let Some(a) = after {
                p["audioAfter"] = json!(format!("A{a}"));
            }
            st.must(s, "a track for this kind of sound", "sequence.addTracks", p)?;
            let new =
                seq(s)?.audio_tracks.iter().map(|t| t.id).find(|t| !had.contains(t)).ok_or_else(|| EngineError::Other("the new track is missing".into()))?;
            self.tracks.insert(name(i), new);
        }
        Ok(self.tracks.get(role).copied().filter(|_| n > 0))
    }

    fn place_shots(&mut self, s: &mut Session, st: &mut Steps) -> Result<()> {
        let plan = self.plan;
        for x in &plan.shots {
            match self.act(&x.id) {
                Act::Place => self.place_shot(s, st, x)?,
                Act::Level => {
                    let ids: Vec<u64> = self.clips.get(&x.id).into_iter().flatten().filter(|c| !is_video(s, **c)).map(|c| c.0).collect();
                    level(s, st, &ids, x.sound.gain_db, &x.reason)?;
                }
                Act::Treat(from) => self.treat(s, st, x, from)?,
                _ => {}
            }
        }
        Ok(())
    }

    fn place_shot(&mut self, s: &mut Session, st: &mut Steps, x: &Shot) -> Result<()> {
        let Some(to) = self.now.shot(&x.id) else { return Ok(()) };
        let normal = x.speed == 1.0;
        let len = if normal { to.len() } else { self.rate.snap_nearest(x.span.len()).max(self.rate.frame_duration()) };
        let at = if normal { to.from } else { self.yard(s)? };
        let clips = self.put(s, st, &Put { item: x.item, source: x.span.from, at, len, sound: x.sound.keep, track: "story", role: "sound", why: &x.reason })?;
        let Some(v) = clips.iter().copied().find(|c| is_video(s, *c)) else {
            return Err(EngineError::Other(format!("shot {} has no picture", x.id)));
        };
        if !normal {
            let p = json!({"clips": [v.0], "speed": x.speed * 100.0, "maintainPitch": true});
            st.must(s, &x.reason, "clip.speedDuration", p)?;
            fit_len(s, st, v, to.len(), "to whole frames")?;
            let moves: Vec<Value> = clips
                .iter()
                .filter_map(|c| s.active_sequence()?.find_item(*c))
                .map(|(t, it)| json!({"clip": it.id.0, "track": t.0, "time": to.from.0}))
                .collect();
            st.must(s, "into its place", "timeline.move", json!({"moves": moves, "linked": false}))?;
        }
        frame_it(s, st, x.item, v)?;
        let sounds: Vec<u64> = clips.iter().filter(|c| **c != v).map(|c| c.0).collect();
        if x.sound.gain_db != 0.0 {
            level(s, st, &sounds, x.sound.gain_db, &x.reason)?;
        }
        self.clips.insert(x.id.clone(), clips);
        self.treat(s, st, x, 0)
    }

    /// Run a shot's treatments from the `from`th on.
    fn treat(&self, s: &mut Session, st: &mut Steps, x: &Shot, from: usize) -> Result<()> {
        let list = self.clips.get(&x.id).cloned().unwrap_or_default();
        let v = list.iter().copied().find(|c| is_video(s, *c));
        let a = list.iter().copied().find(|c| !is_video(s, *c));
        for t in x.treatments.iter().skip(from) {
            super::build::treatment_allowed(&t.command).map_err(EngineError::Other)?;
            let params = fill(&t.params, v, a)
                .ok_or_else(|| EngineError::Other(format!("shot {}: a treatment names a clip the shot does not have, or is nested too deep", x.id)))?;
            st.must(s, &t.reason, &t.command, params)?;
        }
        Ok(())
    }

    /// Place a stretch of an item; answers its clips, picture first.
    fn put(&mut self, s: &mut Session, st: &mut Steps, p: &Put<'_>) -> Result<Vec<ClipId>> {
        let range = filmagic_time::TimeRange::new(p.source, p.len);
        let (_, n) = s.placement_lanes(p.item, range, false, p.sound);
        let lane = self.lanes(s, st, p.role, n)?;
        let mut q =
            json!({"item": p.item.0, "time": p.at.0, "sourceIn": p.source.0, "duration": p.len.0, "video": !p.track.is_empty(), "audio": lane.is_some()});
        if let Some(t) = self.tracks.get(p.track).filter(|_| !p.track.is_empty()) {
            q["track"] = json!(t.0);
        }
        if let Some(t) = lane {
            q["audioTrack"] = json!(t.0);
        }
        self.say_if_over(s, st, &[self.tracks.get(p.track).copied(), lane], Span::new(p.at, p.at + p.len));
        let r = st.must(s, p.why, "timeline.place", q)?;
        let mut clips: Vec<ClipId> = r["clips"].as_array().into_iter().flatten().filter_map(Value::as_u64).map(ClipId).collect();
        clips.retain(|c| clip(s, *c).is_some());
        clips.sort_by_key(|c| !is_video(s, *c));
        if clips.is_empty() {
            return Err(EngineError::Other("nothing was placed".into()));
        }
        Ok(clips)
    }

    /// Say so when what is placed next cuts into a clip that nobody planned.
    fn say_if_over(&self, s: &Session, st: &mut Steps, tracks: &[Option<TrackId>], at: Span) {
        let Some(q) = s.active_sequence() else { return };
        let planned: BTreeSet<ClipId> = self.clips.values().flatten().copied().collect();
        let items = tracks.iter().flatten().filter_map(|t| q.track(*t)).flat_map(|t| t.items.iter());
        let hit: Vec<u64> = items.filter(|i| !planned.contains(&i.id) && Span::new(i.start, i.end()).overlaps(&at)).map(|i| i.id.0).collect();
        if !hit.is_empty() {
            st.warnings.push(format!(
                "clips added by hand lay where the plan puts something at {}–{} s, and were cut into: {hit:?}",
                secs(at.from),
                secs(at.to)
            ));
        }
    }

    // ---------- joins ----------

    fn join_all(&self, s: &mut Session, st: &mut Steps) -> Result<()> {
        let shots = shots_by_id(self.plan);
        let is: Vec<&String> = self.order.iter().filter(|id| self.in_film(id)).collect();
        for (i, id) in is.iter().enumerate().filter(|(_, id)| self.dirty_in.contains(**id)) {
            let Some(x) = shots.get(id.as_str()) else { continue };
            let before = i.checked_sub(1).and_then(|i| is.get(i)).filter(|b| {
                let (Some(b), Some(n)) = (self.now.shot(b), self.now.shot(id)) else { return false };
                b.to == n.from
            });
            self.join(s, st, before.map(|b| b.as_str()), id, &x.cut)?;
        }
        if let Some(last) = is.last().filter(|l| self.dirty_out.contains(**l))
            && self.plan.ending.kind != CutKind::Straight
        {
            let e = &self.plan.ending;
            let why = if e.reason.is_empty() { "the film ends quietly" } else { &e.reason };
            self.fade(s, st, last, "out", ("cross_dissolve", e.frames, why));
        }
        Ok(())
    }

    fn join(&self, s: &mut Session, st: &mut Steps, before: Option<&str>, id: &str, cut: &Cut) -> Result<()> {
        let why = if cut.reason.is_empty() { "how this shot is entered" } else { &cut.reason };
        match (cut.kind, before) {
            (CutKind::Straight, _) => {}
            (CutKind::Dissolve, _) | (CutKind::Fade, None) => self.fade(s, st, id, "in", ("cross_dissolve", cut.frames, why)),
            (CutKind::Fade, Some(_)) => self.fade(s, st, id, "in", ("dip_to_black", cut.frames, why)),
            (CutKind::J | CutKind::L, None) => st.notes.push(format!("{id}: a split edit needs a shot right before it")),
            (kind, Some(b)) => self.split(s, st, (b, id), kind == CutKind::J, cut.frames)?,
        }
        Ok(())
    }

    /// A transition on the picture of a shot's edge, and on its sound.
    fn fade(&self, s: &mut Session, st: &mut Steps, id: &str, edge: &str, (effect, frames, why): (&str, u32, &str)) {
        for c in self.clips.get(id).cloned().unwrap_or_default() {
            let (cmd, fx) = if is_video(s, c) { ("sequence.applyVideoTransition", effect) } else { ("sequence.applyAudioTransition", "constant_power") };
            st.may(s, why, cmd, json!({"clip": c.0, "edge": edge, "effect": fx, "frames": frames}));
        }
    }

    /// Let the sound of one shot run under the picture of the other: on every track where the two
    /// meet, by as much as the media allows.
    fn split(&self, s: &mut Session, st: &mut Steps, (a, b): (&str, &str), j: bool, frames: u32) -> Result<()> {
        let sounds = |s: &Session, id: &str| -> Vec<(TrackId, ClipId)> {
            let q = s.active_sequence();
            self.clips.get(id).into_iter().flatten().filter(|c| !is_video(s, **c)).filter_map(|c| Some((q?.find_item(*c)?.0, *c))).collect()
        };
        let (left, right) = (sounds(s, a), sounds(s, b));
        let mut done = false;
        for (t, l) in &left {
            let Some((_, r)) = right.iter().find(|x| x.0 == *t) else { continue };
            let (Some(li), Some(ri)) = (clip(s, *l), clip(s, *r)) else { continue };
            // never past the middle of the shot that gives way
            let room = Tick(if j { li.duration.0 / 2 } else { ri.duration.0 / 2 });
            let wanted = self.rate.tick_of(i64::from(frames)).min(room);
            // nor into what is protected in it
            let spare = self.spare(if j { a } else { b }, if j { li } else { ri }, j);
            let by = self.rate.snap(spare.map_or(wanted, |x| wanted.min(x)));
            if by < wanted && spare.is_some_and(|x| x < wanted) {
                st.notes.push(format!("{b}: the split edit is {} s long, so that it takes nothing from a protected moment", secs(by)));
                done = true;
            }
            if by <= Tick::ZERO || li.end() != ri.start {
                continue;
            }
            let why = if j { "its sound comes first" } else { "the sound before runs on" };
            let (give, give_edge, take, take_edge, sign) = if j { (*l, "out", *r, "in", -1) } else { (*r, "in", *l, "out", 1) };
            trim(s, st, give, give_edge, Tick(by.0 * sign), false, why)?;
            let got = trim(s, st, take, take_edge, Tick(by.0 * sign), false, why)?;
            if got.abs() < by {
                // not enough media to run on: give back what is not used, so no hole is left
                trim(s, st, give, give_edge, Tick((got.abs() - by).0 * sign), false, "no hole in the sound")?;
                st.notes.push(format!("{b}: the split edit is {} s long, as far as the media goes", secs(got.abs())));
            }
            done = true;
        }
        if !done {
            st.notes.push(format!("{b}: no split edit, since both shots need their own sound for one"));
        }
        Ok(())
    }

    /// How much sound a shot has to give at its end (or start) before a moment whose sound is
    /// protected begins. None when it has no such moment.
    fn spare(&self, id: &str, it: &TrackItem, end: bool) -> Option<Tick> {
        let x = self.plan.shots.iter().find(|x| x.id == id)?;
        let own = self.book.moments.iter().filter(|m| m.protect.as_ref().is_some_and(|p| p.sound) && m.item == x.item && m.span.overlaps(&x.span));
        own.map(|m| if end { it.source_in + it.duration - m.span.to } else { m.span.from - it.source_in }).min().map(|x| x.max(Tick::ZERO))
    }

    // ---------- what hangs on shots ----------

    fn hang_all(&mut self, s: &mut Session, st: &mut Steps) -> Result<()> {
        let plan = self.plan;
        for c in &plan.cutaways {
            if self.act(&c.id) == Act::Place && self.has_place(st, &c.id, &[&c.at.shot]) {
                self.place_cutaway(s, st, c)?;
            }
        }
        for c in &plan.cues {
            match self.act(&c.id) {
                Act::Place if self.has_place(st, &c.id, &[&c.from.shot, &c.to.shot]) => self.place_cue(s, st, c)?,
                Act::Level => {
                    let ids: Vec<u64> = self.clips.get(&c.id).into_iter().flatten().map(|c| c.0).collect();
                    level(s, st, &ids, c.gain_db, &c.reason)?;
                }
                _ => {}
            }
        }
        for t in &plan.titles {
            if self.act(&t.id) == Act::Place && self.has_place(st, &t.id, &[&t.at.shot]) {
                self.place_title(s, st, t)?;
            }
        }
        Ok(())
    }

    /// Whether the shots something hangs on still have a place in the film after what hands did.
    fn has_place(&self, st: &mut Steps, id: &str, on: &[&String]) -> bool {
        let there = on.iter().all(|x| self.in_film(x)) && self.now.get(id).is_some_and(|x| x.len() >= self.rate.frame_duration());
        if !there {
            st.warnings.push(format!("{id} was not placed: hands moved or deleted the shot it hangs on. Hang it on another shot"));
        }
        there
    }

    fn place_cutaway(&mut self, s: &mut Session, st: &mut Steps, c: &Cutaway) -> Result<()> {
        let Some(to) = self.now.get(&c.id) else { return Ok(()) };
        let clips = self.put(
            s,
            st,
            &Put {
                item: c.item,
                source: c.span.from,
                at: to.from,
                len: to.len(),
                sound: c.sound.keep,
                track: "cutaways",
                role: "cutawaySound",
                why: &c.reason,
            },
        )?;
        if let Some(v) = clips.iter().copied().find(|x| is_video(s, *x)) {
            frame_it(s, st, c.item, v)?;
        }
        let sounds: Vec<u64> = clips.iter().filter(|x| !is_video(s, **x)).map(|x| x.0).collect();
        if c.sound.gain_db != 0.0 {
            level(s, st, &sounds, c.sound.gain_db, &c.reason)?;
        }
        self.clips.insert(c.id.clone(), clips);
        Ok(())
    }

    fn place_cue(&mut self, s: &mut Session, st: &mut Steps, c: &Cue) -> Result<()> {
        let Some(to) = self.now.get(&c.id) else { return Ok(()) };
        let item = match (&c.asset, c.item) {
            (Some(a), _) => {
                let (item, licence, credit) = crate::assets::import(s, a, "editorial.apply")?;
                st.notes.push(format!("{}: `{a}`, licence {licence}{}", c.id, if credit.is_empty() { String::new() } else { format!(", credit: {credit}") }));
                item
            }
            (None, Some(i)) => i,
            _ => return Err(EngineError::Other(format!("cue {} names no sound", c.id))),
        };
        // the length of an asset's file is known only now
        if let Some(len) = super::notes::media_len(s, item)
            && c.source + to.len() > len + self.rate.frame_duration()
        {
            let left = secs((len - c.source).max(Tick::ZERO));
            return Err(bad(
                st.by,
                format!("cue {} needs {} s of its sound and there are {left} s: end it sooner, or start earlier in it", c.id, secs(to.len())),
            ));
        }
        let role = wire::role_name(c.role);
        let clips = self.put(s, st, &Put { item, source: c.source, at: to.from, len: to.len(), sound: true, track: "", role, why: &c.reason })?;
        let ids: Vec<u64> = clips.iter().map(|x| x.0).collect();
        let kind = match c.role {
            Role::Music => "music",
            Role::Ambience => "ambience",
            Role::Effect => "sfx",
            Role::Voice => "dialogue",
        };
        st.must(s, "what kind of sound it is", "essentialSound.setType", json!({"clips": ids, "type": kind}))?;
        if c.gain_db != 0.0 {
            level(s, st, &ids, c.gain_db, &c.reason)?;
        }
        for (edge, len) in [("in", c.fade_in), ("out", c.fade_out)] {
            let frames = self.rate.frame_at(self.rate.snap_nearest(len));
            for id in ids.iter().filter(|_| frames > 0) {
                st.may(
                    s,
                    "it comes and goes unnoticed",
                    "sequence.applyAudioTransition",
                    json!({"clip": id, "edge": edge, "effect": "constant_power", "frames": frames}),
                );
            }
        }
        self.clips.insert(c.id.clone(), clips);
        Ok(())
    }

    fn place_title(&mut self, s: &mut Session, st: &mut Steps, t: &Title) -> Result<()> {
        let Some(to) = self.now.get(&t.id) else { return Ok(()) };
        let q = seq(s)?;
        let (w, h) = (f64::from(q.settings.width), f64::from(q.settings.height));
        let index = self
            .tracks
            .get("titles")
            .and_then(|id| q.video_tracks.iter().position(|x| x.id == *id))
            .ok_or_else(|| EngineError::Other("the titles' track is gone".into()))?;
        // where somebody put a clip of their own, the title goes on a free track above it
        let free = q.video_tracks.get(index).is_some_and(|x| !x.items.iter().any(|i| Span::new(i.start, i.end()).overlaps(&to)));
        let track = if free { json!(index) } else { json!("auto") };
        let size = (w.min(h) * 0.065).max(12.0).round();
        let p = json!({"text": t.text, "time": to.from.0, "seconds": to.len().seconds(), "size": size, "track": track, "position": [w / 2.0, h / 2.0], "newClip": true});
        let r = st.must(s, &t.reason, "graphics.newText", p)?;
        let c = r["clip"].as_u64().map(ClipId).ok_or_else(|| EngineError::Other(format!("title {} was not made", t.id)))?;
        if let Some((on, _)) = seq(s)?.find_item(c).filter(|x| !self.tracks.values().any(|t| *t == x.0)) {
            let n = self.tracks.keys().filter(|k| k.starts_with("titles")).count();
            self.tracks.insert(format!("titles{}", n + 1), on);
        }
        fit_len(s, st, c, to.len(), "to whole frames")?;
        let anchor = match t.place.as_str() {
            "center" => "center",
            "upper" => "top",
            "lower-left" => "bottomLeft",
            "lower-right" => "bottomRight",
            "upper-left" => "topLeft",
            "upper-right" => "topRight",
            _ => "bottom",
        };
        let align = if anchor.ends_with("Left") {
            "left"
        } else if anchor.ends_with("Right") {
            "right"
        } else {
            "center"
        };
        // a soft shadow keeps plain white readable over bright footage without a box around it
        st.may(
            s,
            "plain and readable",
            "graphics.set",
            json!({"clip": c.0, "props": {"align": align, "fill_color": "#ffffff", "shadow": true}, "pictureChange": false}),
        );
        st.may(s, "inside the title-safe area", "graphics.anchor", json!({"clip": c.0, "anchor": anchor, "safe": "title"}));
        crate::recipes::fit(s, st, c.0, anchor);
        self.clips.insert(t.id.clone(), vec![c]);
        Ok(())
    }

    /// Music and ambience give way to speech, and to every moment whose sound is protected.
    fn duck(&self, s: &mut Session, st: &mut Steps) {
        let picture_changed = self.plan.shots.iter().any(|x| self.act(&x.id) != Act::Keep) || !self.report.removed.is_empty() || !self.dirty_in.is_empty();
        for c in self.plan.cues.iter().filter(|c| c.duck && self.act(&c.id) != Act::Gone) {
            let Some(here) = self.now.get(&c.id) else { continue };
            let guarded: Vec<Span> = self.protected_sound(s).into_iter().filter(|p| p.overlaps(&here)).collect();
            if self.act(&c.id) == Act::Keep {
                // a moment may have been protected since this music was laid
                let clips = || self.clips.get(&c.id).into_iter().flatten().filter_map(|x| clip(s, *x));
                let over = guarded.iter().any(|p| clips().any(|it| !super::kept::gives_way(it, *p)));
                if self.held.contains(&c.id) && (picture_changed || over) {
                    st.notes.push(format!("{}: it was changed by hand, so its level was not fitted to what must be heard: listen to it", c.id));
                }
                if self.held.contains(&c.id) || !(picture_changed || over) {
                    continue;
                }
            }
            let spans: Vec<Value> = guarded.iter().map(|p| json!([secs(p.from), secs(p.to)])).collect();
            let ids: Vec<u64> = self.clips.get(&c.id).into_iter().flatten().map(|x| x.0).collect();
            let p = json!({"clips": ids, "by": "speech", "untyped": true, "spans": spans});
            st.may(s, "it gives way to what must be heard", "essentialSound.generateDucking", p);
        }
    }

    /// Where moments whose sound is protected play in the cut.
    fn protected_sound(&self, s: &Session) -> Vec<Span> {
        let mut out = Vec::new();
        for m in self.book.moments.iter().filter(|m| m.protect.as_ref().is_some_and(|p| p.sound)) {
            for x in self.plan.shots.iter().filter(|x| x.item == m.item && x.span.overlaps(&m.span) && x.sound.keep) {
                let Some(it) = self.clips.get(&x.id).into_iter().flatten().filter(|c| is_video(s, **c)).find_map(|c| clip(s, *c)) else { continue };
                let from = (it.start + (m.span.from - it.source_in)).max(it.start);
                out.push(Span::new(from, (it.start + (m.span.to - it.source_in)).min(it.end())));
            }
        }
        out.retain(|p| !p.is_empty());
        out
    }

    /// The shots are where they were meant to be: a build that is off by a frame is a black flash.
    fn check(&self, s: &Session, st: &mut Steps) -> Result<()> {
        let q = seq(s)?;
        let story: BTreeSet<ClipId> = self.tracks.get("story").and_then(|t| q.track(*t)).into_iter().flat_map(|t| t.items.iter()).map(|i| i.id).collect();
        for (id, want) in &self.now.shots {
            let is = self.picture(q, id);
            // a picture that hands took elsewhere, or deleted, is where they left it
            let elsewhere = self.held.contains(id) && !self.clips.get(id).into_iter().flatten().any(|c| story.contains(c));
            if self.act(id) != Act::Gone && !elsewhere && is != Some(*want) {
                return Err(bad(
                    st.by,
                    format!(
                        "shot {id} should play {}–{} s and plays {}: is there enough media for it?",
                        secs(want.from),
                        secs(want.to),
                        is.map_or("nowhere".into(), |s| format!("{}–{} s", secs(s.from), secs(s.to)))
                    ),
                ));
            }
        }
        Ok(())
    }

    pub fn finish(self, s: &Session) -> Result<Finished> {
        let q = seq(s)?;
        let mut built = BTreeMap::new();
        for id in self.plan.decisions() {
            if self.held.contains(id) {
                if let Some(b) = self.old.built.get(id) {
                    built.insert(id.to_string(), b.clone());
                }
                continue;
            }
            let list =
                self.clips.get(id).into_iter().flatten().filter_map(|c| q.find_item(*c)).map(|(_, it)| Built { clip: it.id, print: clip_print(it) }).collect();
            built.insert(id.to_string(), list);
        }
        Ok((built, self.tracks, self.report))
    }
}

/// A stretch of an item to place.
struct Put<'a> {
    item: ItemId,
    source: Tick,
    at: Tick,
    len: Tick,
    sound: bool,
    /// The picture's track by name; empty for sound alone.
    track: &'a str,
    /// The kind of audio track.
    role: &'a str,
    why: &'a str,
}

/// How a cue differs from what was built. Where it runs follows from its anchors and is not a
/// change of the cue unless the anchors themselves changed.
fn cue_act(old: &Cue, new: &Cue) -> Act {
    let same = (old.role, old.item, &old.asset, old.source, old.duck, old.fade_in, old.fade_out)
        == (new.role, new.item, &new.asset, new.source, new.duck, new.fade_in, new.fade_out)
        && (&old.from, &old.to) == (&new.from, &new.to);
    match (same, old.gain_db == new.gain_db) {
        (true, true) => Act::Keep,
        (true, false) => Act::Level,
        _ => Act::Place,
    }
}

/// Trim an edge by `delta`; answers how far it went.
fn trim(s: &mut Session, st: &mut Steps, c: ClipId, edge: &str, delta: Tick, linked: bool, why: &str) -> Result<Tick> {
    if delta == Tick::ZERO {
        return Ok(delta);
    }
    let r =
        st.must(s, why, "timeline.trim", json!({"clip": c.0, "edge": edge, "mode": "regular", "delta": delta.0, "linked": linked, "speechCheck": false}))?;
    Ok(Tick(r["delta"].as_i64().unwrap_or(0)))
}

/// Trim a clip's end so that it plays for `len`.
fn fit_len(s: &mut Session, st: &mut Steps, c: ClipId, len: Tick, why: &str) -> Result<()> {
    let is = clip(s, c).map_or(len, |it| it.duration);
    trim(s, st, c, "out", len - is, true, why).map(|_| ())
}

fn level(s: &mut Session, st: &mut Steps, clips: &[u64], db: f64, why: &str) -> Result<()> {
    if clips.is_empty() {
        return Ok(());
    }
    st.must(s, why, "clip.audioGain", json!({"clips": clips, "mode": "set", "db": db})).map(|_| ())
}

/// Footage of another size than the frame: filled when the shapes are alike, else shown whole.
fn frame_it(s: &mut Session, st: &mut Steps, item: ItemId, c: ClipId) -> Result<()> {
    let q = seq(s)?;
    let frame = (q.settings.width, q.settings.height);
    let Some(size) = filmagic_render::source_size(&s.project, item).filter(|z| *z != frame && z.0 > 0 && z.1 > 0 && frame.1 > 0) else { return Ok(()) };
    let ratio = (f64::from(size.0) / f64::from(size.1)) / (f64::from(frame.0) / f64::from(frame.1)).max(1e-6);
    let alike = (0.95..=1.05).contains(&ratio);
    let cmd = if alike { "clip.fillFrame" } else { "clip.fitToFrame" };
    st.may(s, "its picture fits the frame", cmd, json!({"clips": [c.0]}));
    if !alike {
        st.notes.push(format!("clip {} has another shape than the frame and is shown whole, with bars; the treatment clip.fillFrame crops it instead", c.0));
    }
    Ok(())
}

/// `params` with `"$clip"` and `"$sound"` put in. None when the shot lacks one that is named.
fn fill(params: &Value, clip: Option<ClipId>, sound: Option<ClipId>) -> Option<Value> {
    fn walk(v: &Value, ids: (Option<ClipId>, Option<ClipId>), depth: u32) -> Option<Value> {
        if depth > 16 {
            return None;
        }
        Some(match v {
            Value::String(t) if t == "$clip" => json!(ids.0?.0),
            Value::String(t) if t == "$sound" => json!(ids.1?.0),
            Value::Array(a) => Value::Array(a.iter().map(|x| walk(x, ids, depth + 1)).collect::<Option<_>>()?),
            Value::Object(o) => Value::Object(o.iter().map(|(k, x)| Some((k.clone(), walk(x, ids, depth + 1)?))).collect::<Option<_>>()?),
            v => v.clone(),
        })
    }
    let out = walk(params, (clip, sound), 0)?;
    // a treatment is about its own shot: it may name no other clip
    let own = ["clip", "clips"].iter().all(|k| match params.get(k) {
        None => true,
        Some(Value::Array(a)) => a.iter().all(|x| x == "$clip" || x == "$sound"),
        Some(x) => x == "$clip" || x == "$sound",
    });
    let named = ["clip", "clips"].iter().any(|k| params.get(k).is_some());
    (own && named).then_some(out)
}
