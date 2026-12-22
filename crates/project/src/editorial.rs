//! The editorial notebook: why a film is cut the way it is, kept with the project (schema v18).
//!
//! A project's timeline says *what* the edit is. The notebook says what was asked for (the
//! [`Brief`]), what is known about the footage and how it is known ([`Observation`]), which
//! stretches matter and to whom ([`Moment`]), what each cut, sound and title is for ([`Plan`]),
//! which sequence each plan became ([`Version`]) and what was found wrong with it ([`Review`]).
//!
//! It holds decisions, never media: source ranges are ids and exact times, and nothing here is
//! needed to render. Clips a version names may have been deleted or changed by hand since, so
//! every reader looks them up in the sequence and copes when they are gone.
//!
//! The engine's `editorial.*` commands write it. Writing is not a timeline edit: it makes no undo
//! step, and undo and redo carry the notebook along unchanged, so undoing a cut never forgets
//! what was learnt about the footage.

use std::collections::BTreeMap;
use std::sync::Arc;

use filmagic_time::Tick;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{ClipId, ItemId, TrackId};

/// A stretch of source media, or of a sequence.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Span {
    pub from: Tick,
    pub to: Tick,
}

impl Span {
    pub fn new(from: Tick, to: Tick) -> Self {
        Self { from, to }
    }
    /// Its length; never negative, whatever a file says.
    pub fn len(&self) -> Tick {
        (self.to - self.from).max(Tick::ZERO)
    }
    pub fn is_empty(&self) -> bool {
        self.to <= self.from
    }
    pub fn overlaps(&self, o: &Span) -> bool {
        self.from < o.to && o.from < self.to
    }
    /// Whether all of `o` lies inside this one, give or take `slack` at each end.
    pub fn covers(&self, o: &Span, slack: Tick) -> bool {
        self.from <= o.from + slack && self.to + slack >= o.to
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Editorial {
    /// Source of the notebook's own ids (`o12`, `m3`, `v2`…); apart from the project's ids, so
    /// that note-taking never moves them.
    pub next: u64,
    /// Goes up with every change to the notebook.
    pub revision: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub brief: Option<Brief>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub observations: Vec<Observation>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub moments: Vec<Moment>,
    /// The plan being worked on. Applying it makes a [`Version`], which keeps its own copy.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub plan: Option<Arc<Plan>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub versions: Vec<Version>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub reviews: Vec<Review>,
    /// What Filmagic has laid out as pictures for whoever is editing, for honest coverage.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub looks: Vec<Look>,
    /// What the person likes and avoids, for this project (`editorial.taste`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub taste: Vec<Preference>,
    /// Most revisions to make before asking the person (0: the default).
    pub max_cycles: u32,
}

/// Whether something was said by the person, or worked out by the agent.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Origin {
    Stated,
    #[default]
    Inferred,
}

/// What a [`Preference`] is about.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Subject {
    Music,
    Sound,
    Pace,
    Effects,
    Titles,
    Colour,
    Story,
    Language,
    #[default]
    Other,
}

/// Something the person likes or avoids. The same shape is kept in a project and, only when the
/// person turned that on, in Filmagic's data folder for later projects.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preference {
    pub id: String,
    pub about: Subject,
    pub prefer: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub avoid: String,
    /// An inferred preference never outranks a stated one.
    pub origin: Origin,
    /// The person agreed with an inferred one.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub confirmed: bool,
    /// Their words, or what it was inferred from.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Brief {
    /// The person's own words.
    pub request: String,
    pub revision: u32,
    /// Genre strategies in play; more than one is a hybrid.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub genres: Vec<String>,
    /// Purpose, audience, emotion…, by key.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub fields: BTreeMap<String, Field>,
    /// The parts of the brief a plan is checked against (`music`, `originalSound`…).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub rules: BTreeMap<String, Rule>,
    /// Later directions, in order ("less cheesy").
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub directions: Vec<Direction>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Field {
    pub value: Vec<String>,
    pub origin: Origin,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Rule {
    pub value: Value,
    pub origin: Origin,
    /// The words it came from, or why it was inferred.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub why: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Direction {
    pub text: String,
    /// The version it was said about.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
    /// What it changed in the brief (`music: none`).
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub read_as: Vec<String>,
}

/// How sure a note is, by what kind of claim it makes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Claim {
    /// Measured by Filmagic, or read from the file or a transcript.
    Fact,
    /// Seen or heard by whoever wrote it.
    #[default]
    Observed,
    /// What it might mean. Never evidence on its own.
    Interpretation,
}

/// How a note's author came to know it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Basis {
    /// Still frames of the footage or of the cut.
    Frames,
    /// Moving pictures.
    Watched,
    /// The sound itself.
    Listened,
    /// Speech read from a transcript.
    Transcript,
    /// A number a Filmagic command answered.
    Measured,
    /// The person said so.
    Told,
    /// Reasoned from other notes.
    #[default]
    Reasoned,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Observation {
    pub id: String,
    pub item: ItemId,
    pub span: Span,
    /// Identifies the media as it was: when the file changes, the note is out of date.
    #[serde(default)]
    pub stamp: u64,
    #[serde(default)]
    pub claim: Claim,
    #[serde(default)]
    pub basis: Vec<Basis>,
    pub text: String,
    /// 0 to 1; None when nobody said.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confidence: Option<f64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
}

/// What a moment is to the film. How good it looks is a separate matter ([`Moment::flaws`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Standing {
    Essential,
    Supporting,
    Optional,
    Alternative,
    #[default]
    Uncertain,
    Rejected,
}

/// What of a protected moment no plan may take away.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Protection {
    /// Its picture is shown, whole and at its own speed.
    pub picture: bool,
    /// Its own sound is heard, whole and not under music.
    pub sound: bool,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Moment {
    pub id: String,
    pub title: String,
    pub item: ItemId,
    pub span: Span,
    #[serde(default)]
    pub stamp: u64,
    #[serde(default)]
    pub standing: Standing,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protect: Option<Protection>,
    /// What it gives a viewer.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub meaning: String,
    /// Technical faults (soft, shaky, noisy): facts to weigh, not a verdict.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flaws: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tags: Vec<String>,
    /// Moments to be weighed against each other (takes, angles) share a group.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// Observations it rests on.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

// ---------- the plan ----------

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    pub revision: u32,
    pub premise: String,
    /// How it is told: `chronological`, `opening-question`… free text.
    pub structure: String,
    /// Frame size and rate of a new sequence; from the footage when absent.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frame: Option<FrameSpec>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub beats: Vec<Beat>,
    /// The picture, in playing order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shots: Vec<Shot>,
    /// Pictures laid over the shots while their sound carries on.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cutaways: Vec<Cutaway>,
    /// Music, ambience, effects and sound borrowed from elsewhere.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub cues: Vec<Cue>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub titles: Vec<Title>,
    /// How the last shot leaves: a straight cut to nothing, or a fade.
    pub ending: Cut,
    /// How strongly each beat should be felt, as the author means it. Compared with, never
    /// derived from, what is measured.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub curves: Vec<Curve>,
    /// Decisions still open.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameSpec {
    pub width: u32,
    pub height: u32,
    #[serde(default)]
    pub fps: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Beat {
    pub id: String,
    pub title: String,
    /// What changes for the viewer here.
    pub purpose: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub feeling: String,
    /// What the beat asserts happened; it needs evidence.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub claim: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub evidence: Vec<String>,
}

/// What happens to a shot's own sound.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sound {
    pub keep: bool,
    pub gain_db: f64,
}

impl Default for Sound {
    fn default() -> Self {
        Self { keep: true, gain_db: 0.0 }
    }
}

/// How a shot is entered.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Cut {
    pub kind: CutKind,
    pub frames: u32,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CutKind {
    #[default]
    Straight,
    /// Its sound is heard before its picture is seen.
    J,
    /// The sound of the shot before runs on under it.
    L,
    Dissolve,
    /// Through black (or up from it, on the first shot).
    Fade,
}

/// An engine command run on a decision's clip once it is placed. `"$clip"` stands for the clip.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Treatment {
    pub command: String,
    pub params: Value,
    pub reason: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Shot {
    pub id: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub beat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<String>,
    pub item: ItemId,
    /// The media shown.
    pub span: Span,
    /// What this shot gives the viewer that another could not.
    pub reason: String,
    #[serde(default)]
    pub sound: Sound,
    /// Playing speed, 1 = as shot.
    #[serde(default = "one")]
    pub speed: f64,
    #[serde(default)]
    pub cut: Cut,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub treatments: Vec<Treatment>,
    /// Other stretches that could stand here, for a second look later.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alternatives: Vec<Alternative>,
}

fn one() -> f64 {
    1.0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Alternative {
    pub item: ItemId,
    pub span: Span,
    #[serde(default)]
    pub why: String,
}

/// A place in the film, tied to a shot so that it moves with it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Anchor {
    pub shot: String,
    /// From the shot's end instead of its start.
    pub end: bool,
    pub offset: Tick,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cutaway {
    pub id: String,
    pub at: Anchor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moment: Option<String>,
    pub item: ItemId,
    pub span: Span,
    pub reason: String,
    /// Its own sound, usually left out.
    #[serde(default = "silent")]
    pub sound: Sound,
}

fn silent() -> Sound {
    Sound { keep: false, gain_db: 0.0 }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Role {
    #[default]
    Music,
    Ambience,
    Effect,
    Voice,
}

/// A sound that is not a shot's own.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cue {
    pub id: String,
    pub role: Role,
    /// A project item, or…
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub item: Option<ItemId>,
    /// …an installed asset (`pack/item`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asset: Option<String>,
    /// Where in its own media it starts.
    #[serde(default)]
    pub source: Tick,
    pub from: Anchor,
    pub to: Anchor,
    #[serde(default)]
    pub gain_db: f64,
    #[serde(default)]
    pub fade_in: Tick,
    #[serde(default)]
    pub fade_out: Tick,
    /// Lowered under speech.
    #[serde(default)]
    pub duck: bool,
    /// What it does for the scene that the original sound does not.
    pub reason: String,
    /// What is known about the right to use it; empty when nothing is.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub licence: String,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Title {
    pub id: String,
    pub text: String,
    pub at: Anchor,
    pub length: Tick,
    /// `lower`, `center`, `upper`, or an anchor of `graphics.anchor`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub place: String,
    pub reason: String,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curve {
    /// `tension`, `intimacy`, `energy`, `humour`…
    pub name: String,
    /// (beat id, 0 to 1).
    pub points: Vec<(String, f64)>,
    pub note: String,
}

// ---------- versions and reviews ----------

/// One plan as it was built.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Version {
    pub id: String,
    pub name: String,
    /// The sequence it became. Undoing the build removes that sequence, redoing brings it back.
    pub sequence: ItemId,
    pub plan: Arc<Plan>,
    #[serde(default)]
    pub brief_revision: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<String>,
    /// What the revision was meant to improve, and how one would tell.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub hypothesis: String,
    /// The person's words that asked for it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub feedback: String,
    /// The clips each decision became, by decision id.
    #[serde(default)]
    pub built: BTreeMap<String, Vec<Built>>,
    /// The tracks each kind of sound and picture went on, by name (`story`, `music`…).
    #[serde(default)]
    pub tracks: BTreeMap<String, TrackId>,
    #[serde(default)]
    pub verdict: Verdict,
    /// Exported files' names (never their folders).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<String>,
}

/// A clip a decision became, and how it was then: a different print means it was edited by hand.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Built {
    pub clip: ClipId,
    pub print: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Verdict {
    #[default]
    Draft,
    /// The strongest so far.
    Keeper,
    Rejected,
    Final,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Review {
    pub id: String,
    pub version: String,
    /// The cut's print when it was reviewed: a later edit makes the review out of date.
    #[serde(default)]
    pub print: u64,
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// What the reviewer says holds up.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub strengths: Vec<String>,
    /// What Filmagic measured at the time.
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub measured: Value,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Severity {
    /// Must be fixed before delivery.
    Blocking,
    #[default]
    Important,
    Minor,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Finding {
    pub id: String,
    /// `viewer`, `editor`, `sound`, `director` or `technical`.
    pub seat: String,
    #[serde(default)]
    pub severity: Severity,
    pub text: String,
    /// Where in the cut.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub span: Option<Span>,
    /// The decisions it is about.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub decisions: Vec<String>,
    pub basis: Vec<Basis>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub suggestion: String,
    /// How it was settled: a version id, or why it was left.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub settled: String,
    /// The versions it was settled in. Where none of them is in a cut's line, it is open again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub settled_in: Vec<String>,
}

/// Frames that were laid out to be looked at: of an item's media, or of a sequence.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub item: ItemId,
    pub span: Span,
    pub frames: u32,
    /// The media's stamp, or the sequence's print, at the time.
    pub print: u64,
}

impl Editorial {
    /// A fresh id with `prefix` (`m7`).
    pub fn fresh(&mut self, prefix: &str) -> String {
        self.next = self.next.saturating_add(1);
        format!("{prefix}{}", self.next)
    }

    /// A version and the ones it was made from, back to the first.
    pub fn line_of(&self, id: &str) -> std::collections::BTreeSet<String> {
        let mut line = std::collections::BTreeSet::new();
        let mut at = Some(id.to_string());
        // (a damaged project may make a circle of them)
        while let Some(id) = at.filter(|id| !line.contains(id)) {
            at = self.version(&id).and_then(|v| v.parent.clone());
            line.insert(id);
        }
        line
    }

    pub fn version(&self, id: &str) -> Option<&Version> {
        self.versions.iter().find(|v| v.id == id)
    }

    pub fn moment(&self, id: &str) -> Option<&Moment> {
        self.moments.iter().find(|m| m.id == id)
    }

    /// Every project id it names, which new ids must stay clear of: a version would otherwise
    /// take a later sequence, given the same id, for its own.
    pub fn ids(&self) -> impl Iterator<Item = u64> + '_ {
        let plans = self.plan.iter().chain(self.versions.iter().map(|v| &v.plan));
        let planned = plans.flat_map(|p| {
            p.shots
                .iter()
                .flat_map(|s| std::iter::once(s.item).chain(s.alternatives.iter().map(|a| a.item)))
                .chain(p.cutaways.iter().map(|c| c.item))
                .chain(p.cues.iter().filter_map(|c| c.item))
        });
        self.observations
            .iter()
            .map(|o| o.item)
            .chain(self.moments.iter().map(|m| m.item))
            .chain(self.looks.iter().map(|l| l.item))
            .chain(self.versions.iter().map(|v| v.sequence))
            .chain(planned)
            .map(|i| i.0)
            .chain(self.versions.iter().flat_map(|v| v.built.values().flatten().map(|b| b.clip.0).chain(v.tracks.values().map(|t| t.0))))
    }
}

impl Plan {
    /// Every decision's id, in the order shots, cutaways, cues, titles.
    pub fn decisions(&self) -> impl Iterator<Item = &str> {
        self.shots
            .iter()
            .map(|s| s.id.as_str())
            .chain(self.cutaways.iter().map(|c| c.id.as_str()))
            .chain(self.cues.iter().map(|c| c.id.as_str()))
            .chain(self.titles.iter().map(|t| t.id.as_str()))
    }
}
