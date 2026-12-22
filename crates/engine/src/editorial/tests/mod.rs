//! The editorial layer end to end, on footage made here: a child learning to ride a bicycle (a
//! voice, a fall, a silence, a laugh), a quiet garden, and a piece of music.
//!
//! What a real agent would see and hear is written into these tests by hand. They prove that
//! decisions become the edit they describe and that nothing else changes; they prove nothing about
//! whether a film is moving.

mod build;
mod hands;
mod hostile;
mod notebook;
mod scale;
mod scenarios;

use std::path::PathBuf;
use std::sync::OnceLock;

use filmagic_project::{ClipId, ItemId, Sequence, TrackItem};
use filmagic_time::{FrameRate, Tick};
use serde_json::{Value, json};

use crate::Session;
use crate::media_test_util::tmp_dir;
use crate::recipes::tests::{import, movie, rally_sound, voice, wav};

const SR: f64 = 48_000.0;
const RATE: FrameRate = FrameRate::FPS_25;

struct Media {
    bike: PathBuf,
    garden: PathBuf,
    music: PathBuf,
}

/// The footage, written once for all tests.
fn media() -> &'static Media {
    static M: OnceLock<Media> = OnceLock::new();
    M.get_or_init(|| {
        let dir = tmp_dir("editorial-footage");
        // 0–2 garden sounds, 2–5 “hold on tight”, 5–8 riding, 8 the fall, 8–10.5 nobody speaks,
        // 10.5–13 the laugh, 15–18 “again!”
        let mut bike = rally_sound(20.0, &[8.0], &[]);
        voice(&mut bike, 2.0, 5.0);
        voice(&mut bike, 10.5, 13.0);
        voice(&mut bike, 15.0, 18.0);
        let garden = rally_sound(12.0, &[], &[(0.0, 12.0)]);
        let music: Vec<f32> = (0..(30.0 * SR) as usize).map(|i| 0.2 * (2.0 * std::f64::consts::PI * 220.0 * i as f64 / SR).sin() as f32).collect();
        let m = dir.join("music.wav");
        wav(&m, &music);
        Media { bike: movie(&dir, "bike", &bike, &[(5.0, 8.0), (13.0, 19.0)]), garden: movie(&dir, "garden", &garden, &[(3.0, 9.0)]), music: m }
    })
}

/// A project with the footage imported and nothing else.
struct Kit {
    s: Session,
    bike: u64,
    garden: u64,
    music: u64,
}

impl Kit {
    fn new() -> Kit {
        let m = media();
        let mut s = Session::default();
        s.packs.set_dir(&tmp_dir("editorial-data"));
        let (bike, garden, music) = (import(&mut s, &m.bike), import(&mut s, &m.garden), import(&mut s, &m.music));
        Kit { s, bike, garden, music }
    }

    /// Kit with a brief, the fall and the laugh protected, and [`Kit::first_plan`] planned.
    fn planned() -> Kit {
        let mut k = Kit::new();
        k.ok("editorial.begin", json!({"request": "Make a little film of Minh learning to ride. Keep it real.", "genres": ["family"]}));
        k.ok(
            "editorial.moments",
            json!({"add": [
                {"title": "Hold on tight", "item": k.bike, "fromSeconds": 2.0, "toSeconds": 5.0, "standing": "supporting"},
                {"title": "The fall, and nobody speaks", "item": k.bike, "fromSeconds": 7.0, "toSeconds": 10.4, "standing": "essential",
                 "protect": {"picture": true, "sound": true, "reason": "the silence is the scene"}},
                {"title": "The laugh", "item": k.bike, "fromSeconds": 10.5, "toSeconds": 13.0, "standing": "essential", "protect": true},
            ]}),
        );
        let plan = k.first_plan();
        let r = k.ok("editorial.plan", json!({"set": plan}));
        assert_eq!(r["ok"], true, "{r}");
        k
    }

    fn built() -> Kit {
        let mut k = Kit::planned();
        k.ok("editorial.apply", json!({"name": "First cut"}));
        k
    }

    fn first_plan(&self) -> Value {
        let (bike, garden, music) = (self.bike, self.garden, self.music);
        json!({
            "premise": "Falling is part of it, and so is laughing",
            "ending": {"kind": "fade", "frames": 25, "reason": "let the evening close"},
            "beats": [
                {"id": "before", "purpose": "somebody holds the saddle", "feeling": "trust"},
                {"id": "fall", "purpose": "it goes wrong, and it is all right"},
                {"id": "again", "purpose": "it goes on"},
            ],
            "shots": [
                {"id": "garden", "beat": "before", "item": garden, "fromSeconds": 1.0, "toSeconds": 4.0, "reason": "where we are, in its own quiet"},
                {"id": "hold", "beat": "before", "item": bike, "fromSeconds": 2.0, "toSeconds": 5.0, "reason": "who is there", "cut": {"kind": "J", "frames": 12, "reason": "the voice calls us over"}},
                {"id": "fall", "beat": "fall", "item": bike, "fromSeconds": 7.0, "toSeconds": 13.0, "reason": "the fall, the silence and the laugh, uncut"},
                {"id": "ride", "beat": "again", "item": bike, "fromSeconds": 14.0, "toSeconds": 18.0, "reason": "again"},
            ],
            "cutaways": [
                {"id": "leaves", "item": garden, "fromSeconds": 5.0, "toSeconds": 6.0, "at": {"shot": "ride", "offsetSeconds": 1.0}, "reason": "a breath"},
            ],
            "cues": [
                {"id": "tune", "role": "music", "item": music, "from": {"shot": "hold", "offsetSeconds": 0.0}, "to": {"shot": "ride", "edge": "end"},
                 "gainDb": -12.0, "fadeInSeconds": 1.0, "fadeOutSeconds": 1.0, "reason": "carries the afternoon", "licence": "own recording"},
            ],
            "titles": [
                {"id": "name", "text": "Mùa hè của Minh", "at": {"shot": "garden", "offsetSeconds": 0.4}, "seconds": 2.0, "reason": "whose summer"},
            ],
        })
    }

    fn ok(&mut self, id: &str, p: Value) -> Value {
        self.s.execute(id, p.clone()).unwrap_or_else(|e| panic!("{id} {p}: {e}"))
    }

    fn refused(&mut self, id: &str, p: Value) -> String {
        match self.s.execute(id, p.clone()) {
            Ok(r) => panic!("{id} {p} should be refused, and answered {r}"),
            Err(e) => e.to_string(),
        }
    }

    fn seq(&self) -> &Sequence {
        self.s.active_sequence().unwrap()
    }

    fn version(&self, id: &str) -> filmagic_project::editorial::Version {
        self.s.project.editorial.as_ref().unwrap().version(id).unwrap().clone()
    }

    /// The clips of a decision in a version.
    fn clips(&self, version: &str, decision: &str) -> Vec<ClipId> {
        self.version(version).built[decision].iter().map(|b| b.clip).collect()
    }

    fn cut(&self, version: &str) -> &Sequence {
        self.s.project.sequence(self.version(version).sequence).unwrap()
    }

    fn picture(&self, version: &str, decision: &str) -> TrackItem {
        let q = self.cut(version);
        let ids = self.clips(version, decision);
        q.video_tracks.iter().flat_map(|t| &t.items).find(|i| ids.contains(&i.id)).unwrap_or_else(|| panic!("no picture of {decision} in {version}")).clone()
    }

    fn sound(&self, version: &str, decision: &str) -> TrackItem {
        let q = self.cut(version);
        let ids = self.clips(version, decision);
        q.audio_tracks.iter().flat_map(|t| &t.items).find(|i| ids.contains(&i.id)).unwrap_or_else(|| panic!("no sound of {decision} in {version}")).clone()
    }

    /// V1 as (item, from, to, source in) in seconds.
    fn story(&self, version: &str) -> Vec<(u64, f64, f64, f64)> {
        let r = |t: Tick| (t.seconds() * 1000.0).round() / 1000.0;
        self.cut(version).video_tracks[0].items.iter().map(|i| (i.item.0, r(i.start), r(i.end()), r(i.source_in))).collect()
    }
}

fn at(seconds: f64) -> Tick {
    RATE.snap_nearest(Tick::from_seconds_f64(seconds))
}

fn item(id: u64) -> ItemId {
    ItemId(id)
}
