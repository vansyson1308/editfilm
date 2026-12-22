//! The notebook: what is written down, what it is held to, and that it survives.

use super::*;

fn next_command(r: &Value) -> &str {
    r["next"][0]["command"].as_str().unwrap_or_default()
}

fn codes(r: &Value, k: &str) -> Vec<String> {
    r[k].as_array().unwrap().iter().map(|e| e["code"].as_str().unwrap().to_string()).collect()
}

#[test]
fn an_agent_is_led_from_the_request_to_the_film() {
    let mut k = Kit::new();
    let r = k.ok("editorial.status", json!({}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("start"), "editorial.begin"));
    let r = k.ok("editorial.begin", json!({"request": "a little film for grandma", "inferred": {"audience": "family"}}));
    assert_eq!(r["stage"], "understand", "{r}");
    let r = k.ok(
        "editorial.annotate",
        json!({"observations": [{"item": k.bike, "fromSeconds": 8.0, "toSeconds": 10.4, "text": "the child lies on the path and says nothing", "basis": "frames"}]}),
    );
    assert_eq!(r["stage"], "select", "{r}");
    assert!(r["warnings"].to_string().contains("laid out"), "frames nobody laid out: {r}");
    let r =
        k.ok("editorial.moments", json!({"add": [{"title": "the silence", "item": k.bike, "fromSeconds": 8.0, "toSeconds": 10.4, "standing": "essential"}]}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("plan"), "editorial.plan"), "{r}");
    let plan = k.first_plan();
    let r = k.ok("editorial.plan", json!({"set": plan}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("assemble"), "editorial.validate"), "{r}");
    let r = k.ok("editorial.apply", json!({}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("critique"), "editorial.review"), "{r}");
    let r = k.ok("editorial.review", json!({"findings": [{"seat": "editor", "severity": "important", "text": "the ride goes on after it is over", "basis": "reasoned", "decisions": ["ride"]}]}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("revise"), "editorial.revise"), "{r}");
    let finding = r["added"][0].clone();
    let r = k.ok(
        "editorial.revise",
        json!({"hypothesis": "it ends while we still want more", "settles": [finding], "patch": [{"op": "change", "id": "ride", "toSeconds": 17.0}]}),
    );
    assert_eq!(r["stage"], "critique", "{r}");
    let r = k.ok("editorial.review", json!({"strengths": ["the silence after the fall"]}));
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("verify"), "editorial.finish"), "{r}");
    let r = k.ok("editorial.finish", json!({}));
    assert_eq!(r["ready"], true, "{r}");
    assert!(r["notChecked"].to_string().contains("nobody listened"), "{r}");
    assert!(r["summary"]["music"].to_string().contains("afternoon"), "{r}");
}

#[test]
fn a_project_reopened_by_somebody_else_goes_on_where_it_was() {
    let mut k = Kit::built();
    let path = tmp_dir("editorial-resume").join("film.fcproj");
    k.ok("file.saveAs", json!({"path": path.to_string_lossy()}));
    let mut other = Session::default();
    other.packs.set_dir(&tmp_dir("editorial-other"));
    other.execute("file.open", json!({"path": path.to_string_lossy()})).unwrap();
    let r = other.execute("editorial.status", json!({})).unwrap();
    assert_eq!((r["stage"].as_str(), r["current"].as_str()), (Some("critique"), Some("v1")), "{r}");
    assert!(r["brief"].to_string().contains("Keep it real"));
    // the last step asked for again, in case it had not gone through
    let sequences = |s: &Session| s.project.items.values().filter(|i| i.as_sequence().is_some()).count();
    let before = sequences(&other);
    let r = other.execute("editorial.apply", json!({})).unwrap();
    assert_eq!((r["version"].as_str(), sequences(&other)), (Some("v1"), before), "{r}");
    let r = other.execute("editorial.revise", json!({"hypothesis": "plainer", "patch": [{"op": "remove", "id": "tune"}]})).unwrap();
    assert_eq!((r["kept"].as_u64(), &r["changed"]), (Some(6), &json!([])), "{r}");
}

#[test]
fn a_version_that_was_undone_is_not_the_current_one() {
    let mut k = Kit::built();
    k.ok("editorial.revise", json!({"hypothesis": "plainer", "patch": [{"op": "remove", "id": "tune"}]}));
    k.ok("edit.undo", json!({}));
    let r = k.ok("editorial.status", json!({}));
    assert_eq!(r["current"], "v1", "{r}");
    assert_eq!(k.s.state.active_sequence, Some(k.version("v1").sequence), "the cut that is there is the one that is shown");
    assert!(r["versions"][1]["undone"].as_bool().unwrap_or(false), "{r}");
}

#[test]
fn notes_are_held_to_how_they_are_known() {
    let mut k = Kit::new();
    k.ok("editorial.begin", json!({"request": "x"}));
    let note = |claim: &str, basis: &str| json!({"observations": [{"item": 1, "fromSeconds": 1.0, "toSeconds": 2.0, "text": "a laugh", "claim": claim, "basis": basis}]});
    let of = |mut v: Value, id: u64| {
        v["observations"][0]["item"] = json!(id);
        v
    };
    let e = k.refused("editorial.annotate", of(note("fact", "reasoned"), k.bike));
    assert!(e.contains("fact"), "{e}");
    k.ok("editorial.annotate", of(note("fact", "measured"), k.bike));
    let r = k.ok("editorial.annotate", of(note("interpretation", "listened"), k.bike));
    assert!(r["added"].as_array().is_some_and(|a| a.len() == 1), "{r}");
    let e =
        k.refused("editorial.annotate", json!({"observations": [{"item": k.garden, "fromSeconds": 11.0, "toSeconds": 40.0, "text": "x", "basis": "frames"}]}));
    assert!(e.contains("12"), "{e}");
}

#[test]
fn notes_about_footage_that_changed_are_out_of_date_and_others_are_not() {
    let dir = tmp_dir("editorial-stale");
    let mut k = Kit::new();
    let copy = dir.join("clip.wav");
    std::fs::copy(&media().music, &copy).unwrap();
    let id = import(&mut k.s, &copy);
    k.ok("editorial.begin", json!({"request": "x"}));
    for i in [id, k.bike] {
        k.ok("editorial.annotate", json!({"observations": [{"item": i, "fromSeconds": 1.0, "toSeconds": 2.0, "text": "a tone", "basis": "listened"}]}));
    }
    assert_eq!(k.ok("editorial.status", json!({}))["evidence"]["outOfDate"], 0);
    wav(&copy, &vec![0.0f32; (31.0 * SR) as usize]);
    let r = k.ok("editorial.status", json!({}));
    assert_eq!((&r["evidence"]["observations"], &r["evidence"]["outOfDate"]), (&json!(2), &json!(1)), "{r}");
}

#[test]
fn what_is_protected_cannot_be_planned_away() {
    let mut k = Kit::planned();
    let (bike, garden, music) = (k.bike, k.garden, k.music);
    let cases = [
        (json!([{"op": "remove", "id": "fall"}]), "is not in the plan"),
        (json!([{"op": "change", "id": "fall", "toSeconds": 9.0}]), "only shown in part"),
        (json!([{"op": "change", "id": "fall", "speed": 0.5}]), "own speed"),
        (json!([{"op": "change", "id": "fall", "sound": "mute"}]), "must be heard"),
        (json!([{"op": "change", "id": "tune", "duck": false}]), "plays over the sound"),
        (
            json!([{"op": "add", "cutaway": {"id": "c", "item": garden, "fromSeconds": 0.0, "toSeconds": 1.0, "at": {"shot": "fall", "offsetSeconds": 1.0}, "reason": "r"}}]),
            "covers the picture",
        ),
        (
            json!([{"op": "add", "cue": {"id": "boom", "role": "effect", "item": music, "from": {"shot": "fall", "offsetSeconds": 2.0}, "to": {"shot": "fall", "offsetSeconds": 3.0}, "reason": "r"}}]),
            "plays over the sound",
        ),
    ];
    for (patch, why) in cases {
        let plan = k.first_plan();
        k.ok("editorial.plan", json!({"set": plan}));
        let r = k.ok("editorial.plan", json!({"patch": patch}));
        assert_eq!(r["ok"], false, "{patch}: {r}");
        assert!(r["errors"].to_string().contains(why), "{patch}: {r}");
        let e = k.refused("editorial.apply", json!({}));
        assert!(e.contains(why), "{e}");
    }
    let id = k.ok("editorial.moments", json!({"query": "laugh"}))["moments"][0]["id"].clone();
    let e = k.refused("editorial.moments", json!({"remove": [id]}));
    assert!(e.contains("protect"), "{e}");
    let _ = bike;
}

#[test]
fn a_stated_rule_refuses_and_a_supposed_one_warns() {
    let mut k = Kit::planned();
    k.ok("editorial.brief", json!({"rules": {"music": "none", "titles": "no", "maxSeconds": 10}, "inferredRules": {"order": "chronological"}}));
    let r = k.ok("editorial.plan", json!({"patch": [{"op": "move", "id": "ride", "first": true}]}));
    let errors = r["errors"].to_string();
    assert!(errors.contains("no music") && errors.contains("no titles") && errors.contains("at most 10"), "{r}");
    assert!(!errors.contains("chronological") && r["warnings"].to_string().contains("chronological"), "{r}");
}

#[test]
fn claims_need_evidence_and_an_interpretation_is_none() {
    let mut k = Kit::planned();
    let o = k.ok("editorial.annotate", json!({"observations": [{"item": k.bike, "fromSeconds": 8.0, "toSeconds": 10.0, "text": "seems hurt", "claim": "interpretation", "basis": "reasoned"}]}))["added"][0].clone();
    let mut plan = k.first_plan();
    plan["beats"][1]["claim"] = json!("the child was badly hurt");
    plan["beats"][1]["evidence"] = json!([o]);
    let r = k.ok("editorial.plan", json!({"set": plan}));
    assert!(codes(&r, "warnings").contains(&"claim".to_string()), "{r}");
    plan["beats"][1]["evidence"] = json!(["o999"]);
    let r = k.ok("editorial.plan", json!({"set": plan}));
    assert!(codes(&r, "errors").contains(&"evidence".to_string()), "{r}");
}

#[test]
fn a_review_says_what_it_rests_on_and_what_blocks_the_end() {
    let mut k = Kit::built();
    let r = k.ok("editorial.review", json!({}));
    assert_eq!(r["seats"].as_array().map(|a| a.len() >= 5), Some(true), "{r}");
    assert_eq!(r["measured"]["figures"]["seconds"], 16.0, "{r}");
    assert_eq!(r["measured"]["figures"]["splitEdits"], 1);
    assert!(r["measured"]["protected"].as_array().unwrap().iter().all(|m| m["ok"] == true), "{r}");
    assert!(r["measured"]["mix"]["roles"].is_object(), "{r}");
    assert!(r["coverage"]["note"].to_string().contains("nobody has looked"), "{r}");
    let e = k.refused("editorial.review", json!({"findings": [{"seat": "sound", "text": "too loud"}]}));
    assert!(e.contains("basis"), "{e}");
    let r = k.ok(
        "editorial.review",
        json!({"findings": [{"seat": "sound", "severity": "blocking", "text": "the music starts on the word", "basis": "listened", "decisions": ["tune"]}]}),
    );
    assert!(r["warnings"].to_string().contains("your word"), "{r}");
    let id = r["added"][0].clone();
    let r = k.ok("editorial.finish", json!({}));
    assert_eq!(r["ready"], false, "{r}");
    assert!(r["stands"].to_string().contains("starts on the word") && r.get("export").is_none(), "{r}");
    k.ok("editorial.review", json!({"settle": [{"id": id, "how": "it was the wind"}]}));
    assert_eq!(k.ok("editorial.finish", json!({}))["ready"], true);
    // cutting a protected moment by hand shows at the end, whatever the plan says
    let c = k.picture("v1", "fall").id.0;
    k.ok("timeline.trim", json!({"clip": c, "edge": "out", "mode": "regular", "delta": -at(1.0).0}));
    let r = k.ok("editorial.finish", json!({}));
    assert!(r["ready"] == false && r["stands"].to_string().contains("The laugh"), "{r}");
}

#[test]
fn frames_laid_out_count_as_looked_at_until_the_cut_changes() {
    let mut k = Kit::built();
    let png = tmp_dir("editorial-board").join("b.png");
    k.ok("story.board", json!({"path": png.to_string_lossy()}));
    let seen = |k: &mut Kit| k.ok("editorial.review", json!({"sound": false}))["coverage"]["framesOfThisCut"].as_u64().unwrap();
    assert!(seen(&mut k) >= 4);
    let c = k.picture("v1", "ride").id.0;
    k.ok("timeline.trim", json!({"clip": c, "edge": "out", "mode": "regular", "delta": -at(1.0).0}));
    assert_eq!(seen(&mut k), 0);
}

#[test]
fn an_agent_on_its_own_stops_and_a_person_opens_a_new_round() {
    let mut k = Kit::built();
    k.ok("editorial.brief", json!({"maxCycles": 2}));
    for to in [17.5, 17.0] {
        k.ok("editorial.revise", json!({"hypothesis": "tighter", "patch": [{"op": "change", "id": "ride", "toSeconds": to}]}));
    }
    let again = json!({"hypothesis": "tighter", "patch": [{"op": "change", "id": "ride", "toSeconds": 16.5}]});
    let e = k.refused("editorial.revise", again.clone());
    assert!(e.contains("used up") && e.contains("strongest"), "{e}");
    let mut asked = again;
    asked["feedback"] = json!("still a bit long at the end");
    k.ok("editorial.revise", asked);
}

#[test]
fn the_strongest_version_wins_even_if_it_is_not_the_last() {
    let mut k = Kit::built();
    k.ok("editorial.revise", json!({"hypothesis": "plainer", "patch": [{"op": "remove", "id": "tune"}]}));
    let r = k.ok("editorial.compare", json!({}));
    assert_eq!((&r["a"]["version"], &r["b"]["version"]), (&json!("v1"), &json!("v2")), "{r}");
    assert_eq!(r["decisions"]["onlyInA"][0]["id"], "tune", "{r}");
    assert_eq!((r["decisions"]["changed"].as_array().map(Vec::len), r["sharedFootage"].as_f64()), (Some(0), Some(1.0)), "{r}");
    assert!(r["a"]["figures"]["musicShare"].as_f64() > Some(0.7) && r["b"]["figures"]["musicShare"].as_f64() == Some(0.0), "{r}");
    let r = k.ok("editorial.compare", json!({"choose": "v1", "why": "the tune was carrying it after all"}));
    assert_eq!(r["chosen"], "v1");
    assert_eq!(k.s.state.active_sequence, Some(k.version("v1").sequence));
    assert_eq!(k.ok("editorial.status", json!({}))["current"], "v1");
    // work goes on from there
    let r = k.ok("editorial.apply", json!({}));
    assert_eq!(r["version"], "v1", "nothing new to build: {r}");
    let r = k.ok("editorial.revise", json!({"hypothesis": "shorter", "patch": [{"op": "change", "id": "ride", "toSeconds": 17.0}]}));
    assert_eq!((&r["from"], k.cut("v3").audio_tracks.iter().flat_map(|t| &t.items).any(|i| i.item == item(k.music))), (&json!("v1"), true), "{r}");
}
