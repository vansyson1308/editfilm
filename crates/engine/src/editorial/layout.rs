//! Where every decision of a plan falls in time: pure arithmetic on exact ticks, on the frame grid.
//!
//! Shots follow one another; everything else hangs on a shot. So a change to the music moves no
//! picture, and a trimmed shot takes its titles, cutaways and cues along.

use std::collections::BTreeMap;

use filmagic_project::editorial::{Anchor, Plan, Shot, Span};
use filmagic_time::{FrameRate, Tick};

/// Where the decisions of a plan sit in the sequence.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) struct Layout {
    /// Shots, in playing order.
    pub shots: Vec<(String, Span)>,
    /// Cutaways, cues and titles; one whose anchor is missing is left out.
    pub hung: BTreeMap<String, Span>,
}

impl Layout {
    pub fn shot(&self, id: &str) -> Option<Span> {
        self.shots.iter().find(|s| s.0 == id).map(|s| s.1)
    }
    pub fn get(&self, id: &str) -> Option<Span> {
        self.shot(id).or_else(|| self.hung.get(id).copied())
    }
    pub fn end(&self) -> Tick {
        self.shots.last().map_or(Tick::ZERO, |s| s.1.to)
    }
}

/// How long a shot plays: its media at its speed, in whole frames, never less than one.
pub(super) fn shot_len(s: &Shot, rate: FrameRate) -> Tick {
    let len = s.span.len();
    let played = if s.speed == 1.0 || !s.speed.is_finite() || s.speed <= 0.0 { len } else { Tick((len.0 as f64 / s.speed).round() as i64) };
    rate.snap_nearest(played).max(rate.frame_duration())
}

/// The time an anchor names, given where the shots are.
pub(super) fn at(a: &Anchor, shot: impl Fn(&str) -> Option<Span>, rate: FrameRate) -> Option<Tick> {
    let s = shot(&a.shot)?;
    Some(rate.snap_nearest((if a.end { s.to } else { s.from }) + a.offset).max(Tick::ZERO))
}

/// Lay out a plan as if nothing had been changed by hand.
pub(super) fn planned(plan: &Plan, rate: FrameRate) -> Layout {
    let mut t = Tick::ZERO;
    let shots = plan
        .shots
        .iter()
        .map(|s| {
            let from = t;
            t += shot_len(s, rate);
            (s.id.clone(), Span::new(from, t))
        })
        .collect();
    hang(plan, shots, rate)
}

/// Hang everything that is not a shot on shots at given places.
pub(super) fn hang(plan: &Plan, shots: Vec<(String, Span)>, rate: FrameRate) -> Layout {
    let places: BTreeMap<&str, Span> = shots.iter().map(|(id, s)| (id.as_str(), *s)).collect();
    let find = |id: &str| places.get(id).copied();
    let end = shots.last().map_or(Tick::ZERO, |s| s.1.to);
    let mut hung = BTreeMap::new();
    for c in &plan.cutaways {
        if let Some(from) = at(&c.at, find, rate) {
            hung.insert(c.id.clone(), Span::new(from, from + rate.snap_nearest(c.span.len()).max(rate.frame_duration())));
        }
    }
    for c in &plan.cues {
        if let (Some(from), Some(to)) = (at(&c.from, find, rate), at(&c.to, find, rate)) {
            hung.insert(c.id.clone(), Span::new(from, to.min(end)));
        }
    }
    for x in &plan.titles {
        if let Some(from) = at(&x.at, find, rate) {
            hung.insert(x.id.clone(), Span::new(from, from + rate.snap_nearest(x.length).max(rate.frame_duration())));
        }
    }
    Layout { shots, hung }
}
