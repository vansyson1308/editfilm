//! `editorial.annotate` and `editorial.moments`: what is known about the footage, and which
//! stretches of it matter.
//!
//! Every note names a stretch of source media, what kind of claim it makes and how its author
//! knows. Filmagic cannot check an interpretation, but it does hold each note to its basis: a
//! "fact" needs a measurement, a transcript or somebody's word, and a claim to have seen a stretch
//! that was never laid out gets a warning.

use filmagic_project::editorial::{Basis, Claim, Editorial, Moment, Observation, Protection, Span, Standing};
use filmagic_project::{ItemId, ItemKind};
use filmagic_time::Tick;
use serde_json::{Map, Value, json};

use super::{MAX_NOTES, covered, footage, guided, need_book, need_text, only, page, pick, round3, short, spec, stale, stamp, text_p, texts_p, wire};
use crate::commands::{CommandSpec, bad};
use crate::{Result, Session};

const CLAIMS: &[(&str, Claim)] = &[("fact", Claim::Fact), ("observed", Claim::Observed), ("interpretation", Claim::Interpretation)];
pub(super) const BASES: &[(&str, Basis)] = &[
    ("frames", Basis::Frames),
    ("watched", Basis::Watched),
    ("listened", Basis::Listened),
    ("transcript", Basis::Transcript),
    ("measured", Basis::Measured),
    ("told", Basis::Told),
    ("reasoned", Basis::Reasoned),
];
const STANDINGS: &[(&str, Standing)] = &[
    ("essential", Standing::Essential),
    ("supporting", Standing::Supporting),
    ("optional", Standing::Optional),
    ("alternative", Standing::Alternative),
    ("uncertain", Standing::Uncertain),
    ("rejected", Standing::Rejected),
];
const TEXT: usize = 2000;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![
        spec(
            "editorial.annotate",
            "Annotate Footage",
            r#"{"observations":[{"item":id,"fromSeconds":f64,"toSeconds":f64 (source time),"text":str,"claim":"fact|observed|interpretation"="observed","basis":"frames|watched|listened|transcript|measured|told|reasoned"|[…] (how you know),"confidence":0..1?,"tags":[str]?}]?,"change":[{"id":str,…}]?,"remove":[id]?} or, to read them back, {"query":str?,"about":itemId?,"tag":str?,"claim":str?,"limit":n=50,"offset":n=0} -> {added:[id],observations,warnings}. Say "listened" or "watched" only if you really received sound or moving pictures; frames from story.board are "frames""#,
            annotate,
            true,
        ),
        spec(
            "editorial.moments",
            "Editorial Moments",
            r#"{"add":[{"title":str,"item":id,"fromSeconds":f64,"toSeconds":f64,"standing":"essential|supporting|optional|alternative|uncertain|rejected"="uncertain" (its worth to this film, not its technical quality),"protect":bool|{"picture":bool,"sound":bool,"reason":str}? (no plan may drop, trim, retime or cover it),"meaning":str? (what it gives a viewer),"flaws":[str]? (soft, shaky, noisy: facts, not a verdict),"tags":[str]?,"group":str? (takes or angles to weigh against each other),"evidence":[observationId]?}]?,"change":[{"id":str,…}]?,"remove":[id]?} or, to read them, {"query":str?,"standing":str?,"group":str?,"about":itemId?,"compare":[id]?,"limit":n=50,"offset":n=0}"#,
            moments,
            true,
        ),
    ]
}

pub(super) fn standing_name(s: Standing) -> &'static str {
    STANDINGS.iter().find(|n| n.1 == s).map_or("", |n| n.0)
}

pub(super) fn basis_name(b: Basis) -> &'static str {
    BASES.iter().find(|n| n.1 == b).map_or("", |n| n.0)
}

/// `basis` as one name or a list.
pub(super) fn bases_p(p: &Value, cmd: &str) -> Result<Vec<Basis>> {
    let names = texts_p(p, "basis", cmd)?.unwrap_or_default();
    let mut out: Vec<Basis> = Vec::new();
    for n in names {
        let b = BASES
            .iter()
            .find(|b| b.0.eq_ignore_ascii_case(&n))
            .ok_or_else(|| bad(cmd, format!("`basis` `{}` is not one of {}", short(&n, 40), BASES.iter().map(|b| b.0).collect::<Vec<_>>().join(", "))))?;
        if !out.contains(&b.1) {
            out.push(b.1);
        }
    }
    Ok(out)
}

/// Length of an item's media: what a source range may reach to. None when it has no fixed length.
pub(super) fn media_len(s: &Session, item: ItemId) -> Option<Tick> {
    let pi = s.project.item(item)?;
    match &pi.kind {
        ItemKind::Media(_) | ItemKind::Subclip { .. } => {
            let still = s.project.resolve_media(item).is_some_and(|(_, m, _)| m.info.video.is_some() && m.info.duration <= Tick::ZERO);
            (!still).then(|| crate::commands::full_duration(s, pi))
        }
        ItemKind::Sequence(q) => Some(q.duration()),
        _ => None,
    }
}

/// Check that a stretch lies in the media of a real item.
fn check_span(s: &Session, item: ItemId, span: &Span, cmd: &str) -> Result<()> {
    let pi = s.project.item(item).ok_or_else(|| bad(cmd, format!("no project item {}; editorial.inspect lists the footage", item.0)))?;
    // a frame of slack: a length read from a container is often a frame short or long
    let slack = pi.frame_rate().frame_duration();
    match media_len(s, item) {
        Some(len) if span.to > len + slack => {
            Err(bad(cmd, format!("`{}` is {} s long: {}–{} s reaches past its end", pi.name, super::secs(len), super::secs(span.from), super::secs(span.to))))
        }
        _ => Ok(()),
    }
}

fn item_p(p: &Value, key: &str, cmd: &str) -> Result<Option<ItemId>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(|i| Some(ItemId(i))).ok_or_else(|| bad(cmd, format!("`{key}` must be a project item id"))),
    }
}

/// Entries of `key`, each read by `one`; an error says which was wrong.
fn each<T>(p: &Value, key: &str, cmd: &str, mut one: impl FnMut(&Value) -> Result<T>) -> Result<Vec<T>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(a)) if a.len() <= 1000 => a
            .iter()
            .enumerate()
            .map(|(i, v)| {
                one(v).map_err(|e| match e {
                    crate::EngineError::BadParams { msg, .. } => bad(cmd, format!("{key}[{i}]: {msg}")),
                    e => e,
                })
            })
            .collect(),
        Some(_) => Err(bad(cmd, format!("`{key}` must be a list of at most 1000 entries"))),
    }
}

// ---------- observations ----------

fn observation_p(s: &Session, p: &Value, cmd: &str) -> Result<Observation> {
    only(p, &["id", "item", "fromSeconds", "toSeconds", "text", "claim", "basis", "confidence", "tags"], cmd)?;
    let item = item_p(p, "item", cmd)?.ok_or_else(|| bad(cmd, "need `item`: the project item it is about"))?;
    let span = wire::span_p(p, None, cmd)?;
    check_span(s, item, &span, cmd)?;
    let claim = pick(p, "claim", CLAIMS, cmd)?.unwrap_or_default();
    let basis = bases_p(p, cmd)?;
    let any = |of: &[Basis]| basis.iter().any(|b| of.contains(b));
    if claim == Claim::Fact && !any(&[Basis::Measured, Basis::Transcript, Basis::Told]) {
        return Err(bad(cmd, "a \"fact\" needs `basis` measured, transcript or told; what you saw or heard yourself is \"observed\""));
    }
    if claim == Claim::Observed && !any(&[Basis::Frames, Basis::Watched, Basis::Listened, Basis::Transcript, Basis::Told, Basis::Measured]) {
        return Err(bad(
            cmd,
            "say how you know, in `basis`: frames, watched, listened, transcript, measured or told. What you only suppose is an \"interpretation\"",
        ));
    }
    let confidence = match p.get("confidence") {
        None | Some(Value::Null) => None,
        Some(_) => Some(crate::recipes::number(p, "confidence", 0.0, 1.0, 1.0, cmd)?),
    };
    Ok(Observation {
        id: String::new(),
        item,
        span,
        stamp: stamp(s, item),
        claim,
        basis,
        text: need_text(p, "text", TEXT, "what is there", cmd)?,
        confidence,
        tags: texts_p(p, "tags", cmd)?.unwrap_or_default(),
    })
}

fn observation_json(s: &Session, o: &Observation) -> Value {
    let mut v = json!({
        "id": o.id, "item": o.item.0, "fromSeconds": super::secs(o.span.from), "toSeconds": super::secs(o.span.to), "text": o.text,
        "claim": CLAIMS.iter().find(|c| c.1 == o.claim).map(|c| c.0), "basis": o.basis.iter().map(|b| basis_name(*b)).collect::<Vec<_>>(),
    });
    if let Some(c) = o.confidence {
        v["confidence"] = json!(round3(c));
    }
    if !o.tags.is_empty() {
        v["tags"] = json!(o.tags);
    }
    if stale(s, o.item, o.stamp) {
        v["outOfDate"] = json!("the media has changed since");
    }
    v
}

/// `given` over what an entry says now; `null` takes a field away.
fn over(now: Value, given: &Value) -> Value {
    let (Value::Object(mut a), Some(b)) = (now, given.as_object()) else { return given.clone() };
    a.remove("outOfDate");
    for (k, v) in b {
        if v.is_null() {
            a.remove(k)
        } else {
            a.insert(k.clone(), v.clone())
        };
    }
    Value::Object(a)
}

fn id_of(v: &Value, cmd: &str) -> Result<String> {
    need_text(v, "id", 40, "which entry to change", cmd)
}

fn annotate(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.annotate";
    only(p, &["observations", "change", "remove", "query", "about", "tag", "claim", "limit", "offset"], CMD)?;
    let book = need_book(s, CMD)?;
    let writes = ["observations", "change", "remove"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
    if !writes {
        return list_observations(s, &book, p, CMD);
    }
    let new = each(p, "observations", CMD, |v| observation_p(s, v, CMD))?;
    let changed = each(p, "change", CMD, |v| {
        let id = id_of(v, CMD)?;
        let old = book.observations.iter().find(|o| o.id == id).ok_or_else(|| bad(CMD, format!("no observation `{}`", short(&id, 40))))?;
        let mut o = observation_p(s, &over(observation_json(s, old), v), CMD)?;
        o.id = id;
        Ok(o)
    })?;
    let remove = texts_p(p, "remove", CMD)?.unwrap_or_default();
    if let Some(id) = remove.iter().find(|id| !book.observations.iter().any(|o| o.id == **id)) {
        return Err(bad(CMD, format!("no observation `{}`", short(id, 40))));
    }
    if book.observations.len().saturating_add(new.len()) > MAX_NOTES {
        return Err(bad(CMD, format!("the notebook holds at most {MAX_NOTES} observations: remove some, or say more in fewer")));
    }
    let warnings = basis_warnings(&book, new.iter().chain(&changed));
    let added = s.note(|e| {
        e.observations.retain(|o| !remove.contains(&o.id));
        for o in changed {
            if let Some(slot) = e.observations.iter_mut().find(|x| x.id == o.id) {
                *slot = o;
            }
        }
        let mut ids = Vec::new();
        for mut o in new {
            o.id = e.fresh("o");
            ids.push(o.id.clone());
            e.observations.push(o);
        }
        Ok(ids)
    })?;
    let total = need_book(s, CMD)?.observations.len();
    let mut out = json!({"added": added, "observations": total});
    if !warnings.is_empty() {
        out["warnings"] = json!(warnings);
    }
    Ok(guided(s, out))
}

/// Notes that say more than what was laid out can carry.
fn basis_warnings<'a>(book: &Editorial, notes: impl Iterator<Item = &'a Observation>) -> Vec<String> {
    let mut unseen = Vec::new();
    let mut heard = false;
    for o in notes {
        let seen = book.looks.iter().any(|l| l.item == o.item && l.span.overlaps(&o.span));
        if o.basis.contains(&Basis::Frames) && !seen {
            unseen.push(format!("{} s of item {}: “{}”", super::secs(o.span.from), o.item.0, short(&o.text, 60)));
        }
        heard |= o.basis.contains(&Basis::Listened) || o.basis.contains(&Basis::Watched);
    }
    let mut out = Vec::new();
    if !unseen.is_empty() {
        out.push(format!(
            "no frames of these stretches were laid out with story.board since this work began, so check what they rest on: {}",
            unseen.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
        ));
    }
    if heard {
        out.push("“listened” and “watched” are your word: Filmagic hands out frames and measurements, not sound. If you did not receive the sound itself, use “measured” or “transcript”".into());
    }
    out
}

fn matches(words: &[String], texts: &[&str]) -> bool {
    words.iter().all(|w| texts.iter().any(|t| t.to_lowercase().contains(w.as_str())))
}

fn query_p(p: &Value, cmd: &str) -> Result<Vec<String>> {
    Ok(text_p(p, "query", 200, cmd)?.unwrap_or_default().to_lowercase().split_whitespace().map(str::to_string).collect())
}

fn list_observations(s: &Session, book: &Editorial, p: &Value, cmd: &str) -> Result<Value> {
    let (words, about, tag) = (query_p(p, cmd)?, item_p(p, "about", cmd)?, text_p(p, "tag", 100, cmd)?);
    let claim = pick(p, "claim", CLAIMS, cmd)?;
    let mut hits: Vec<&Observation> = book
        .observations
        .iter()
        .filter(|o| about.is_none_or(|i| o.item == i) && claim.is_none_or(|c| o.claim == c))
        .filter(|o| tag.as_ref().is_none_or(|t| o.tags.contains(t)))
        .filter(|o| matches(&words, &std::iter::once(o.text.as_str()).chain(o.tags.iter().map(String::as_str)).collect::<Vec<_>>()))
        .collect();
    hits.sort_by_key(|o| (o.item, o.span.from));
    let (some, paging) = page(&hits, p, 50, cmd)?;
    Ok(guided(s, json!({"observations": some.iter().map(|o| observation_json(s, o)).collect::<Vec<_>>(), "page": paging})))
}

// ---------- moments ----------

fn protect_p(p: &Value, cmd: &str) -> Result<Option<Protection>> {
    match p.get("protect") {
        None | Some(Value::Null | Value::Bool(false)) => Ok(None),
        Some(Value::Bool(true)) => Ok(Some(Protection { picture: true, sound: true, reason: String::new() })),
        Some(o @ Value::Object(_)) => {
            only(o, &["picture", "sound", "reason"], cmd)?;
            let (picture, sound) = (super::flag_p(o, "picture", true, cmd)?, super::flag_p(o, "sound", true, cmd)?);
            if !picture && !sound {
                return Err(bad(cmd, "`protect` needs its picture, its sound or both; `protect`: false lifts it"));
            }
            Ok(Some(Protection { picture, sound, reason: text_p(o, "reason", TEXT, cmd)?.unwrap_or_default() }))
        }
        Some(_) => Err(bad(cmd, "`protect` must be true, false or {\"picture\":bool,\"sound\":bool,\"reason\":str}")),
    }
}

fn moment_p(s: &Session, book: &Editorial, p: &Value, cmd: &str) -> Result<Moment> {
    only(p, &["id", "title", "item", "fromSeconds", "toSeconds", "standing", "protect", "meaning", "flaws", "tags", "group", "evidence"], cmd)?;
    let item = item_p(p, "item", cmd)?.ok_or_else(|| bad(cmd, "need `item`: the project item it is in"))?;
    let span = wire::span_p(p, None, cmd)?;
    check_span(s, item, &span, cmd)?;
    let evidence = texts_p(p, "evidence", cmd)?.unwrap_or_default();
    if let Some(id) = evidence.iter().find(|id| !book.observations.iter().any(|o| o.id == **id)) {
        return Err(bad(cmd, format!("`evidence`: no observation `{}` (editorial.annotate adds them)", short(id, 40))));
    }
    Ok(Moment {
        id: String::new(),
        title: need_text(p, "title", 200, "a few words that name the moment", cmd)?,
        item,
        span,
        stamp: stamp(s, item),
        standing: pick(p, "standing", STANDINGS, cmd)?.unwrap_or_default(),
        protect: protect_p(p, cmd)?,
        meaning: text_p(p, "meaning", TEXT, cmd)?.unwrap_or_default(),
        flaws: texts_p(p, "flaws", cmd)?.unwrap_or_default(),
        tags: texts_p(p, "tags", cmd)?.unwrap_or_default(),
        group: text_p(p, "group", 80, cmd)?.filter(|g| !g.is_empty()),
        evidence,
    })
}

pub(super) fn moment_json(s: &Session, m: &Moment) -> Value {
    let mut v = json!({"id": m.id, "title": m.title, "item": m.item.0, "fromSeconds": super::secs(m.span.from), "toSeconds": super::secs(m.span.to), "standing": standing_name(m.standing)});
    if let Some(pr) = &m.protect {
        v["protect"] = json!({"picture": pr.picture, "sound": pr.sound, "reason": pr.reason});
    }
    for (k, x) in
        [("meaning", json!(m.meaning)), ("flaws", json!(m.flaws)), ("tags", json!(m.tags)), ("group", json!(m.group)), ("evidence", json!(m.evidence))]
    {
        if !(x.is_null() || x == json!("") || x == json!([])) {
            v[k] = x;
        }
    }
    if stale(s, m.item, m.stamp) {
        v["outOfDate"] = json!("the media has changed since");
    }
    v
}

fn moments(s: &mut Session, p: &Value) -> Result<Value> {
    const CMD: &str = "editorial.moments";
    only(p, &["add", "change", "remove", "query", "standing", "group", "about", "compare", "limit", "offset"], CMD)?;
    let book = need_book(s, CMD)?;
    let writes = ["add", "change", "remove"].iter().any(|k| p.get(k).is_some_and(|v| !v.is_null()));
    if !writes {
        return read_moments(s, &book, p, CMD);
    }
    let new = each(p, "add", CMD, |v| moment_p(s, &book, v, CMD))?;
    let changed = each(p, "change", CMD, |v| {
        let id = id_of(v, CMD)?;
        let old = book.moment(&id).ok_or_else(|| bad(CMD, format!("no moment `{}`", short(&id, 40))))?;
        let mut m = moment_p(s, &book, &over(moment_json(s, old), v), CMD)?;
        m.id = id;
        Ok((m, old.protect.is_some()))
    })?;
    let remove = texts_p(p, "remove", CMD)?.unwrap_or_default();
    if let Some(id) = remove.iter().find(|id| book.moment(id).is_none()) {
        return Err(bad(CMD, format!("no moment `{}`", short(id, 40))));
    }
    if let Some(m) = remove.iter().filter_map(|id| book.moment(id)).find(|m| m.protect.is_some()) {
        return Err(bad(
            CMD,
            format!(
                "moment {} (“{}”) is protected: lift that first with change [{{\"id\":\"{}\",\"protect\":false}}], if the person agrees",
                m.id, m.title, m.id
            ),
        ));
    }
    if book.moments.len().saturating_add(new.len()) > MAX_NOTES {
        return Err(bad(CMD, format!("the notebook holds at most {MAX_NOTES} moments")));
    }
    let lifted: Vec<String> = changed.iter().filter(|(m, was)| *was && m.protect.is_none()).map(|(m, _)| m.id.clone()).collect();
    let added = s.note(|e| {
        e.moments.retain(|m| !remove.contains(&m.id));
        for (m, _) in changed {
            if let Some(slot) = e.moments.iter_mut().find(|x| x.id == m.id) {
                *slot = m;
            }
        }
        let mut ids = Vec::new();
        for mut m in new {
            m.id = e.fresh("m");
            ids.push(m.id.clone());
            e.moments.push(m);
        }
        Ok(ids)
    })?;
    let mut out = json!({"added": added, "moments": need_book(s, CMD)?.moments.len()});
    if !lifted.is_empty() {
        out["warnings"] = json!([format!("protection lifted from {}: plans may now cut them", lifted.join(", "))]);
    }
    Ok(guided(s, out))
}

fn read_moments(s: &Session, book: &Editorial, p: &Value, cmd: &str) -> Result<Value> {
    if let Some(ids) = texts_p(p, "compare", cmd)? {
        return compare(s, book, &ids, cmd);
    }
    let (words, about) = (query_p(p, cmd)?, item_p(p, "about", cmd)?);
    let (standing, group) = (pick(p, "standing", STANDINGS, cmd)?, text_p(p, "group", 80, cmd)?);
    let text = |m: &Moment| -> String {
        let evidence = m.evidence.iter().filter_map(|id| book.observations.iter().find(|o| o.id == *id)).map(|o| o.text.as_str());
        [m.title.as_str(), m.meaning.as_str()].into_iter().chain(m.tags.iter().map(String::as_str)).chain(evidence).collect::<Vec<_>>().join("\n")
    };
    let mut hits: Vec<&Moment> = book
        .moments
        .iter()
        .filter(|m| about.is_none_or(|i| m.item == i) && standing.is_none_or(|x| m.standing == x))
        .filter(|m| group.as_ref().is_none_or(|g| m.group.as_ref() == Some(g)))
        .filter(|m| words.is_empty() || matches(&words, &[&text(m)]))
        .collect();
    hits.sort_by_key(|m| (m.standing, m.item, m.span.from));
    let (some, paging) = page(&hits, p, 50, cmd)?;
    Ok(guided(s, json!({"moments": some.iter().map(|m| moment_json(s, m)).collect::<Vec<_>>(), "page": paging})))
}

/// Moments side by side: what is known about each. Which is better is not for a number to say.
fn compare(s: &Session, book: &Editorial, ids: &[String], cmd: &str) -> Result<Value> {
    if !(2..=12).contains(&ids.len()) {
        return Err(bad(cmd, "`compare` takes 2 to 12 moment ids"));
    }
    let used = |id: &str| -> Vec<String> {
        let plan = book.plan.as_ref();
        plan.map(|p| p.shots.iter().filter(|x| x.moment.as_deref() == Some(id)).map(|x| x.id.clone()).collect()).unwrap_or_default()
    };
    let rows = ids
        .iter()
        .map(|id| {
            let m = book.moment(id).ok_or_else(|| bad(cmd, format!("no moment `{}`", short(id, 40))))?;
            let known: Vec<Value> =
                book.observations.iter().filter(|o| o.item == m.item && o.span.overlaps(&m.span)).take(12).map(|o| observation_json(s, o)).collect();
            let mut v = moment_json(s, m);
            v["seconds"] = json!(super::secs(m.span.len()));
            v["known"] = json!(known);
            v["usedBy"] = json!(used(id));
            Ok(v)
        })
        .collect::<Result<Vec<_>>>()?;
    Ok(guided(
        s,
        json!({
            "compare": rows,
            "question": "What does this shot give the viewer that another shot cannot? A softer, shakier take can be the one that is true; say which you choose and why with change [{\"id\", \"standing\"}]",
        }),
    ))
}

/// How much of the footage has been looked at, listened to and written about.
pub(super) fn coverage(s: &Session, b: &Editorial) -> Value {
    let mut items = Vec::new();
    let (mut total, mut noted) = (0.0, 0.0);
    let mut unseen = 0usize;
    for id in footage(s) {
        let len = media_len(s, id).unwrap_or(Tick::ZERO);
        let whole = Span::new(Tick::ZERO, len);
        let now = stamp(s, id);
        let frames: u64 = b.looks.iter().filter(|l| l.item == id && (l.print == now || now == 0)).map(|l| u64::from(l.frames)).sum();
        let written = covered(whole, b.observations.iter().filter(|o| o.item == id).map(|o| o.span).collect());
        total += len.seconds();
        noted += written;
        if frames == 0 {
            unseen += 1;
        }
        if items.len() < 40 {
            items.push(json!({"item": id.0, "seconds": super::secs(len), "framesLaidOut": frames, "notedSeconds": round3(written)}));
        }
    }
    let heard = b.observations.iter().any(|o| o.basis.contains(&Basis::Listened));
    let mut out: Map<String, Value> = Map::new();
    out.insert("footageSeconds".into(), json!(round3(total)));
    out.insert("notedSeconds".into(), json!(round3(noted)));
    out.insert("itemsNeverLookedAt".into(), json!(unseen));
    out.insert("items".into(), json!(items));
    out.insert(
        "sound".into(),
        json!(if heard {
            "some of it was listened to, according to the notes"
        } else {
            "nobody has listened to it: only measurements and transcripts are known"
        }),
    );
    Value::Object(out)
}

/// Whether two notes are about the same stretch, for evidence of a claim.
pub(super) fn known_about(b: &Editorial, item: ItemId, span: &Span) -> bool {
    b.observations.iter().any(|o| o.item == item && o.span.overlaps(span)) || b.looks.iter().any(|l| l.item == item && l.span.overlaps(span))
}
