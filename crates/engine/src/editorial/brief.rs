//! `editorial.begin` and `editorial.brief`: what was asked for, in the person's words and in terms
//! a plan can be checked against.
//!
//! What the person said (*stated*) and what the agent supposes (*inferred*) stay apart: a plan
//! that breaks a stated rule is refused, one that strays from an inferred rule only warns, and an
//! inference never replaces something stated.

use std::collections::BTreeMap;

use filmagic_project::editorial::{Brief, Direction, Editorial, Field, Origin, Plan, Role, Rule, Version};
use serde_json::{Map, Value, json};

use super::{Step, advise, direction, genres, guided, need_book, need_text, only, short, spec, suggest, text_p, texts_p};
use crate::commands::{CommandSpec, bad};
use crate::{Result, Session};

/// What a brief may say, and what each is.
pub(super) const FIELDS: &[(&str, &str)] = &[
    ("purpose", "why the film is made"),
    ("audience", "who it is for"),
    ("platform", "where it will be watched"),
    ("duration", "how long, in words"),
    ("aspect", "frame shape"),
    ("emotion", "what the viewer should feel"),
    ("perspective", "whose film it is; who tells it"),
    ("energy", "calm, lively…"),
    ("authenticity", "raw and true to life, or polished"),
    ("humor", "what kind, if any"),
    ("intimacy", "how close to the people"),
    ("style", "how it looks"),
    ("music", "wishes about music, in words"),
    ("people", "who matters, by the names the person gave"),
    ("events", "what happened"),
    ("required", "what must be in it"),
    ("forbidden", "what must not"),
    ("freedom", "how much the editor may decide"),
    ("references", "films or edits it should learn from"),
    ("language", "language of the footage and of any words added"),
    ("culture", "customs and context the edit must respect"),
    ("accessibility", "captions, flashes, loudness"),
    ("publishing", "public or private; rights"),
];

/// The rules a plan is checked against and the values each takes (none listed: seconds).
pub(super) const RULES: &[(&str, &[&str])] = &[
    ("music", &["none", "restrained", "allowed", "featured"]),
    ("originalSound", &["keep", "mix", "free"]),
    ("effects", &["none", "restrained", "free"]),
    ("slowMotion", &["no", "allowed"]),
    ("order", &["chronological", "free"]),
    ("memes", &["no", "allowed"]),
    ("captions", &["no", "allowed"]),
    ("titles", &["no", "restrained", "allowed"]),
    ("pace", &["calm", "natural", "energetic"]),
    ("maxSeconds", &[]),
    ("targetSeconds", &[]),
];

const MAX_REQUEST: usize = 20_000;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        spec(
            "editorial.begin",
            "Begin Editorial Work",
            r#"{"request":str (the person's own words),"brief":{"purpose|audience|platform|duration|aspect|emotion|perspective|energy|authenticity|humor|intimacy|style|music|people|events|required|forbidden|freedom|references|language|culture|accessibility|publishing":str|[str]}? (what they said),"inferred":{…the same keys}? (what you suppose),"rules":{"music":"none|restrained|allowed|featured","originalSound":"keep|mix|free","effects":"none|restrained|free","slowMotion":"no|allowed","order":"chronological|free","memes":"no|allowed","captions":"no|allowed","titles":"no|restrained|allowed","pace":"calm|natural|energetic","maxSeconds":n,"targetSeconds":n}? (they said so: a plan that breaks one is refused),"inferredRules":{…}? (a plan that strays from one warns),"genres":[str]? (editorial.playbook lists them; several = a hybrid),"maxCycles":1..20? (your own revisions before asking),"restart":bool=false (drop the brief, plan and versions of earlier work; observations and moments stay)}"#,
            begin,
            true,
        ),
        spec(
            "editorial.brief",
            "Editorial Brief",
            r#"{} (read it) | {"direction":str? (something the person said since, in any language: read into rules, and into which decisions it touches),"version":str? (the cut it was said about),"brief":{…}?,"inferred":{…}?,"rules":{…}?,"inferredRules":{…}?,"clear":[key]?,"genres":[str]?,"maxCycles":n?} (keys as in editorial.begin)"#,
            brief,
            true,
        ),
    ]
}

fn origin_name(o: Origin) -> &'static str {
    if o == Origin::Stated { "stated" } else { "inferred" }
}

pub(super) fn brief_json(b: &Brief) -> Value {
    let fields: Map<String, Value> = b
        .fields
        .iter()
        .map(|(k, f)| {
            let v = if let [one] = f.value.as_slice() { json!(one) } else { json!(f.value) };
            (k.clone(), json!({"value": v, "origin": origin_name(f.origin)}))
        })
        .collect();
    let rules: Map<String, Value> =
        b.rules.iter().map(|(k, r)| (k.clone(), json!({"value": r.value, "origin": origin_name(r.origin), "why": r.why}))).collect();
    json!({
        "request": b.request,
        "revision": b.revision,
        "genres": b.genres,
        "fields": fields,
        "rules": rules,
        "directions": b.directions.iter().map(|d| json!({"text": d.text, "version": d.version, "readAs": d.read_as})).collect::<Vec<_>>(),
    })
}

/// Fields under `key` as `origin`. An inference never replaces what was stated.
fn fields_p(b: &mut Brief, p: &Value, key: &str, origin: Origin, notes: &mut Vec<String>, cmd: &str) -> Result<()> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(()) };
    let o = v.as_object().ok_or_else(|| bad(cmd, format!("`{key}` must be an object of brief fields")))?;
    for k in o.keys() {
        if !FIELDS.iter().any(|f| f.0 == k) {
            let known: Vec<&str> = FIELDS.iter().map(|f| f.0).collect();
            return Err(bad(cmd, format!("`{}` is not a field of the brief; it has {}", short(k, 40), known.join(", "))));
        }
        let Some(value) = texts_p(v, k, cmd)?.filter(|t| !t.is_empty()) else { continue };
        if origin == Origin::Inferred && b.fields.get(k).is_some_and(|f| f.origin == Origin::Stated) {
            notes.push(format!("`{k}` was stated by the person: your inference does not replace it"));
            continue;
        }
        b.fields.insert(k.clone(), Field { value, origin });
    }
    Ok(())
}

fn rule_value(k: &str, v: &Value, cmd: &str) -> Result<Value> {
    let (_, values) = RULES
        .iter()
        .find(|r| r.0 == k)
        .ok_or_else(|| bad(cmd, format!("`{}` is not a rule; the rules are {}", short(k, 40), RULES.iter().map(|r| r.0).collect::<Vec<_>>().join(", "))))?;
    if values.is_empty() {
        let ok = v.as_f64().filter(|x| x.is_finite() && (1.0..=86_400.0).contains(x));
        return ok.map(|x| json!(x)).ok_or_else(|| bad(cmd, format!("rule `{k}` must be a number of seconds from 1 to 86400")));
    }
    let given = v.as_str().map(str::trim).unwrap_or_default();
    values.iter().find(|x| x.eq_ignore_ascii_case(given)).map(|x| json!(x)).ok_or_else(|| bad(cmd, format!("rule `{k}` must be one of {}", values.join(", "))))
}

fn set_rule(b: &mut Brief, k: &str, rule: Rule, notes: &mut Vec<String>) {
    if rule.origin == Origin::Inferred && b.rules.get(k).is_some_and(|r| r.origin == Origin::Stated) {
        notes.push(format!("rule `{k}` was stated by the person: your inference does not replace it"));
        return;
    }
    b.rules.insert(k.to_string(), rule);
}

fn rules_p(b: &mut Brief, p: &Value, key: &str, origin: Origin, notes: &mut Vec<String>, cmd: &str) -> Result<()> {
    let Some(v) = p.get(key).filter(|v| !v.is_null()) else { return Ok(()) };
    let o = v.as_object().ok_or_else(|| bad(cmd, format!("`{key}` must be an object of rules")))?;
    for (k, v) in o {
        let value = rule_value(k, v, cmd)?;
        set_rule(b, k, Rule { value, origin, why: String::new() }, notes);
    }
    Ok(())
}

fn genres_p(b: &mut Brief, p: &Value, cmd: &str) -> Result<()> {
    let Some(names) = texts_p(p, "genres", cmd)? else { return Ok(()) };
    let known = || genres::GENRES.iter().map(|g| g.id).collect::<Vec<_>>().join(", ");
    let mut out = Vec::new();
    for n in names {
        let id = n.to_lowercase().replace([' ', '_'], "-");
        let g = genres::GENRES.iter().find(|g| g.id == id).ok_or_else(|| bad(cmd, format!("no genre `{}`; there are {}", short(&n, 40), known())))?;
        if !out.iter().any(|x| x == g.id) {
            out.push(g.id.to_string());
        }
    }
    b.genres = out;
    Ok(())
}

fn cycles_p(b: &mut Editorial, p: &Value, cmd: &str) -> Result<()> {
    if p.get("maxCycles").is_some_and(|v| !v.is_null()) {
        b.max_cycles = u32::try_from(crate::recipes::whole(p, "maxCycles", 1, 20, 4, cmd)?).unwrap_or(4);
    }
    Ok(())
}

/// Everything about the brief two commands share.
fn fill(e: &mut Editorial, b: &mut Brief, p: &Value, notes: &mut Vec<String>, cmd: &str) -> Result<()> {
    fields_p(b, p, "brief", Origin::Stated, notes, cmd)?;
    fields_p(b, p, "inferred", Origin::Inferred, notes, cmd)?;
    rules_p(b, p, "rules", Origin::Stated, notes, cmd)?;
    rules_p(b, p, "inferredRules", Origin::Inferred, notes, cmd)?;
    genres_p(b, p, cmd)?;
    cycles_p(e, p, cmd)
}

/// Rules read from the person's words. They are the person's, so they count as stated; the words
/// are kept with each, so that a wrong reading is seen and corrected.
fn read_rules(b: &mut Brief, r: &direction::Reading, notes: &mut Vec<String>) -> Vec<String> {
    let mut out = Vec::new();
    for (k, v, words) in &r.rules {
        let Ok(value) = rule_value(k, v, "editorial.brief") else { continue };
        // "less cheesy" asks for restraint in everything: that is no permission for the music the
        // person had ruled out. Asking for some music is.
        let ruled_out = b.rules.get(k).is_some_and(|x| x.origin == Origin::Stated && matches!(x.value.as_str(), Some("none" | "no")));
        let wanted = r.about.iter().any(|(topic, way, _)| topic.contains(k.as_str()) && matches!(*way, "keep" | "more"));
        if ruled_out && value.as_str() == Some("restrained") && !wanted {
            continue;
        }
        out.push(format!("{k}: {}", value.as_str().map_or_else(|| value.to_string(), str::to_string)));
        set_rule(b, k, Rule { value, origin: Origin::Stated, why: short(words, 200) }, notes);
    }
    out
}

fn begin(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.begin";
    only(p, &["request", "brief", "inferred", "rules", "inferredRules", "genres", "maxCycles", "restart"], CMD)?;
    let request = need_text(p, "request", MAX_REQUEST, "what the person asked for, in their own words", CMD)?;
    let restart = super::flag_p(p, "restart", false, CMD)?;
    if !restart && super::book(s).is_some_and(|b| b.brief.is_some()) {
        return Err(bad(
            CMD,
            "this project already has an editorial brief: editorial.status shows where it stands, editorial.brief {\"direction\": …} adds what the person said since, and `restart`: true starts over",
        ));
    }
    let mut notes = Vec::new();
    let reading = direction::read(&request);
    let read_as = s.note(|e| {
        let mut b = Brief { request: request.clone(), revision: 1, ..Brief::default() };
        let read_as = read_rules(&mut b, &reading, &mut notes);
        fill(e, &mut b, p, &mut notes, CMD)?;
        if restart {
            (e.plan, e.versions, e.reviews) = (None, Vec::new(), Vec::new());
        }
        e.brief = Some(b);
        Ok(read_as)
    })?;
    let book = need_book(s, CMD)?;
    let b = book.brief.clone().unwrap_or_default();
    let likely: Vec<Value> =
        if b.genres.is_empty() { genres::find(&request).iter().map(|g| json!({"genre": g.id, "title": g.title})).collect() } else { Vec::new() };
    let mut out = json!({
        "brief": brief_json(&b),
        "readFromRequest": read_as,
        "notYetKnown": unknown(&b),
        "how": "decide what is not yet known yourself, as `inferred`, and tell the person in a sentence; ask only what would change the whole film",
    });
    let known = super::taste::relevant(s);
    if !known.is_empty() {
        out["knownTaste"] = json!(known);
    }
    if !likely.is_empty() {
        out["likelyGenres"] = json!(likely);
    }
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    Ok(guided(s, out))
}

/// The questions whose answers change most films, that the brief does not answer.
fn unknown(b: &Brief) -> Vec<Value> {
    ["purpose", "audience", "emotion", "duration", "music", "required", "language"]
        .into_iter()
        .filter(|k| {
            let ruled = match *k {
                "duration" => b.rules.contains_key("maxSeconds") || b.rules.contains_key("targetSeconds"),
                "music" => b.rules.contains_key("music"),
                _ => false,
            };
            !ruled && !b.fields.contains_key(*k)
        })
        .filter_map(|k| FIELDS.iter().find(|f| f.0 == k).map(|f| json!({"field": f.0, "about": f.1})))
        .collect()
}

fn brief(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.brief";
    only(p, &["direction", "version", "brief", "inferred", "rules", "inferredRules", "clear", "genres", "maxCycles"], CMD)?;
    let book = need_book(s, CMD)?;
    if p.as_object().is_none_or(Map::is_empty) {
        let b = book.brief.clone().unwrap_or_default();
        return Ok(guided(s, json!({"brief": brief_json(&b), "notYetKnown": unknown(&b)})));
    }
    let said = text_p(p, "direction", MAX_REQUEST, CMD)?.filter(|t| !t.is_empty());
    let version = match &said {
        Some(_) if !book.versions.is_empty() => super::version_p(s, &book, p, "version", CMD).ok().cloned(),
        _ => None,
    };
    let clear = texts_p(p, "clear", CMD)?.unwrap_or_default();
    if let Some(k) = clear.iter().find(|k| !FIELDS.iter().any(|f| f.0 == k.as_str()) && !RULES.iter().any(|r| r.0 == k.as_str())) {
        return Err(bad(CMD, format!("`clear`: `{}` is no field or rule of the brief", short(k, 40))));
    }
    let reading = said.as_deref().map(direction::read);
    let mut notes = Vec::new();
    let read_as = s.note(|e| {
        let mut b = e.brief.clone().unwrap_or_default();
        for k in &clear {
            b.fields.remove(k);
            b.rules.remove(k);
        }
        let read_as = reading.as_ref().map(|r| read_rules(&mut b, r, &mut notes)).unwrap_or_default();
        fill(e, &mut b, p, &mut notes, CMD)?;
        if let Some(text) = &said {
            b.directions.push(Direction { text: text.clone(), version: version.as_ref().map(|v| v.id.clone()), read_as: read_as.clone() });
        }
        b.revision = b.revision.saturating_add(1);
        e.brief = Some(b);
        Ok(read_as)
    })?;
    let book = need_book(s, CMD)?;
    let b = book.brief.clone().unwrap_or_default();
    let mut out = json!({"brief": brief_json(&b)});
    if !notes.is_empty() {
        out["notes"] = json!(notes);
    }
    if let Some(r) = reading {
        out["readAs"] = json!(read_as);
        out["unread"] = json!(r.unread);
        let plan = version.as_ref().map(|v| v.plan.clone()).or_else(|| book.plan.clone());
        if let Some(plan) = plan {
            let touched = touches(&book, &plan, &r);
            out["touches"] = touched.report;
            out["suggestedPatch"] = json!(touched.patch);
            out["leaveAlone"] = json!(touched.rest);
            out["next"] = json!([suggest(
                "editorial.revise",
                json!({"version": version.as_ref().map(|v| v.id.clone()), "feedback": said, "hypothesis": "…", "patch": touched.patch}),
                "the patch holds only what the words plainly ask for: finish it by eye and ear, and leave every other decision alone",
            )]);
        }
    }
    let Step { stage, .. } = advise(s);
    out["stage"] = json!(stage);
    Ok(guided(s, out))
}

/// Which decisions of a plan a direction is about.
struct Touched {
    report: Value,
    /// Changes the words ask for outright.
    patch: Vec<Value>,
    rest: Vec<String>,
}

/// Ids of the decisions a topic of a direction names in `plan`.
fn about(book: &Editorial, plan: &Plan, topic: &str) -> Vec<String> {
    let edge = |last: bool| -> Vec<String> {
        let Some(shot) = (if last { plan.shots.last() } else { plan.shots.first() }) else { return Vec::new() };
        let mut v: Vec<String> =
            if shot.beat.is_empty() { vec![shot.id.clone()] } else { plan.shots.iter().filter(|s| s.beat == shot.beat).map(|s| s.id.clone()).collect() };
        let ids = v.clone();
        v.extend(plan.cues.iter().filter(|c| ids.contains(&c.from.shot) || ids.contains(&c.to.shot)).map(|c| c.id.clone()));
        v.extend(plan.titles.iter().filter(|t| ids.contains(&t.at.shot)).map(|t| t.id.clone()));
        v
    };
    let cues = |f: &dyn Fn(Role) -> bool| plan.cues.iter().filter(|c| f(c.role)).map(|c| c.id.clone()).collect::<Vec<_>>();
    match topic {
        "music" => cues(&|r| r == Role::Music),
        "sound" => plan.shots.iter().map(|s| s.id.clone()).chain(cues(&|r| r != Role::Music)).collect(),
        "titles" | "captions" => plan.titles.iter().map(|t| t.id.clone()).collect(),
        "ending" => edge(true),
        "opening" => edge(false),
        "effects" => plan.shots.iter().filter(|s| !s.treatments.is_empty()).map(|s| s.id.clone()).collect(),
        "pace" | "length" | "colour" => plan.shots.iter().map(|s| s.id.clone()).collect(),
        // a thing in the footage: the shots of moments that mention it
        word => {
            let words = synonyms(word);
            let hit = |t: &str| {
                let t = t.to_lowercase();
                words.iter().any(|w| t.contains(w))
            };
            let moments: Vec<&str> =
                book.moments.iter().filter(|m| hit(&m.title) || hit(&m.meaning) || m.tags.iter().any(|t| hit(t))).map(|m| m.id.as_str()).collect();
            let named = |m: &Option<String>| m.as_deref().is_some_and(|m| moments.contains(&m));
            let shots = plan.shots.iter().filter(|s| named(&s.moment)).map(|s| s.id.clone());
            shots.chain(plan.cutaways.iter().filter(|c| named(&c.moment)).map(|c| c.id.clone())).collect()
        }
    }
}

/// The words a moment may be described with for a thing a direction names.
fn synonyms(word: &str) -> Vec<&str> {
    match word {
        "laugh" => vec!["laugh", "giggle", "cười"],
        "silence" => vec!["silence", "quiet", "pause", "im lặng", "yên"],
        w => vec![w],
    }
}

/// The change a topic and what to do with it ask for outright, for one decision.
fn outright(plan: &Plan, id: &str, topic: &str, what: &str) -> Option<Value> {
    let cue = plan.cues.iter().find(|c| c.id == id);
    let shot = plan.shots.iter().find(|s| s.id == id);
    match (what, cue, shot) {
        ("remove", Some(_), _) => Some(json!({"op": "remove", "id": id})),
        ("remove", None, None) if matches!(topic, "titles" | "captions") => Some(json!({"op": "remove", "id": id})),
        ("remove", _, Some(_)) if topic == "effects" => Some(json!({"op": "change", "id": id, "treatments": []})),
        ("quieter" | "less", Some(c), _) => Some(json!({"op": "change", "id": id, "gainDb": (c.gain_db - 6.0).max(-96.0)})),
        ("louder" | "more", Some(c), _) if topic == "music" => Some(json!({"op": "change", "id": id, "gainDb": (c.gain_db + 3.0).min(24.0)})),
        ("keep", _, Some(sh)) if !sh.sound.keep => Some(json!({"op": "change", "id": id, "sound": "keep"})),
        _ => None,
    }
}

fn touches(book: &Editorial, plan: &Plan, r: &direction::Reading) -> Touched {
    let mut report = Vec::new();
    let mut hit: Vec<String> = Vec::new();
    let mut kept: Vec<String> = Vec::new();
    let mut patch: BTreeMap<String, Value> = BTreeMap::new();
    for (topic, what, words) in &r.about {
        let ids = about(book, plan, topic);
        for id in &ids {
            if let Some(op) = outright(plan, id, topic, what) {
                // taking something away settles it, whatever else was said about it
                if !patch.get(id).is_some_and(|o| o["op"] == "remove") {
                    patch.insert(id.clone(), op);
                }
            }
        }
        if *what == "keep" {
            kept.extend(ids.iter().cloned())
        } else {
            hit.extend(ids.iter().cloned())
        };
        report.push(json!({"about": topic, "what": what, "words": words, "decisions": ids}));
    }
    let rest = plan.decisions().filter(|d| !hit.iter().any(|h| h == d) || kept.iter().any(|k| k == d)).map(str::to_string).collect();
    Touched { report: json!(report), patch: patch.into_values().collect(), rest }
}

/// Keep what the person said with the brief, unless it was already: a revision made on their word.
pub(super) fn hear(e: &mut Editorial, text: &str, version: &str) {
    let Some(mut b) = e.brief.take() else { return };
    let known = b.directions.last().is_some_and(|d| d.text == text);
    if !known {
        let read_as = read_rules(&mut b, &direction::read(text), &mut Vec::new());
        b.directions.push(Direction { text: text.to_string(), version: Some(version.to_string()), read_as });
        b.revision = b.revision.saturating_add(1);
    }
    e.brief = Some(b);
}

/// The value of a rule and who said it.
pub(super) fn rule<'a>(b: &'a Editorial, key: &str) -> Option<&'a Rule> {
    b.brief.as_ref()?.rules.get(key)
}

/// The plain sentence for a version: what it was made for.
pub(super) fn asked_for(b: &Editorial, v: &Version) -> String {
    if !v.feedback.is_empty() {
        return v.feedback.clone();
    }
    b.brief.as_ref().map(|x| x.request.clone()).unwrap_or_default()
}
