//! The twelve situations this layer was made for, as far as they can be checked by a machine. The
//! agent's part (what was seen, what matters) is written in; whether the films are good is not
//! something these tests know.

use super::*;

impl Kit {
    fn begin(request: &str, extra: Value) -> Kit {
        let mut k = Kit::new();
        let mut p = json!({"request": request});
        if let (Some(a), Some(b)) = (p.as_object_mut(), extra.as_object()) {
            a.extend(b.clone());
        }
        k.ok("editorial.begin", p);
        k
    }

    fn film(&mut self, plan: Value) -> Value {
        let r = self.ok("editorial.plan", json!({"set": plan}));
        assert_eq!(r["ok"], true, "{r}");
        self.ok("editorial.apply", json!({"fresh": true}))
    }
}

/// 01 and 08: the same footage for two intentions is two films.
#[test]
fn the_same_footage_with_another_intention_is_another_film() {
    let mut k = Kit::begin("Something quiet for his grandparents", json!({"genres": ["family"], "rules": {"music": "none"}}));
    let (b, g, m) = (k.bike, k.garden, k.music);
    k.film(json!({
        "premise": "nobody helps, and nobody needs to", "structure": "one unbroken situation",
        "shots": [
            {"id": "wait", "item": g, "fromSeconds": 0.0, "toSeconds": 5.0, "reason": "the evening before anything happens"},
            {"id": "fall", "item": b, "fromSeconds": 5.0, "toSeconds": 13.0, "reason": "the ride, the fall, the silence and the laugh in one breath"},
        ],
    }));
    k.ok("editorial.brief", json!({"clear": ["music"], "direction": "and a short one for his friends"}));
    k.film(json!({
        "premise": "watch this", "structure": "the fall first, then how it came to it",
        "shots": [
            {"id": "crash", "item": b, "fromSeconds": 7.6, "toSeconds": 8.4, "reason": "a question in under a second"},
            {"id": "before", "item": b, "fromSeconds": 2.0, "toSeconds": 3.6, "reason": "famous last words"},
            {"id": "again", "item": b, "fromSeconds": 15.0, "toSeconds": 17.0, "reason": "and up again"},
            {"id": "laugh", "item": b, "fromSeconds": 10.5, "toSeconds": 12.5, "reason": "he thought it was funny too"},
        ],
        "cues": [{"id": "beat", "role": "music", "item": m, "from": {"shot": "before"}, "to": {"shot": "again", "edge": "end"}, "reason": "drives, and stops for the laugh"}],
    }));
    let r = k.ok("editorial.compare", json!({"a": "v1", "b": "v2"}));
    assert!(r.get("warning").is_none(), "{r}");
    assert!(r["sharedFootage"].as_f64().unwrap() < 0.4, "{r}");
    let (x, y) = (&r["a"]["figures"], &r["b"]["figures"]);
    assert!(x["averageShotSeconds"].as_f64() > Some(3.0 * y["averageShotSeconds"].as_f64().unwrap()), "{r}");
    assert!(x["musicShare"] == 0.0 && y["musicShare"].as_f64() > Some(0.3), "{r}");
    // and the same film twice is called that
    let plan = k.version("v2").plan.clone();
    k.ok("editorial.plan", json!({"patch": [{"op": "change", "id": "laugh", "reason": "said otherwise"}]}));
    k.ok("editorial.apply", json!({"fresh": true}));
    let r = k.ok("editorial.compare", json!({"a": "v2", "b": "v3"}));
    assert!(r["warning"].as_str().is_some_and(|w| w.contains("nearly the same film")), "{r}");
    assert_eq!(plan.shots.len(), 4);
}

/// 02, 05: a silence with a meaning is kept to the frame while a dead one goes.
#[test]
fn a_pause_that_means_something_stays_and_a_dead_one_goes() {
    let mut k = Kit::begin("Cut the dead air out of this interview", json!({"genres": ["interview"], "rules": {"music": "none"}}));
    let b = k.bike;
    k.ok("editorial.moments", json!({"add": [
        {"title": "hesitates before answering", "item": b, "fromSeconds": 7.8, "toSeconds": 10.6, "standing": "essential", "protect": {"picture": true, "sound": true, "reason": "the hesitation is the answer"}},
        {"title": "nothing happens", "item": b, "fromSeconds": 13.0, "toSeconds": 15.0, "standing": "rejected"},
    ]}));
    let shots = |second: Value| json!({"premise": "it was not easy to say", "shots": [{"id": "q", "item": b, "fromSeconds": 2.0, "toSeconds": 5.0, "reason": "the question"}, second, {"id": "end", "item": b, "fromSeconds": 15.0, "toSeconds": 18.0, "reason": "what followed"}]});
    let tight = shots(json!({"id": "a", "item": b, "fromSeconds": 10.5, "toSeconds": 13.0, "reason": "the answer, without the pause"}));
    let r = k.ok("editorial.plan", json!({"set": tight}));
    assert!(r["ok"] == false && r["errors"].to_string().contains("the hesitation is the answer"), "{r}");
    k.film(shots(json!({"id": "a", "item": b, "fromSeconds": 7.8, "toSeconds": 13.0, "reason": "the pause, and then the answer"})));
    let story = k.story("v1");
    assert_eq!(story, [(b, 0.0, 3.0, 2.0), (b, 3.0, 8.2, 7.8), (b, 8.2, 11.2, 15.0)]);
}

/// 03: technically poor and essential all the same.
#[test]
fn a_flawed_shot_that_matters_beats_a_clean_one_that_does_not() {
    let mut k = Kit::begin("Grandma's birthday", json!({}));
    let r = k.ok("editorial.moments", json!({"add": [
        {"title": "she hears the song", "item": k.bike, "fromSeconds": 10.5, "toSeconds": 13.0, "standing": "essential", "flaws": ["soft", "shaky"], "group": "song", "meaning": "the only time she laughs"},
        {"title": "the cake, sharp and well lit", "item": k.garden, "fromSeconds": 1.0, "toSeconds": 4.0, "standing": "optional", "group": "song"},
    ]}));
    let ids: Vec<Value> = r["added"].as_array().unwrap().clone();
    let r = k.ok("editorial.moments", json!({"compare": ids}));
    let text = r.to_string();
    assert!(text.contains("soft") && text.contains("only time she laughs"), "{r}");
    // flaws are facts, and do not lower its standing or stop it from being used
    k.film(json!({"premise": "she heard it", "shots": [{"id": "song", "moment": ids[0], "reason": "her face"}]}));
    assert_eq!(k.story("v1"), [(k.bike, 0.0, 2.48, 10.5)]);
}

/// 04: a journey in the order it was made, with the sounds of the places, one leading to the next.
#[test]
fn a_journey_keeps_its_order_and_its_places_sound() {
    let mut k = Kit::begin("Our two days by the river, in order", json!({"genres": ["travel"], "rules": {"order": "chronological", "originalSound": "keep"}}));
    let (b, g) = (k.bike, k.garden);
    let film = |shots: Value| json!({"premise": "we went slower every day", "shots": shots});
    let r = k.ok(
        "editorial.plan",
        json!({"set": film(json!([
            {"id": "late", "item": b, "fromSeconds": 14.0, "toSeconds": 18.0, "reason": "the best light first"},
            {"id": "early", "item": b, "fromSeconds": 2.0, "toSeconds": 5.0, "sound": "mute", "reason": "a cutaway"},
        ]))}),
    );
    assert!(r["ok"] == false && r["errors"].to_string().contains("chronological") && r["errors"].to_string().contains("original sound"), "{r}");
    k.film(film(json!([
        {"id": "road", "item": b, "fromSeconds": 2.0, "toSeconds": 7.0, "reason": "leaving, everybody talks"},
        {"id": "river", "item": g, "fromSeconds": 3.0, "toSeconds": 10.0, "reason": "long enough to arrive",
         "cut": {"kind": "J", "frames": 25, "reason": "the river is heard before it is seen"}},
        {"id": "back", "item": b, "fromSeconds": 14.0, "toSeconds": 18.0, "reason": "the second day",
         "cut": {"kind": "L", "frames": 25, "reason": "the river goes along for a second"}},
    ])));
    assert_eq!(k.story("v1"), [(b, 0.0, 5.0, 2.0), (g, 5.0, 12.0, 3.0), (b, 12.0, 16.0, 14.0)]);
    let (road, river, back) = (k.sound("v1", "road"), k.sound("v1", "river"), k.sound("v1", "back"));
    assert_eq!((road.end(), river.start, river.end(), back.start), (at(4.0), at(4.0), at(13.0), at(13.0)));
}

/// Another take of the same moment, by its name alone.
#[test]
fn a_shot_can_be_given_another_take() {
    let mut k = Kit::begin("x", json!({}));
    let r = k.ok(
        "editorial.moments",
        json!({"add": [
            {"title": "take one", "item": k.bike, "fromSeconds": 2.0, "toSeconds": 5.0, "standing": "essential", "group": "a"},
            {"title": "take two", "item": k.garden, "fromSeconds": 1.0, "toSeconds": 5.0, "standing": "alternative", "group": "a"},
        ]}),
    );
    let ids: Vec<Value> = r["added"].as_array().unwrap().clone();
    k.film(json!({"premise": "p", "shots": [{"id": "a", "moment": ids[0], "reason": "clean"}, {"id": "b", "item": k.bike, "fromSeconds": 15.0, "toSeconds": 17.0, "reason": "then"}]}));
    k.ok("editorial.revise", json!({"hypothesis": "truer", "patch": [{"op": "change", "id": "a", "moment": ids[1], "reason": "less clean, and it is him"}]}));
    assert_eq!(k.story("v2"), [(k.garden, 0.0, 4.0, 1.0), (k.bike, 4.0, 6.0, 15.0)]);
}

/// 06: the loudest peak is not the moment that decided the match.
#[test]
fn what_matters_is_the_agents_call_not_the_loudest_peak() {
    let mut k = Kit::begin("The point that won it", json!({"genres": ["sports"]}));
    k.ok("editorial.moments", json!({"add": [
        {"title": "the loud one", "item": k.bike, "fromSeconds": 7.5, "toSeconds": 8.5, "standing": "rejected", "meaning": "a ball against the fence"},
        {"title": "match point", "item": k.garden, "fromSeconds": 4.0, "toSeconds": 7.0, "standing": "essential", "protect": true, "meaning": "quiet, and it decided everything"},
    ]}));
    let r = k.ok(
        "editorial.plan",
        json!({"set": {"premise": "the quiet point", "shots": [{"id": "loud", "item": k.bike, "fromSeconds": 7.5, "toSeconds": 8.5, "reason": "loud"}]}}),
    );
    assert!(r["ok"] == false && r["errors"].to_string().contains("match point") && r["warnings"].to_string().contains("rejected"), "{r}");
    k.film(json!({"premise": "the quiet point", "shots": [{"id": "point", "item": k.garden, "fromSeconds": 3.0, "toSeconds": 7.5, "reason": "it is over before anyone cheers"}]}));
    assert_eq!(k.ok("editorial.review", json!({"sound": false}))["measured"]["protected"][0]["ok"], true);
}

/// 07: a product film explains; its titles have to be readable.
#[test]
fn a_title_too_short_to_read_is_named() {
    let mut k = Kit::begin("Show how it folds", json!({"genres": ["product-demo"], "rules": {"targetSeconds": 6}}));
    let plan = |seconds: f64| {
        json!({"premise": "it folds in one move", "shots": [{"id": "fold", "item": k.garden, "fromSeconds": 3.0, "toSeconds": 9.0, "reason": "the move, whole"}],
        "titles": [{"id": "t", "text": "Gấp gọn trong một động tác, không cần dụng cụ", "at": {"shot": "fold"}, "seconds": seconds, "reason": "says what the hand does"}]})
    };
    let (short, long) = (plan(1.0), plan(4.0));
    let r = k.ok("editorial.plan", json!({"set": short}));
    assert!(r["warnings"].to_string().contains("to read"), "{r}");
    let r = k.ok("editorial.plan", json!({"set": long}));
    assert!(!r["warnings"].to_string().contains("to read"), "{r}");
}

/// 10: what Filmagic or the agent cannot do is said, not made up.
#[test]
fn what_cannot_be_done_or_known_is_said() {
    let mut k = Kit::built();
    let r = k.ok("editorial.review", json!({}));
    assert!(r["coverage"]["note"].to_string().contains("nobody has looked"), "{r}");
    k.ok("editorial.review", json!({"strengths": ["one clear event"]}));
    let r = k.ok("editorial.finish", json!({}));
    let not = r["notChecked"].to_string();
    assert!(not.contains("not watched in motion") && not.contains("nobody listened"), "{r}");
    // a missing pack is refused by name, a missing licence is not covered up
    let r = k.ok("editorial.plan", json!({"patch": [{"op": "change", "id": "tune", "asset": "no-pack/no-song"}]}));
    assert!(r["ok"] == false && r["errors"].to_string().contains("no-pack/no-song"), "{r}");
    let plan = {
        let mut p = k.first_plan();
        p["cues"][0]["licence"] = json!(null);
        p
    };
    let r = k.ok("editorial.plan", json!({"set": plan}));
    assert!(r["ok"] == true && r["warnings"].to_string().contains("right to use"), "{r}");
    k.ok("editorial.apply", json!({}));
    let r = k.ok("editorial.finish", json!({"anyway": true}));
    assert!(r["rights"].to_string().contains("do not say it may be published"), "{r}");
}

/// 09 and 11: directions in the person's own words, in Vietnamese and English.
#[test]
fn directions_in_plain_words_become_rules_and_never_loosen_what_was_said() {
    let mut k = Kit::begin("Dựng giúp mình video gia đình đi xe đạp. Đừng làm màu quá, giữ cảm giác đời thường.", json!({"brief": {"language": "Vietnamese"}}));
    let b = k.ok("editorial.brief", json!({}))["brief"].clone();
    assert_eq!(b["rules"]["effects"]["value"], "restrained", "{b}");
    assert_eq!(b["rules"]["effects"]["origin"], "stated", "{b}");
    // no English over Vietnamese pictures without being asked
    let g = k.garden;
    let title = |t: &str| {
        json!({"premise": "p", "shots": [{"id": "a", "item": g, "fromSeconds": 0.0, "toSeconds": 6.0, "reason": "r"}],
        "titles": [{"id": "t", "text": t, "at": {"shot": "a"}, "seconds": 5.0, "reason": "r"}]})
    };
    let r = k.ok("editorial.plan", json!({"set": title("When the bike wins")}));
    assert!(r["warnings"].to_string().contains("Vietnamese"), "{r}");
    let r = k.ok("editorial.plan", json!({"set": title("Lần đầu không ai giữ")}));
    assert!(!r["warnings"].to_string().contains("Vietnamese"), "{r}");
    // ruled out, then "less cheesy": still ruled out
    k.ok("editorial.brief", json!({"direction": "Bỏ nhạc đi."}));
    let r = k.ok("editorial.brief", json!({"direction": "Less cheesy."}));
    assert_eq!(r["brief"]["rules"]["music"]["value"], "none", "{r}");
    let r = k.ok("editorial.brief", json!({"direction": "Don't make my family video look like a TikTok."}));
    assert!(!r["brief"]["genres"].to_string().contains("short"), "{r}");
    let r = k.ok("editorial.brief", json!({"direction": "Keep the original sound."}));
    assert_eq!(r["brief"]["rules"]["originalSound"]["value"], "keep", "{r}");
}

/// 11: the words of a revision, and which decisions they are about.
#[test]
fn feedback_names_the_decisions_it_touches_and_the_ones_to_leave() {
    let mut k = Kit::built();
    let r = k.ok("editorial.brief", json!({"direction": "Keep the original laugh, remove the dramatic music and make the ending quieter."}));
    let touches = r["touches"].to_string();
    assert!(touches.contains("tune") && touches.contains("ride"), "{r}");
    assert!(r["leaveAlone"].to_string().contains("garden"), "{r}");
    assert!(r["brief"]["directions"][0]["version"] == "v1", "{r}");
}
