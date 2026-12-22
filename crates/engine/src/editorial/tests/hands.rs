//! What somebody did to a cut by hand is known, kept, and never quietly undone; and what is
//! protected is looked for in the cut as it is, not in the plan.

use super::*;

impl Kit {
    /// Three plain shots: garden 0–3, voice 3–6, ride 6–10; `extra` joins the plan.
    fn plain(extra: Value) -> Kit {
        let mut k = Kit::new();
        k.ok("editorial.begin", json!({"request": "A small film of Minh"}));
        let mut plan = json!({
            "premise": "an afternoon",
            "shots": [
                {"id": "a", "item": k.garden, "fromSeconds": 1.0, "toSeconds": 4.0, "reason": "where we are"},
                {"id": "b", "item": k.bike, "fromSeconds": 2.0, "toSeconds": 5.0, "reason": "who is there"},
                {"id": "c", "item": k.bike, "fromSeconds": 14.0, "toSeconds": 18.0, "reason": "again"},
            ],
        });
        for (key, v) in extra.as_object().unwrap() {
            plan[key] = v.clone();
        }
        let r = k.ok("editorial.plan", json!({"set": plan}));
        assert_eq!(r["ok"], true, "{r}");
        k.ok("editorial.apply", json!({}));
        k
    }

    fn revise(&mut self, patch: Value) -> Value {
        self.ok("editorial.revise", json!({"hypothesis": "better", "patch": patch}))
    }

    fn track_of(&self, c: ClipId) -> String {
        let q = self.seq();
        let t = q.find_item(c).unwrap().0;
        let of = |l: &[filmagic_project::Track], p: &str| l.iter().position(|x| x.id == t).map(|i| format!("{p}{}", i + 1));
        of(&q.video_tracks, "V").or_else(|| of(&q.audio_tracks, "A")).unwrap()
    }

    fn move_to(&mut self, c: ClipId, track: &str, time: f64) {
        self.ok("timeline.move", json!({"moves": [{"clip": c.0, "track": track, "time": at(time).0}], "linked": false}));
    }

    /// Protect a stretch of the bicycle footage.
    fn protect(&mut self, from: f64, to: f64, what: Value) {
        self.ok(
            "editorial.moments",
            json!({"add": [{"title": "The words", "item": self.bike, "fromSeconds": from, "toSeconds": to, "standing": "essential", "protect": what}]}),
        );
    }

    /// What stands in the way of delivering the newest version.
    fn stands(&mut self) -> String {
        self.ok("editorial.finish", json!({}))["stands"].to_string()
    }
}

#[test]
fn a_clip_of_ones_own_stays_after_its_shot_when_the_next_one_goes() {
    let mut k = Kit::plain(json!({}));
    // the first shot is cut in two: its second half is a clip nobody planned
    k.ok("timeline.razor", json!({"time": at(1.0).0}));
    let half = k.story("v1")[1];
    assert_eq!(half, (k.garden, 1.0, 3.0, 2.0));
    k.revise(json!([{"op": "remove", "id": "b"}]));
    let (g, b) = (k.garden, k.bike);
    assert_eq!(k.story("v2"), [(g, 0.0, 1.0, 1.0), (g, 1.0, 3.0, 2.0), (b, 3.0, 7.0, 14.0)]);
    // and when nothing follows it any more
    k.revise(json!([{"op": "remove", "id": "c"}]));
    assert_eq!(k.story("v3"), [(g, 0.0, 1.0, 1.0), (g, 1.0, 3.0, 2.0)]);
}

#[test]
fn a_longer_head_does_not_pull_the_clip_before_it_in() {
    let mut k = Kit::plain(json!({}));
    k.ok("timeline.razor", json!({"time": at(1.0).0}));
    k.revise(json!([{"op": "change", "id": "b", "fromSeconds": 1.0}]));
    let (g, b) = (k.garden, k.bike);
    assert_eq!(k.story("v2"), [(g, 0.0, 1.0, 1.0), (g, 1.0, 3.0, 2.0), (b, 3.0, 7.0, 1.0), (b, 7.0, 11.0, 14.0)]);
}

#[test]
fn a_picture_that_was_moved_or_deleted_by_hand_does_not_stop_the_work() {
    let mut k = Kit::plain(json!({}));
    let p = k.picture("v1", "b").id;
    k.move_to(p, "V2", 3.0);
    assert_eq!(k.ok("editorial.status", json!({}))["versions"][0]["editedByHand"], json!(["b"]));
    k.revise(json!([{"op": "change", "id": "a", "toSeconds": 3.0}]));
    let now = k.picture("v2", "b");
    assert_eq!((k.track_of(now.id), now.start, k.sound("v2", "b").start), ("V2".into(), at(2.0), at(2.0)));
    assert_eq!(k.picture("v2", "c").start, at(5.0));
    // moved over another shot, it is a picture in that picture, and the film closes up behind it
    let mut k = Kit::plain(json!({}));
    for c in k.clips("v1", "b") {
        let t = if k.track_of(c).starts_with('V') { "V2" } else { "A2" };
        if t == "A2" && k.seq().audio_tracks.len() < 2 {
            k.ok("sequence.addTracks", json!({"video": 0, "audio": 1}));
        }
        k.move_to(c, t, 7.0);
    }
    k.revise(json!([{"op": "change", "id": "a", "toSeconds": 3.0}]));
    let gap = k.picture("v2", "c").start - k.picture("v2", "a").end();
    assert_eq!(k.picture("v2", "b").start - k.picture("v2", "c").start, at(1.0), "it stays over the same frames (a gap of {} s)", gap.seconds());
    // its picture gone and its voice kept: black under the voice, as somebody wanted it
    let mut k = Kit::plain(json!({}));
    let p = k.picture("v1", "b").id;
    k.ok("clip.link", json!({"clips": [p.0]}));
    k.ok("edit.clear", json!({"clips": [p.0]}));
    k.revise(json!([{"op": "change", "id": "a", "toSeconds": 3.0}]));
    assert_eq!((k.sound("v2", "b").start, k.picture("v2", "c").start), (at(2.0), at(5.0)));
}

#[test]
fn a_title_or_a_cue_moved_by_hand_is_known_as_such() {
    let title = |text: &str| json!([{"id": "t", "text": text, "at": {"shot": "a", "offsetSeconds": 0.4}, "seconds": 2.0, "reason": "whose"}]);
    let mut k = Kit::plain(json!({"titles": title("Minh")}));
    let none = k.ok("editorial.status", json!({}));
    assert!(none["versions"][0].get("editedByHand").is_none(), "{none}");
    let t = k.picture("v1", "t").id;
    k.move_to(t, "V3", 0.8);
    assert_eq!(k.ok("editorial.status", json!({}))["versions"][0]["editedByHand"], json!(["t"]));
    let patch = json!([{"op": "change", "id": "t", "text": "Minh, seven"}]);
    let e = k.refused("editorial.revise", json!({"hypothesis": "who is it", "patch": patch}));
    assert!(e.contains("t (edited by hand)"), "{e}");
    // another change leaves it where it was put, and it is still known as moved
    k.revise(json!([{"op": "change", "id": "c", "toSeconds": 17.0}]));
    assert_eq!(k.picture("v2", "t").start, at(0.8));
    assert_eq!(k.ok("editorial.status", json!({}))["versions"][1]["editedByHand"], json!(["t"]));
}

#[test]
fn sound_cut_off_by_hand_does_not_come_back() {
    let mut k = Kit::plain(json!({}));
    let c = k.sound("v1", "a").id.0;
    k.ok("timeline.trim", json!({"clip": c, "edge": "out", "mode": "regular", "delta": -at(1.0).0, "linked": false}));
    k.revise(json!([{"op": "change", "id": "b", "fromSeconds": 2.4}]));
    assert_eq!((k.picture("v2", "a").end(), k.sound("v2", "a").end()), (at(3.0), at(2.0)));
}

#[test]
fn what_a_split_edit_took_comes_back_even_to_a_shot_changed_by_hand() {
    let mut k = Kit::plain(json!({}));
    k.revise(json!([{"op": "change", "id": "b", "cut": {"kind": "J", "frames": 10, "reason": "the voice first"}}]));
    let a = k.sound("v2", "a");
    assert_eq!(a.end(), at(2.6));
    k.ok("clip.audioGain", json!({"clips": [a.id.0], "mode": "set", "db": -3.0}));
    k.revise(json!([{"op": "change", "id": "b", "cut": {"kind": "straight"}}]));
    let a = k.sound("v3", "a");
    assert_eq!((a.end(), a.gain_db, k.sound("v3", "b").start), (at(3.0), -3.0, at(3.0)));
}

#[test]
fn a_split_edit_takes_nothing_from_a_protected_moment() {
    let mut k = Kit::plain(json!({}));
    // the last words end a fifth of a second before the shot does
    k.protect(2.0, 4.8, json!(true));
    let r = k.revise(json!([{"op": "change", "id": "c", "cut": {"kind": "J", "frames": 20, "reason": "the ride is heard first"}}]));
    assert!(r["notes"].to_string().contains("protected"), "{r}");
    assert_eq!((k.sound("v2", "b").end(), k.sound("v2", "c").start), (at(5.8), at(5.8)));
    assert!(!k.stands().contains("The words"));
}

#[test]
fn whatever_hides_a_protected_moment_is_named_at_the_end() {
    let music = json!([{"id": "m", "role": "music", "item": 0, "from": {"shot": "a"}, "to": {"shot": "c", "edge": "end"}, "gainDb": -6.0, "reason": "carries it", "licence": "own"}]);
    let built = || {
        let mut cue = music.clone();
        cue[0]["item"] = json!(Kit::new().music);
        let mut k = Kit::plain(json!({"cues": cue}));
        k.protect(2.0, 5.0, json!(true));
        // protected after the music was laid: the next version makes room for it
        k.revise(json!([{"op": "change", "id": "c", "toSeconds": 17.0}]));
        assert!(!k.stands().contains("The words"), "{}", k.stands());
        k
    };
    let mut k = built();
    let r = k.ok("editorial.finish", json!({}));
    assert_eq!(r["summary"]["keptWhole"], json!(["The words"]), "{r}");
    type Harm = fn(&mut Kit);
    let harms: [(&str, Harm); 6] = [
        ("another picture lies over it", |k| {
            k.ok("timeline.place", json!({"item": k.garden, "track": "V2", "time": at(4.0).0, "sourceIn": at(8.0).0, "duration": at(1.0).0, "audio": false}));
        }),
        ("turned down", |k| {
            let c = k.sound("v2", "b").id.0;
            k.ok("clip.audioGain", json!({"clips": [c], "mode": "set", "db": -96.0}));
        }),
        ("turned down", |k| {
            let c = k.sound("v2", "b").id.0;
            k.ok("essentialSound.setType", json!({"clips": [c], "type": "dialogue"}));
            k.ok("essentialSound.set", json!({"clips": [c], "key": "mute", "value": true}));
        }),
        ("its picture is not whole", |k| {
            let c = k.picture("v2", "b").id.0;
            k.ok("clip.frameHold", json!({"clips": [c], "time": k.picture("v2", "b").start.0}));
        }),
        ("without giving way", |k| {
            let c = k.sound("v2", "m").id;
            let id = k.s.state.active_sequence.unwrap();
            k.s.edit("Unduck", |p, _| {
                let it = p.sequence_mut(id).unwrap().find_item_mut(c).unwrap().1;
                it.effect_mut("volume").unwrap().param_mut("level").unwrap().keyframes.clear();
                Ok(())
            })
            .unwrap();
        }),
        ("without giving way", |k| {
            k.ok("timeline.place", json!({"item": k.music, "audioTrack": "new", "time": at(3.5).0, "sourceIn": 0, "duration": at(2.0).0, "video": false}));
        }),
    ];
    for (i, (says, harm)) in harms.iter().enumerate() {
        let mut k = built();
        harm(&mut k);
        let r = k.ok("editorial.finish", json!({}));
        let stands = r["stands"].to_string();
        assert!(stands.contains("The words") && stands.contains(says), "harm {i}, {says}: {stands}");
        assert_eq!(r["summary"]["keptWhole"], json!([]), "harm {i}");
    }
}

#[test]
fn music_already_laid_makes_room_for_a_moment_protected_later() {
    let cue = |item: u64| json!([{"id": "m", "role": "music", "item": item, "from": {"shot": "a"}, "to": {"shot": "c", "edge": "end"}, "reason": "carries it", "licence": "own"}]);
    let title = json!([{"id": "t", "text": "Minh", "at": {"shot": "a"}, "seconds": 2.0, "reason": "whose"}]);
    let mut k = Kit::plain(json!({"cues": cue(Kit::new().music), "titles": title}));
    // nobody speaks here
    k.ok("editorial.moments", json!({"add": [{"title": "The birds", "item": k.garden, "fromSeconds": 1.2, "toSeconds": 3.0, "standing": "essential", "protect": {"sound": true, "picture": false, "reason": "the quiet"}}]}));
    assert!(k.stands().contains("without giving way"));
    // only a title changes: no picture does
    k.revise(json!([{"op": "change", "id": "t", "text": "Minh, seven"}]));
    assert!(!k.stands().contains("The birds"), "{}", k.stands());
}

#[test]
fn half_of_a_protected_sound_is_not_the_sound() {
    let mut k = Kit::plain(json!({}));
    k.protect(10.5, 13.0, json!({"sound": true, "picture": false, "reason": "the laugh"}));
    let laugh = |to: f64| json!([{"op": "add", "cue": {"id": "laugh", "role": "voice", "item": k.bike, "sourceSeconds": 10.5, "from": {"shot": "a"}, "to": {"shot": "a", "edge": "start", "offsetSeconds": to}, "reason": "over the garden"}}]);
    let (part, whole) = (laugh(1.0), laugh(2.52));
    let r = k.ok("editorial.plan", json!({"patch": part}));
    assert!(r["ok"] == false && r["errors"].to_string().contains("The words"), "{r}");
    k.ok("editorial.plan", json!({"patch": [{"op": "remove", "id": "laugh"}]}));
    let r = k.ok("editorial.plan", json!({"patch": whole}));
    assert_eq!(r["ok"], true, "{r}");
}

#[test]
fn what_a_version_settled_is_open_again_without_it() {
    let mut k = Kit::plain(json!({}));
    let r = k.ok("editorial.review", json!({"findings": [{"seat": "editor", "severity": "blocking", "text": "the end drags", "basis": "frames"}]}));
    let id = r["added"][0].clone();
    k.ok("editorial.revise", json!({"hypothesis": "sooner", "patch": [{"op": "change", "id": "c", "toSeconds": 16.0}], "settles": [id]}));
    assert!(!k.stands().contains("the end drags"));
    k.ok("edit.undo", json!({}));
    assert!(k.stands().contains("the end drags"));
    k.ok("edit.redo", json!({}));
    assert!(!k.stands().contains("the end drags"));
    k.ok("editorial.compare", json!({"choose": "v1"}));
    assert!(k.stands().contains("the end drags"));
}

#[test]
fn an_undone_round_is_not_counted() {
    let mut k = Kit::plain(json!({}));
    k.ok("editorial.brief", json!({"maxCycles": 1}));
    let r = k.revise(json!([{"op": "change", "id": "c", "toSeconds": 17.0}]));
    assert_eq!(r["cyclesLeft"], 0);
    k.ok("edit.undo", json!({}));
    k.revise(json!([{"op": "change", "id": "c", "toSeconds": 16.0}]));
}

#[test]
fn an_effect_shorter_than_its_cue_is_said_and_nothing_is_done() {
    let mut k = Kit::plain(json!({}));
    let dir = tmp_dir("editorial-pack");
    crate::recipes::tests::own_pack(&mut k.s, &dir);
    let cue = |to: f64| json!([{"op": "add", "cue": {"id": "boom", "role": "effect", "asset": "mine/sfx-boom", "from": {"shot": "c"}, "to": {"shot": "c", "edge": "start", "offsetSeconds": to}, "reason": "the drop"}}]);
    k.s.saved_revision = k.s.revision;
    let before = k.s.project.clone();
    let e = k.refused("editorial.revise", json!({"hypothesis": "a jolt", "patch": cue(2.0)}));
    assert!(e.contains("boom") && e.contains("there are 0.5 s"), "{e}");
    assert_eq!(*before, *k.s.project);
    assert!(!k.s.is_dirty(), "a refused revision leaves a saved project saved");
    k.revise(cue(0.48));
    assert_eq!((k.sound("v2", "boom").start, k.sound("v2", "boom").end()), (at(6.0), at(6.48)));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_plan_that_was_never_built_is_not_thrown_away_unsaid() {
    let mut k = Kit::plain(json!({}));
    k.ok("editorial.plan", json!({"patch": [{"op": "remove", "id": "a"}]}));
    let patch = json!([{"op": "change", "id": "c", "toSeconds": 17.0}]);
    let e = k.refused("editorial.revise", json!({"hypothesis": "sooner", "patch": patch}));
    assert!(e.contains("never built") && e.contains("editorial.apply"), "{e}");
    let r = k.ok("editorial.compare", json!({"choose": "v1"}));
    assert!(r["warning"].to_string().contains("never built"), "{r}");
    k.revise(patch);
    assert_eq!(k.story("v2").len(), 3);
}

/// Whatever was done by hand, a revision is made or refused for a reason a person can act on; the
/// version before is untouched, and no clip of somebody's own is cut into.
#[test]
fn any_hand_edit_and_any_revision_get_along() {
    let mut seed = 0x0F0F_1357_2468_ACE1_u64;
    let mut roll = |n: u64| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed >> 11) % n.max(1)
    };
    let music = Kit::new().music;
    let extra = json!({
        "titles": [{"id": "t", "text": "Minh", "at": {"shot": "b", "offsetSeconds": 0.4}, "seconds": 1.0, "reason": "whose"}],
        "cues": [{"id": "m", "role": "music", "item": music, "from": {"shot": "b"}, "to": {"shot": "c", "edge": "end"}, "reason": "carries it", "licence": "own"}],
    });
    let (mut made, mut refused) = (0, 0);
    for round in 0..100 {
        let mut k = Kit::plain(extra.clone());
        let mut story = vec![];
        for _ in 0..=roll(3) {
            let clips: Vec<(ClipId, TrackItem)> = k.seq().all_tracks().flat_map(|t| &t.items).map(|i| (i.id, i.clone())).collect();
            let Some((c, it)) = clips.get(roll(clips.len() as u64) as usize).cloned() else { break };
            let t = at(roll(12) as f64);
            let linked = roll(2) == 0;
            let (id, p) = match roll(7) {
                0 => ("timeline.razor", json!({"time": t.0})),
                1 => ("edit.clear", json!({"clips": [c.0]})),
                2 => ("edit.rippleDelete", json!({"clips": [c.0]})),
                3 => ("timeline.trim", json!({"clip": c.0, "edge": "out", "mode": "regular", "delta": -(it.duration.0 / 3), "linked": linked})),
                4 => ("timeline.trim", json!({"clip": c.0, "edge": "in", "mode": "ripple", "delta": it.duration.0 / 4, "linked": linked})),
                5 => (
                    "timeline.move",
                    json!({"moves": [{"clip": c.0, "track": format!("{}{}", &k.track_of(c)[..1], 1 + roll(2)), "time": t.0}], "linked": linked}),
                ),
                _ => (
                    "timeline.place",
                    json!({"item": k.garden, "track": if roll(2) == 0 { "V1" } else { "V3" }, "time": t.0, "sourceIn": at(8.0).0, "duration": at(1.0).0, "audio": false}),
                ),
            };
            // (some make no sense on some clips, and are refused)
            let done = k.s.execute(id, p.clone()).is_ok();
            story.push(format!("{id} {p} {done}"));
        }
        let hands = ["stop", "keep", "replace"][roll(3) as usize];
        let patch = match roll(6) {
            0 => json!([{"op": "remove", "id": "b"}, {"op": "remove", "id": "t"}, {"op": "change", "id": "m", "from": {"shot": "c"}}]),
            1 => json!([{"op": "change", "id": "b", "fromSeconds": 1.0}]),
            2 => json!([{"op": "change", "id": "a", "toSeconds": 3.0}, {"op": "change", "id": "c", "cut": {"kind": "J", "frames": 10, "reason": "sooner"}}]),
            3 => json!([{"op": "move", "id": "c", "after": "a"}, {"op": "change", "id": "m", "to": {"shot": "b", "edge": "end"}}]),
            4 => json!([{"op": "change", "id": "t", "text": "Minh, seven"}]),
            _ => {
                json!([{"op": "add", "after": "a", "shot": {"id": "d", "item": k.garden, "fromSeconds": 5.0, "toSeconds": 6.0, "reason": "a breath"}}, {"op": "remove", "id": "a"}])
            }
        };
        story.push(format!("{hands} {patch}"));
        let (before, base) = (k.cut("v1").clone(), k.version("v1"));
        let planned: Vec<ClipId> = base.built.values().flatten().map(|b| b.clip).collect();
        let own: Vec<TrackItem> = before.all_tracks().flat_map(|t| &t.items).filter(|i| !planned.contains(&i.id)).cloned().collect();
        match k.s.execute("editorial.revise", json!({"hypothesis": "better", "patch": patch, "hands": hands})) {
            Ok(r) => {
                made += 1;
                let after = k.cut("v2");
                for o in &own {
                    let now = after.find_item(o.id).map(|x| (x.1.duration, x.1.source_in));
                    let said = r["warnings"].to_string().contains("cut into");
                    assert!(said || now == Some((o.duration, o.source_in)), "round {round}: a clip of somebody's own was changed: {story:#?}");
                }
                // and the next revision finds everything where this one left it
                let next = json!({"hypothesis": "calmer", "hands": "keep", "patch": [{"op": "change", "id": "c", "toSeconds": 16.0, "cut": {"kind": "L", "frames": 8, "reason": "calmer"}}]});
                if let Err(e) = k.s.execute("editorial.revise", next) {
                    panic!("round {round}, the second revision: {e}\n{story:#?}");
                }
            }
            Err(e) => {
                refused += 1;
                let e = e.to_string();
                assert!(e.contains("by hand"), "round {round}: {e}\n{story:#?}");
            }
        }
        assert_eq!(*k.cut("v1"), before, "round {round}: {story:#?}");
    }
    assert!(made > 50 && refused > 5, "made {made}, refused {refused}");
}
