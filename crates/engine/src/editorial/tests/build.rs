//! A plan becomes the cut it describes, and a revision changes what it names and nothing else.

use super::*;

/// The gain of a clip's `volume` effect at a sequence time, in dB, clip gain apart.
fn level_at(it: &TrackItem, t: Tick) -> f64 {
    it.effect("volume").and_then(|e| e.param("level")).map_or(0.0, |p| p.value_at(it.source_time_at(t)).as_f64().unwrap_or(0.0))
}

#[test]
fn a_plan_becomes_the_cut_it_describes_in_one_undo_step() {
    let mut k = Kit::planned();
    let sequences = |s: &Session| s.project.items.values().filter(|i| i.as_sequence().is_some()).count();
    let before = sequences(&k.s);
    let r = k.ok("editorial.apply", json!({"name": "First cut", "hypothesis": "the silence carries it"}));
    assert_eq!(r["version"], "v1", "{r}");
    assert_eq!(sequences(&k.s), before + 1);
    let (g, b) = (k.garden, k.bike);
    assert_eq!(k.story("v1"), [(g, 0.0, 3.0, 1.0), (b, 3.0, 6.0, 2.0), (b, 6.0, 12.0, 7.0), (b, 12.0, 16.0, 14.0)]);
    // the J-cut: her voice is heard 12 frames before she is seen, and the sound has no hole
    let (a, z) = (k.sound("v1", "garden"), k.sound("v1", "hold"));
    assert_eq!((a.end(), z.start, z.end()), (at(3.0 - 0.48), at(3.0 - 0.48), at(6.0)));
    assert_eq!(z.source_in, at(2.0 - 0.48));
    // the cutaway covers a second of the ride without its sound
    let c = k.picture("v1", "leaves");
    assert_eq!((c.start, c.end(), c.source_in), (at(13.0), at(14.0), at(5.0)));
    assert_eq!(k.clips("v1", "leaves").len(), 1);
    // the music: where it was put, at its level, giving way to the voices, the silence and the laugh
    let m = k.sound("v1", "tune");
    assert_eq!((m.start, m.end(), m.gain_db), (at(3.0), at(16.0), -12.0));
    let bed = level_at(&m, at(6.4));
    for (t, what) in [(7.5, "the silence"), (10.5, "the laugh"), (4.5, "the voice")] {
        assert!(level_at(&m, at(t)) < -6.0, "{what} is not left room: {} dB (elsewhere {bed})", level_at(&m, at(t)));
    }
    // the title, on whole frames, spelled as it was given
    let t = k.picture("v1", "name");
    assert_eq!((t.start, t.end()), (at(0.4), at(2.4)));
    assert!(serde_json::to_string(&t).unwrap().contains("Mùa hè của Minh"));
    // the ending fades, picture and sound
    let q = k.cut("v1");
    let last = k.clips("v1", "ride");
    let fades = q.all_tracks().flat_map(|t| &t.transitions).filter(|t| t.from.is_some_and(|c| last.contains(&c)) && t.to.is_none()).count();
    assert_eq!(fades, 2);
    // one step back, and one forward
    k.ok("edit.undo", json!({}));
    assert_eq!(sequences(&k.s), before);
    assert!(k.ok("editorial.status", json!({}))["plan"].is_object(), "the notebook outlives an undo");
    k.ok("edit.redo", json!({}));
    assert_eq!(k.story("v1").len(), 4);
}

#[test]
fn asked_again_nothing_is_built_twice() {
    let mut k = Kit::built();
    let before = k.s.project.clone();
    let r = k.ok("editorial.apply", json!({}));
    assert_eq!(r["version"], "v1", "{r}");
    assert!(r["note"].as_str().unwrap().contains("already built"), "{r}");
    assert_eq!(*before, *k.s.project);
}

#[test]
fn a_revision_changes_what_it_names_and_leaves_hand_work_alone() {
    let mut k = Kit::built();
    // somebody grades a shot, moves the title and adds a clip of their own over the ride
    let (hold, title) = (k.picture("v1", "hold").id.0, k.picture("v1", "name").id.0);
    k.ok("effects.apply", json!({"clip": hold, "effect": "brightness_contrast"}));
    k.ok(
        "timeline.move",
        json!({"moves": [{"clip": title, "track": k.picture("v1", "name").id.0, "time": 0}]})
            .as_object()
            .map(|_| {
                let track = k.seq().find_item(ClipId(title)).unwrap().0;
                json!({"moves": [{"clip": title, "track": track.0, "time": at(0.8).0}]})
            })
            .unwrap(),
    );
    let own = k.ok("timeline.place", json!({"item": k.garden, "track": "V3", "time": at(12.4).0, "sourceIn": at(8.0).0, "duration": at(1.0).0, "audio": false}))["clips"][0].as_u64().unwrap();
    let first = k.cut("v1").clone();

    let r = k.ok(
        "editorial.revise",
        json!({
            "feedback": "Keep the original laugh, remove the dramatic music and make the ending quieter.",
            "hypothesis": "without music the laugh is the warmest sound in the film",
            "patch": [
                {"op": "remove", "id": "tune"},
                {"op": "change", "id": "ride", "sound": {"keep": true, "gainDb": -6.0}},
            ],
        }),
    );
    assert_eq!((r["version"].as_str(), r["from"].as_str()), (Some("v2"), Some("v1")), "{r}");
    assert_eq!((&r["changed"], &r["removed"], &r["added"]), (&json!(["ride"]), &json!(["tune"]), &json!([])), "{r}");
    assert_eq!(*k.cut("v1"), first, "the version before is untouched");
    // the music is gone, the ending is quieter
    let (v1, v2) = (k.cut("v1"), k.cut("v2"));
    assert!(!v2.all_tracks().flat_map(|t| &t.items).any(|i| i.item == item(k.music)));
    assert_eq!(k.sound("v2", "ride").gain_db, -6.0);
    // everything else is the same clip, hand work included
    for c in v1.all_tracks().flat_map(|t| &t.items).filter(|i| i.item != item(k.music) && i.id != k.sound("v1", "ride").id) {
        assert_eq!(v2.find_item(c.id).map(|x| x.1), Some(c));
    }
    assert!(v2.find_item(ClipId(own)).is_some());
    assert!(v2.find_item(ClipId(hold)).unwrap().1.effect("brightness_contrast").is_some());
    // the person's words are kept with the brief
    let b = k.ok("editorial.brief", json!({}));
    assert!(b.to_string().contains("remove the dramatic music"), "{b}");
}

#[test]
fn a_shorter_shot_takes_everything_after_it_along() {
    let mut k = Kit::built();
    let own = k.ok("timeline.place", json!({"item": k.garden, "track": "V3", "time": at(14.4).0, "sourceIn": at(8.0).0, "duration": at(1.0).0, "audio": false}))["clips"][0].as_u64().unwrap();
    let r = k.ok("editorial.revise", json!({"hypothesis": "gets to the bicycle sooner", "patch": [{"op": "change", "id": "garden", "toSeconds": 3.0}]}));
    assert_eq!(r["changed"], json!(["garden"]), "{r}");
    let (g, b) = (k.garden, k.bike);
    assert_eq!(k.story("v2"), [(g, 0.0, 2.0, 1.0), (b, 2.0, 5.0, 2.0), (b, 5.0, 11.0, 7.0), (b, 11.0, 15.0, 14.0)]);
    for id in ["garden", "hold", "fall", "ride", "leaves", "tune", "name"] {
        assert_eq!(k.clips("v1", id), k.clips("v2", id), "{id} is still the same clip");
    }
    assert_eq!(k.picture("v2", "leaves").start, at(12.0));
    assert_eq!((k.sound("v2", "tune").start, k.sound("v2", "tune").end()), (at(2.0), at(15.0)));
    assert_eq!(k.cut("v2").find_item(ClipId(own)).unwrap().1.start, at(13.4), "a clip added by hand stays over its shot");
    // the J-cut was laid again at the new join
    assert_eq!((k.sound("v2", "garden").end(), k.sound("v2", "hold").start), (at(1.52), at(1.52)));
    // the ending still fades
    assert_eq!(
        k.cut("v2").all_tracks().flat_map(|t| &t.transitions).filter(|t| t.to.is_none()).count(),
        k.cut("v1").all_tracks().flat_map(|t| &t.transitions).filter(|t| t.to.is_none()).count()
    );
}

#[test]
fn a_new_order_a_new_shot_and_a_longer_one_at_once() {
    let mut k = Kit::built();
    k.ok(
        "editorial.revise",
        json!({"hypothesis": "starts in the middle of things", "patch": [
            {"op": "move", "id": "garden", "after": "fall"},
            {"op": "add", "shot": {"id": "porch", "beat": "again", "item": k.garden, "fromSeconds": 9.0, "toSeconds": 11.0, "reason": "an empty garden: they went in"}, "after": "ride"},
            {"op": "change", "id": "ride", "toSeconds": 19.0},
        ]}),
    );
    let (g, b) = (k.garden, k.bike);
    assert_eq!(k.story("v2"), [(b, 0.0, 3.0, 2.0), (b, 3.0, 9.0, 7.0), (g, 9.0, 12.0, 1.0), (b, 12.0, 17.0, 14.0), (g, 17.0, 19.0, 9.0)]);
    assert_eq!(k.picture("v2", "name").start, at(9.4), "the title follows its shot");
    // first now, the shot has nothing to take a split edit from: its sound is with its picture
    assert_eq!(k.sound("v2", "hold").start, at(0.0));
    // only the new last shot fades
    let q = k.cut("v2");
    let fades: Vec<_> = q.video_tracks[0].transitions.iter().filter(|t| t.to.is_none()).map(|t| t.from).collect();
    assert_eq!(fades, [Some(k.picture("v2", "porch").id)]);
}

#[test]
fn hand_edits_and_the_plan_at_odds_are_settled_by_the_person() {
    let mut k = Kit::built();
    let ride = k.sound("v1", "ride").id.0;
    k.ok("clip.audioGain", json!({"clips": [ride], "mode": "set", "db": 3.0}));
    let patch = json!([{"op": "change", "id": "ride", "sound": {"keep": true, "gainDb": -6.0}}]);
    let before = k.s.project.clone();
    let e = k.refused("editorial.revise", json!({"hypothesis": "quieter", "patch": patch}));
    assert!(e.contains("ride (edited by hand)") && e.contains("\"keep\""), "{e}");
    assert_eq!(*before, *k.s.project, "a refused revision leaves no trace");
    let r = k.ok("editorial.revise", json!({"hypothesis": "quieter", "patch": patch, "hands": "keep"}));
    assert_eq!(r["keptAsEditedByHand"], json!(["ride"]), "{r}");
    assert_eq!(k.sound("v2", "ride").gain_db, 3.0);
    k.ok("editorial.revise", json!({"hypothesis": "quieter", "patch": patch, "hands": "replace", "version": "v1"}));
    assert_eq!(k.sound("v3", "ride").gain_db, -6.0);
}

#[test]
fn a_shot_deleted_by_hand_stays_deleted() {
    let mut k = Kit::built();
    let ids: Vec<u64> = k.clips("v1", "leaves").iter().map(|c| c.0).collect();
    k.ok("edit.clear", json!({"clips": ids}));
    k.ok("editorial.revise", json!({"hypothesis": "quieter", "patch": [{"op": "change", "id": "ride", "sound": {"keep": true, "gainDb": -6.0}}]}));
    let v = k.version("v2");
    assert!(v.built["leaves"].iter().all(|b| k.cut("v2").find_item(b.clip).is_none()));
}

#[test]
fn a_step_that_fails_leaves_everything_as_it_was() {
    let mut k = Kit::built();
    let before = k.s.project.clone();
    let e = k.refused(
        "editorial.revise",
        json!({"hypothesis": "warmer", "patch": [
            {"op": "remove", "id": "tune"},
            {"op": "change", "id": "ride", "treatments": [{"command": "effects.apply", "params": {"clip": "$clip", "effect": "no-such-effect"}, "reason": "warmth"}]},
        ]}),
    );
    assert!(e.contains("editorial.revise") && e.contains("no-such-effect"), "{e}");
    assert_eq!(*before, *k.s.project);
    assert_eq!(k.ok("editorial.status", json!({}))["versions"].as_array().map(Vec::len), Some(1));
    // and the way on is open
    k.ok("editorial.revise", json!({"hypothesis": "plainer", "patch": [{"op": "remove", "id": "tune"}]}));
}

#[test]
fn a_dry_run_builds_and_takes_back() {
    let mut k = Kit::planned();
    k.s.saved_revision = k.s.revision;
    let before = k.s.project.clone();
    let r = k.ok("editorial.validate", json!({"dryRun": true}));
    assert!(r["dryRun"]["steps"].as_array().is_some_and(|a| a.len() > 5), "{r}");
    assert_eq!(*before, *k.s.project);
    assert!(!k.s.is_dirty());
}

#[test]
fn speed_and_treatments_and_another_size() {
    let mut k = Kit::planned();
    let r = k.ok(
        "editorial.plan",
        json!({"set": {
            "premise": "time stretches", "frame": {"width": 36, "height": 64},
            "shots": [
                {"id": "a", "item": k.bike, "fromSeconds": 0.0, "toSeconds": 7.0, "reason": "before"},
                {"id": "f", "item": k.bike, "fromSeconds": 7.0, "toSeconds": 13.0, "reason": "whole"},
                {"id": "slow", "item": k.garden, "fromSeconds": 3.0, "toSeconds": 5.0, "speed": 0.5, "sound": "mute", "reason": "the hand on the saddle becomes visible",
                 "cut": {"kind": "dissolve", "frames": 10, "reason": "time passes"},
                 "treatments": [{"command": "clip.fillFrame", "params": {"clips": ["$clip"]}, "reason": "close"}]},
            ],
        }}),
    );
    assert_eq!(r["ok"], true, "{r}");
    k.ok("editorial.apply", json!({}));
    let q = k.cut("v1");
    assert_eq!((q.settings.width, q.settings.height, q.settings.frame_rate), (36, 64, RATE));
    let it = k.picture("v1", "slow");
    assert_eq!((it.start, it.end(), it.speed), (at(13.0), at(17.0), 0.5));
    assert_eq!(k.clips("v1", "slow").len(), 1, "muted: no sound at all");
    assert_eq!(q.video_tracks[0].transitions.len(), 1);
    // a new shot before it moves it, still slow
    k.ok("editorial.revise", json!({"hypothesis": "sooner", "patch": [{"op": "change", "id": "a", "fromSeconds": 3.0}]}));
    let it = k.picture("v2", "slow");
    assert_eq!((it.start, it.end(), it.speed), (at(10.0), at(14.0), 0.5));
}

#[test]
fn captions_stay_with_the_words_they_belong_to() {
    let mut k = Kit::built();
    for (t, text) in [(3.2, "Giữ chặt nhé"), (13.0, "Lần nữa!")] {
        k.ok("captions.add", json!({"time": at(t).0, "durationSeconds": 1.0, "text": text}));
    }
    k.ok("editorial.revise", json!({"hypothesis": "sooner", "patch": [{"op": "change", "id": "garden", "toSeconds": 3.0}]}));
    let c: Vec<_> = k.cut("v2").caption_tracks[0].captions.iter().map(|c| (c.start, c.text.clone())).collect();
    assert_eq!(c, [(at(2.2), "Giữ chặt nhé".to_string()), (at(12.0), "Lần nữa!".to_string())]);
}
