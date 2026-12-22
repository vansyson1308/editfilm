//! What the person likes and avoids: `editorial.taste`.
//!
//! - **Stated and inferred stay apart.** What the person said and what an agent worked out are
//!   marked, listed in that order, and a guess that contradicts a statement is refused, or set
//!   aside when the statement came later.
//! - **Project or always.** A preference belongs to this project (the notebook) unless it is given
//!   `"scope":"always"`. Those go in [`FILE`] in Filmagic's data folder, which is not written until
//!   the person turns remembering on, and takes a guess only when they confirmed it.
//! - **Little is kept.** Short sentences: no media paths, addresses or data. The command is not
//!   journaled either, since the journal keeps parameters and what is forgotten must be gone.
//! - **The file is theirs.** Versioned and written atomically; one that cannot be read is reported
//!   and left alone, and only `"forget":"all"` removes it.

use std::io::Read;
use std::path::{Path, PathBuf};

use filmagic_project::editorial::{Origin, Preference, Subject};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{book, flag_p, guided, only, pick, short, spec, text_p};
use crate::commands::{CommandSpec, bad};
use crate::{EngineError, Result, Session};

const CMD: &str = "editorial.taste";
/// The file in the data folder that holds what is remembered for every project.
const FILE: &str = "editorial-taste.json";
const FORMAT: &str = "filmagic-taste";
const VERSION: u64 = 1;
/// Largest file read; [`MAX_KEPT`] entries of the longest texts stay well below it.
const MAX_BYTES: u64 = 4 << 20;
/// Most preferences kept in one project, and in the file.
const MAX_KEPT: usize = 200;
/// Most preferences one reply lists.
const MAX_LISTED: usize = 60;
/// Longest text of a preference, characters.
const MAX_TEXT: usize = 400;

const SUBJECTS: &[(&str, Subject)] = &[
    ("music", Subject::Music),
    ("sound", Subject::Sound),
    ("pace", Subject::Pace),
    ("effects", Subject::Effects),
    ("titles", Subject::Titles),
    ("colour", Subject::Colour),
    ("story", Subject::Story),
    ("language", Subject::Language),
    ("other", Subject::Other),
];
const ORIGINS: &[(&str, Origin)] = &[("stated", Origin::Stated), ("inferred", Origin::Inferred)];
const SCOPES: &[(&str, Scope)] = &[("project", Scope::Project), ("always", Scope::Always)];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scope {
    Project,
    Always,
}

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Editorial Taste",
        r#"{} lists | {"add":{"about":"music|sound|pace|effects|titles|colour|story|language|other"="other","prefer":str,"avoid":str?,"origin":"stated|inferred"="inferred","why":str (their words, or what it was inferred from; needed when inferred),"scope":"project|always"="project","confirmed":bool=false (the person agreed with an inferred one)}, "change":{"id",…the same fields}, "forget":id|"all", "remember":bool (keep `always` preferences in Filmagic's data folder for later projects: off until the person says yes)} -> {preferences:[stated first, then inferred],overruled,remember,added?,changed?,forgot?}"#,
        taste,
        false,
    )]
}

// ---------- the file ----------

/// [`FILE`] as it is written.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Remembered {
    format: String,
    version: u64,
    /// Whether the preferences are in use; the file may be kept while they are not.
    #[serde(default)]
    remember: bool,
    /// Source of the ids (`a7`).
    #[serde(default)]
    next: u32,
    #[serde(default)]
    preferences: Vec<Preference>,
}

impl Default for Remembered {
    fn default() -> Self {
        Self { format: FORMAT.into(), version: VERSION, remember: false, next: 0, preferences: Vec::new() }
    }
}

/// Where [`FILE`] is: next to the preferences of this session, else (filmagic-cli and headless MCP
/// save no preferences) in the data folder, which `FILMAGIC_DATA_DIR` moves. Unit tests never
/// reach the real one.
fn file_path(s: &Session) -> Option<PathBuf> {
    let own = s.prefs_path.as_deref().and_then(Path::parent).map(Path::to_path_buf);
    own.or_else(|| if cfg!(test) { None } else { crate::autosave::default_data_dir() }).map(|d| d.join(FILE))
}

/// What the file holds; `None` when there is none. An error never quotes the file.
fn read_file(path: &Path) -> std::result::Result<Option<Remembered>, String> {
    let fail = |e: std::io::Error| format!("the remembered preferences ({FILE} in Filmagic's data folder) cannot be read: {}", e.kind());
    let meta = match std::fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(fail(e)),
    };
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(damaged("it is not a file of a sensible size"));
    }
    let mut bytes = Vec::new();
    std::fs::File::open(path).and_then(|f| f.take(MAX_BYTES).read_to_end(&mut bytes)).map_err(fail)?;
    parse(&bytes).map(Some)
}

fn damaged(what: &str) -> String {
    format!(
        "the remembered preferences ({FILE} in Filmagic's data folder) are damaged: {what}. The file is left as it is: repair or move it, or {{\"forget\":\"all\"}} deletes it"
    )
}

fn parse(bytes: &[u8]) -> std::result::Result<Remembered, String> {
    let v: Value = serde_json::from_slice(bytes).map_err(|e| damaged(&format!("not JSON at line {}, column {}", e.line(), e.column())))?;
    if v.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err(damaged("it does not say it is a taste file"));
    }
    match v.get("version").and_then(Value::as_u64) {
        Some(VERSION) => {}
        Some(n) if n > VERSION => {
            return Err(format!(
                "the remembered preferences ({FILE} in Filmagic's data folder) are version {n}, written by a newer Filmagic; this one reads version {VERSION}. The file is left as it is"
            ));
        }
        _ => return Err(damaged("its version makes no sense")),
    }
    let f: Remembered = serde_json::from_value(v).map_err(|_| damaged("an entry is not a preference"))?;
    if f.preferences.len() > MAX_KEPT {
        return Err(damaged("it holds more preferences than Filmagic writes"));
    }
    let mut seen = std::collections::BTreeSet::new();
    let sound = |t: &str| t.chars().nth(MAX_TEXT).is_none() && !t.chars().any(odd);
    for p in &f.preferences {
        let n = p.id.strip_prefix('a').and_then(|n| n.parse::<u32>().ok());
        if n.is_none_or(|n| n > f.next || !seen.insert(n)) || p.prefer.trim().is_empty() || ![&p.prefer, &p.avoid, &p.why].into_iter().all(|t| sound(t)) {
            return Err(damaged("an entry is not a preference"));
        }
    }
    Ok(f)
}

/// A control character other than those [`text_p`] takes.
fn odd(c: char) -> bool {
    c.is_control() && c != '\n' && c != '\t'
}

fn write_file(path: &Path, f: &Remembered) -> Result<()> {
    let fail = |e: std::io::Error| EngineError::Other(format!("{CMD}: {FILE} could not be written, nothing was changed: {}", e.kind()));
    let bytes = serde_json::to_vec_pretty(f).map_err(|_| EngineError::Other(format!("{CMD}: {FILE} could not be written, nothing was changed")))?;
    if let Some(d) = path.parent() {
        std::fs::create_dir_all(d).map_err(fail)?;
    }
    filmagic_format::atomic_write(path, &bytes).map_err(fail)
}

fn delete_file(path: &Path) -> Result<()> {
    match std::fs::remove_file(path) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(EngineError::Other(format!("{CMD}: {FILE} could not be deleted, nothing was changed: {}", e.kind())))
        }
        _ => Ok(()),
    }
}

// ---------- what counts ----------

fn same(a: &str, b: &str) -> bool {
    let words = |t: &str| t.split_whitespace().map(str::to_lowercase).collect::<Vec<_>>();
    !a.trim().is_empty() && words(a) == words(b)
}

/// Whether the two say the opposite in the same words. Anything subtler is for the reader.
fn opposite(a: &Preference, b: &Preference) -> bool {
    a.about == b.about && (same(&a.prefer, &b.avoid) || same(&a.avoid, &b.prefer))
}

/// The preferences in force, stated ones first and this project's before those for every project,
/// and the guesses a statement overrules (with the statement's id).
struct Force<'a> {
    holds: Vec<(&'a Preference, Scope)>,
    overruled: Vec<(&'a Preference, Scope, &'a str)>,
}

fn force<'a>(project: &'a [Preference], always: &'a [Preference]) -> Force<'a> {
    let all = || project.iter().map(|p| (p, Scope::Project)).chain(always.iter().map(|p| (p, Scope::Always)));
    let mut out = Force { holds: all().filter(|(p, _)| p.origin == Origin::Stated).collect(), overruled: Vec::new() };
    let stated = out.holds.clone();
    for (p, scope) in all().filter(|(p, _)| p.origin == Origin::Inferred) {
        match stated.iter().find(|(st, _)| opposite(p, st)) {
            Some((st, _)) => out.overruled.push((p, scope, &st.id)),
            None => out.holds.push((p, scope)),
        }
    }
    out
}

fn one_json(p: &Preference, scope: Scope) -> Value {
    let mut o = json!({
        "id": short(&p.id, 40),
        "about": SUBJECTS.iter().find(|s| s.1 == p.about).map_or("other", |s| s.0),
        "prefer": short(&p.prefer, MAX_TEXT),
        "origin": if p.origin == Origin::Stated { "stated" } else { "inferred" },
        "scope": if scope == Scope::Always { "always" } else { "project" },
    });
    if !p.avoid.is_empty() {
        o["avoid"] = json!(short(&p.avoid, MAX_TEXT));
    }
    if !p.why.is_empty() {
        o["why"] = json!(short(&p.why, MAX_TEXT));
    }
    if p.confirmed {
        o["confirmed"] = json!(true);
    }
    o
}

/// The preferences a brief should know: stated first, then inferred, each marked with its `origin`
/// and `scope`. Those kept for every project count only while remembering is on and their file can
/// be read (`editorial.taste` says when it cannot).
pub(super) fn relevant(s: &Session) -> Vec<Value> {
    let b = book(s);
    let kept = file_path(s).and_then(|p| read_file(&p).ok().flatten()).filter(|f| f.remember).map(|f| f.preferences).unwrap_or_default();
    let project = b.as_ref().map(|b| b.taste.as_slice()).unwrap_or_default();
    force(project, &kept).holds.into_iter().take(MAX_LISTED).map(|(p, scope)| one_json(p, scope)).collect()
}

/// Everything kept, and what of it counts.
fn listing(s: &Session) -> Value {
    let b = book(s);
    let project = b.as_ref().map(|b| b.taste.as_slice()).unwrap_or_default();
    let read = file_path(s).map_or(Ok(None), |p| read_file(&p));
    let file = read.as_ref().ok().cloned().flatten().unwrap_or_default();
    let in_use = if file.remember { file.preferences.as_slice() } else { &[] };
    let f = force(project, in_use);
    let mut out = json!({
        "preferences": relevant(s),
        "total": f.holds.len(),
        "remember": file.remember,
        "note": "what the person says now and the brief come first, then stated preferences; an inferred one is a guess to check, never a rule",
    });
    if !f.overruled.is_empty() {
        let set_aside = f.overruled.iter().take(MAX_LISTED).map(|(p, scope, by)| {
            let mut o = one_json(p, *scope);
            o["overruledBy"] = json!(by);
            o
        });
        out["overruled"] = set_aside.collect();
    }
    if !file.remember && !file.preferences.is_empty() {
        out["keptUnused"] = json!({
            "preferences": file.preferences.iter().take(MAX_LISTED).map(|p| one_json(p, Scope::Always)).collect::<Vec<_>>(),
            "note": "remembering is off: these are still in the file but not used. {\"forget\":\"all\"} deletes them, {\"remember\":true} uses them again",
        });
    }
    if let Err(e) = read {
        out["warnings"] = json!([e]);
    }
    out
}

// ---------- changing it ----------

/// The preferences while one call changes them; nothing is stored until all of it is valid.
struct Work {
    project: Vec<Preference>,
    always: std::result::Result<Remembered, String>,
    /// The file must be written, or…
    write: bool,
    /// …deleted.
    delete: bool,
}

impl Work {
    fn file(&mut self) -> Result<&mut Remembered> {
        self.always.as_mut().map_err(|e| bad(CMD, e.clone()))
    }

    /// The remembered preferences that count.
    fn in_use(&self) -> &[Preference] {
        self.always.as_ref().ok().filter(|f| f.remember).map(|f| f.preferences.as_slice()).unwrap_or_default()
    }

    fn remember(&mut self, on: bool) -> Result<()> {
        let f = self.file()?;
        if f.remember != on {
            f.remember = on;
            self.write = true;
        }
        Ok(())
    }

    /// Take out what `id` names; how many went.
    fn forget(&mut self, id: &str) -> Result<usize> {
        if id == "all" {
            let kept = self.always.as_ref().map_or(0, |f| f.preferences.len());
            let n = self.project.len() + kept;
            self.project.clear();
            // while remembering stays on, an empty file says so; otherwise there is nothing left to keep
            let on = self.always.as_ref().is_ok_and(|f| f.remember);
            (self.write, self.delete) = (on, !on);
            self.always = Ok(Remembered { remember: on, next: self.always.as_ref().map_or(0, |f| f.next), ..Default::default() });
            return Ok(n);
        }
        self.take(id).map(|_| 1)
    }

    /// Remove `id` and return it with where it was.
    fn take(&mut self, id: &str) -> Result<(Preference, Scope, usize)> {
        if let Some(i) = self.project.iter().position(|p| p.id == id) {
            return Ok((self.project.remove(i), Scope::Project, i));
        }
        let f = self.file()?;
        let i = f.preferences.iter().position(|p| p.id == id).ok_or_else(|| bad(CMD, format!("no preference `{}`: {{}} lists them", short(id, 40))))?;
        let p = f.preferences.remove(i);
        self.write = true;
        Ok((p, Scope::Always, i))
    }

    /// Keep `p` in `scope`, at `at` when it was there before. Its id, empty for a new one of the
    /// project (the notebook gives it).
    fn put(&mut self, mut p: Preference, scope: Scope, at: Option<usize>) -> Result<String> {
        self.check(&p, scope)?;
        if scope == Scope::Project {
            let id = p.id.clone();
            self.project.insert(at.unwrap_or(self.project.len()).min(self.project.len()), p);
            return Ok(id);
        }
        let f = self.file()?;
        if p.id.is_empty() {
            f.next = f.next.checked_add(1).ok_or_else(|| bad(CMD, "no more preferences can be numbered"))?;
            p.id = format!("a{}", f.next);
        }
        let id = p.id.clone();
        f.preferences.insert(at.unwrap_or(f.preferences.len()).min(f.preferences.len()), p);
        self.write = true;
        Ok(id)
    }

    fn check(&self, p: &Preference, scope: Scope) -> Result<()> {
        if p.origin == Origin::Inferred && p.why.is_empty() {
            return Err(bad(CMD, "an inferred preference needs `why`: what it was worked out from"));
        }
        if scope == Scope::Always {
            if let Err(e) = &self.always {
                return Err(bad(CMD, e.clone()));
            }
            if !self.always.as_ref().is_ok_and(|f| f.remember) {
                return Err(bad(
                    CMD,
                    "remembering between projects is off. Ask the person; if they agree, send {\"remember\":true} first. Without it, use \"scope\":\"project\"",
                ));
            }
            if p.origin == Origin::Inferred && !p.confirmed {
                return Err(bad(CMD, "a guess is not kept for every project: ask the person, then send \"confirmed\":true, or keep it in this project"));
            }
            for (key, t) in [("prefer", &p.prefer), ("avoid", &p.avoid), ("why", &p.why)] {
                if let Some(what) = unfit(t) {
                    return Err(bad(CMD, format!("`{key}` holds {what}: what is kept for every project is a plain sentence about taste. Reword it")));
                }
            }
        }
        let there = if scope == Scope::Always { self.in_use() } else { &self.project };
        if there.len() >= MAX_KEPT {
            return Err(bad(CMD, format!("{MAX_KEPT} preferences are kept already: forget or change some")));
        }
        if p.origin == Origin::Inferred
            && let Some(o) = self.project.iter().chain(self.in_use()).find(|o| o.origin == Origin::Stated && opposite(p, o))
        {
            return Err(bad(CMD, format!("the person stated the opposite (`{}`): a guess does not outrank it. Ask them if it changed", o.id)));
        }
        if let Some(o) = there.iter().find(|o| o.about == p.about && same(&o.prefer, &p.prefer) && (same(&o.avoid, &p.avoid) || o.avoid == p.avoid)) {
            return Err(bad(CMD, format!("that is noted already as `{}`: use `change` to alter it", o.id)));
        }
        Ok(())
    }
}

/// Endings of file names a sentence about taste has no use for.
const FILE_ENDINGS: &[&str] = &[
    "mp4", "mov", "m4v", "mkv", "webm", "avi", "mxf", "mts", "m2ts", "braw", "r3d", "wav", "mp3", "aac", "m4a", "flac", "aif", "aiff", "ogg", "jpg", "jpeg",
    "png", "heic", "tif", "tiff", "dng", "fcproj", "prproj",
];

/// What in `t` does not belong in a file that outlives the project: a path, a file name, an
/// address, or data (a voice or face print, a key) rather than words.
fn unfit(t: &str) -> Option<&'static str> {
    let mut numbers = 0;
    for w in t.split_whitespace() {
        let w = w.trim_matches(|c: char| !c.is_alphanumeric() && !matches!(c, '/' | '\\' | '~'));
        let rooted = w.strip_prefix('/').is_some_and(|r| r.starts_with(char::is_alphanumeric));
        if rooted || w.contains("://") || w.contains('\\') || w.starts_with("~/") || w.contains(":/") {
            return Some("a path or link");
        }
        if w.rsplit_once('.').is_some_and(|(stem, end)| !stem.is_empty() && FILE_ENDINGS.contains(&end.to_ascii_lowercase().as_str())) {
            return Some("a file name");
        }
        if w.split_once('@').is_some_and(|(a, b)| !a.is_empty() && b.contains('.')) {
            return Some("an address");
        }
        numbers += usize::from(w.parse::<f64>().is_ok());
        if numbers > 12 || (w.len() > 80 && w.is_ascii()) {
            return Some("data");
        }
    }
    None
}

const FIELDS: &[&str] = &["about", "prefer", "avoid", "origin", "why", "scope", "confirmed"];

/// An object under `key`.
fn object_p<'a>(p: &'a Value, key: &str) -> Result<Option<&'a Value>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(o @ Value::Object(_)) => Ok(Some(o)),
        Some(_) => Err(bad(CMD, format!("`{key}` must be an object"))),
    }
}

/// `was` with the fields `o` gives.
fn read_onto(o: &Value, was: Preference) -> Result<Preference> {
    let text = |key: &str, old: String| text_p(o, key, MAX_TEXT, CMD).map(|t| t.unwrap_or(old));
    let p = Preference {
        id: was.id,
        about: pick(o, "about", SUBJECTS, CMD)?.unwrap_or(was.about),
        prefer: text("prefer", was.prefer)?,
        avoid: text("avoid", was.avoid)?,
        origin: pick(o, "origin", ORIGINS, CMD)?.unwrap_or(was.origin),
        confirmed: flag_p(o, "confirmed", was.confirmed, CMD)?,
        why: text("why", was.why)?,
    };
    if p.prefer.is_empty() {
        return Err(bad(CMD, "need `prefer`: what the person would rather have, in a sentence"));
    }
    Ok(p)
}

fn change(w: &mut Work, o: &Value) -> Result<String> {
    let keys: Vec<&str> = FIELDS.iter().copied().chain(["id"]).collect();
    only(o, &keys, CMD)?;
    let id = text_p(o, "id", 40, CMD)?.filter(|i| !i.is_empty()).ok_or_else(|| bad(CMD, "`change` needs `id`"))?;
    let (was, from, at) = w.take(&id)?;
    let said = pick(o, "origin", ORIGINS, CMD)?;
    if was.origin == Origin::Stated && said != Some(Origin::Stated) {
        return Err(bad(CMD, format!("`{id}` is what the person stated: only they change it. If they did, send \"origin\":\"stated\"")));
    }
    let words = ["prefer", "avoid", "about"].iter().any(|k| o.get(k).is_some_and(|v| !v.is_null()));
    let agreed = was.confirmed && !words;
    let mut p = read_onto(o, Preference { confirmed: agreed, ..was })?;
    let to = pick(o, "scope", SCOPES, CMD)?.unwrap_or(from);
    if to != from {
        p.id = String::new();
    }
    w.put(p, to, (to == from).then_some(at))
}

fn forget_p(p: &Value) -> Result<Option<String>> {
    Ok(match text_p(p, "forget", 40, CMD)? {
        Some(t) if t.is_empty() => return Err(bad(CMD, "`forget` must be a preference's id, or \"all\"")),
        t => t,
    })
}

fn taste(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["add", "change", "forget", "remember"], CMD)?;
    let (add, alter, forget) = (object_p(p, "add")?, object_p(p, "change")?, forget_p(p)?);
    let remember = p.get("remember").is_some_and(|v| !v.is_null()).then(|| flag_p(p, "remember", false, CMD)).transpose()?;
    if add.is_none() && alter.is_none() && forget.is_none() && remember.is_none() {
        return Ok(guided(s, listing(s)));
    }
    let path = file_path(s);
    if remember == Some(true) && path.is_none() {
        return Err(bad(CMD, "this session has no data folder, so nothing can be remembered between projects; use \"scope\":\"project\""));
    }
    let project = book(s).map(|b| b.taste.clone()).unwrap_or_default();
    let before = project.clone();
    let read = path.as_deref().map_or(Ok(None), read_file);
    let mut w = Work { project, always: read.map(Option::unwrap_or_default), write: false, delete: false };
    let mut done = Map::new();
    // an unreadable file can still be thrown away, so that is looked at before anything reads it
    let all = forget.as_deref() == Some("all");
    if let Some(on) = remember.filter(|_| !all || w.always.is_ok()) {
        w.remember(on)?;
    }
    if let Some(id) = &forget {
        done.insert("forgot".into(), json!(w.forget(id)?));
    }
    if let Some(on) = remember {
        w.remember(on)?;
    }
    if let Some(o) = alter {
        done.insert("changed".into(), json!(change(&mut w, o)?));
    }
    if let Some(o) = add {
        only(o, FIELDS, CMD)?;
        let new = read_onto(o, Preference::default())?;
        let scope = pick(o, "scope", SCOPES, CMD)?.unwrap_or(Scope::Project);
        done.insert("added".into(), json!(w.put(new, scope, None)?));
    }
    store(s, w, path.as_deref(), &before, &mut done)?;
    if remember == Some(false) && !all {
        done.insert("remembering".into(), json!("off from now on; what was remembered is kept unused until {\"forget\":\"all\"}"));
    }
    if done.contains_key("forgot") {
        done.insert("forgotten".into(), json!("gone from the project as it is now and from Filmagic's data folder; earlier saves and auto-saves of the project may still hold it until they are replaced"));
    }
    let mut out = listing(s);
    if let Some(o) = out.as_object_mut() {
        o.extend(done);
    }
    Ok(guided(s, out))
}

/// Write what changed: the file first, since only that can fail.
fn store(s: &mut Session, w: Work, path: Option<&Path>, before: &[Preference], done: &mut Map<String, Value>) -> Result<()> {
    if let Some(path) = path {
        match &w.always {
            Ok(f) if w.write => write_file(path, f)?,
            Ok(_) if w.delete => delete_file(path)?,
            _ => {}
        }
    }
    if w.project == before {
        return Ok(());
    }
    s.note(|b| {
        b.taste = w.project;
        // New ones get their id here. The one `change` moved in stands before the one `add` made.
        for i in 0..b.taste.len() {
            if b.taste.get(i).is_some_and(|p| p.id.is_empty()) {
                let id = b.fresh("t");
                if let Some(key) = ["changed", "added"].into_iter().find(|k| done.get(*k).and_then(Value::as_str) == Some("")) {
                    done.insert(key.into(), json!(id));
                }
                if let Some(p) = b.taste.get_mut(i) {
                    p.id = id;
                }
            }
        }
        Ok(())
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::media_test_util::tmp_dir;

    /// A session whose data folder is `dir`.
    fn at(dir: &Path) -> Session {
        Session { prefs_path: Some(dir.join("preferences.json")), ..Session::default() }
    }

    fn run(s: &mut Session, p: Value) -> Value {
        s.execute(CMD, p).unwrap()
    }

    fn err(s: &mut Session, p: Value) -> String {
        s.execute(CMD, p).unwrap_err().to_string()
    }

    fn ids(v: &Value) -> Vec<&str> {
        v["preferences"].as_array().unwrap().iter().map(|p| p["id"].as_str().unwrap()).collect()
    }

    #[test]
    fn nothing_is_written_until_the_person_says_so() {
        let dir = tmp_dir("taste-off");
        let mut s = at(&dir);
        let r = run(&mut s, json!({}));
        assert_eq!((r["remember"].as_bool(), r["preferences"].as_array().map(Vec::len)), (Some(false), Some(0)));
        let r = run(&mut s, json!({"add": {"about": "music", "prefer": "no music under speech", "origin": "stated"}}));
        assert_eq!(r["added"], "t1", "{r}");
        assert_eq!(r["preferences"][0]["scope"], "project");
        let e = err(&mut s, json!({"add": {"prefer": "slow openings", "origin": "stated", "scope": "always"}}));
        assert!(e.contains("off"), "{e}");
        run(&mut s, json!({"remember": false}));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "no file at all");
        // without a data folder there is nowhere to remember
        assert!(err(&mut Session::default(), json!({"remember": true})).contains("data folder"));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn what_is_remembered_reaches_the_next_project_and_forgetting_removes_it() {
        let dir = tmp_dir("taste-on");
        let mut s = at(&dir);
        let r = run(&mut s, json!({"remember": true, "add": {"about": "pace", "prefer": "let shots breathe", "origin": "stated", "scope": "always"}}));
        assert_eq!((r["added"].as_str(), r["remember"].as_bool()), (Some("a1"), Some(true)), "{r}");
        let mut t = at(&dir);
        assert_eq!(relevant(&t).len(), 1);
        // off: kept, unused, and said so
        let r = run(&mut t, json!({"remember": false}));
        assert!(relevant(&t).is_empty());
        assert_eq!(r["keptUnused"]["preferences"][0]["id"], "a1", "{r}");
        run(&mut t, json!({"remember": true}));
        run(&mut t, json!({"add": {"prefer": "natural wind", "origin": "stated", "scope": "always"}}));
        let r = run(&mut t, json!({"forget": "a1"}));
        assert_eq!(ids(&r), ["a2"]);
        assert!(!std::fs::read_to_string(dir.join(FILE)).unwrap().contains("breathe"));
        run(&mut t, json!({"add": {"prefer": "here only", "origin": "stated"}}));
        let r = run(&mut t, json!({"forget": "all"}));
        assert_eq!((r["forgot"].as_u64(), r["remember"].as_bool()), (Some(2), Some(true)), "{r}");
        assert!(!std::fs::read_to_string(dir.join(FILE)).unwrap().contains("wind"));
        assert!(t.project.editorial.as_ref().unwrap().taste.is_empty());
        assert!(t.journal.is_empty(), "the journal would keep the words");
        run(&mut t, json!({"remember": false, "forget": "all"}));
        assert!(!dir.join(FILE).exists());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_guess_never_outranks_what_was_said() {
        let dir = tmp_dir("taste-origin");
        let mut s = at(&dir);
        run(&mut s, json!({"remember": true}));
        // a guess first, then the person says the opposite: the guess is set aside
        run(&mut s, json!({"add": {"about": "effects", "prefer": "Slow  motion", "why": "kept it twice"}}));
        run(&mut s, json!({"add": {"about": "titles", "prefer": "few titles", "why": "deleted three"}}));
        let r = run(&mut s, json!({"add": {"about": "effects", "prefer": "real speed", "avoid": "slow motion", "origin": "stated", "why": "their words"}}));
        assert_eq!(ids(&r), ["t3", "t2"], "stated first: {r}");
        assert_eq!((&r["overruled"][0]["id"], &r["overruled"][0]["overruledBy"]), (&json!("t1"), &json!("t3")));
        // a guess against a statement is refused, and cannot rewrite one
        assert!(err(&mut s, json!({"add": {"about": "effects", "prefer": "slow motion", "why": "x"}})).contains("opposite"));
        assert!(err(&mut s, json!({"change": {"id": "t3", "prefer": "anything"}})).contains("stated"));
        assert!(err(&mut s, json!({"change": {"id": "t3", "prefer": "anything", "origin": "inferred"}})).contains("stated"));
        assert!(err(&mut s, json!({"add": {"prefer": "no reason given"}})).contains("why"));
        // for every project only once confirmed; new words need a new yes
        let guess = json!({"about": "music", "prefer": "sparse piano", "why": "chose it", "scope": "always"});
        assert!(err(&mut s, json!({"add": guess})).contains("confirmed"));
        let mut yes = guess.clone();
        yes["confirmed"] = json!(true);
        let r = run(&mut s, json!({"add": yes}));
        assert_eq!(r["preferences"].as_array().unwrap().last().unwrap()["origin"], "inferred", "still marked as a guess");
        assert!(err(&mut s, json!({"change": {"id": "a1", "prefer": "loud brass"}})).contains("confirmed"));
        // moving one from the project to every project gives it an id there
        let r = run(&mut s, json!({"change": {"id": "t3", "origin": "stated", "scope": "always"}}));
        assert_eq!(r["changed"], "a2", "{r}");
        assert_eq!(ids(&r), ["a2", "t2", "a1"]);
        let r = run(&mut s, json!({"change": {"id": "a2", "origin": "stated", "scope": "project"}, "add": {"prefer": "new", "origin": "stated"}}));
        assert_eq!((r["changed"].as_str(), r["added"].as_str()), (Some("t4"), Some("t5")), "{r}");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_file_that_cannot_be_read_is_reported_and_left_alone() {
        let dir = tmp_dir("taste-corrupt");
        let path = dir.join(FILE);
        let entry = |id: &str| json!({"id": id, "prefer": "x"});
        let file = |v: Value| serde_json::to_vec(&v).unwrap();
        for (bytes, says) in [
            (b"{\"format\": \"filmagic-taste\", ".to_vec(), "damaged"),
            (b"[]".to_vec(), "damaged"),
            (file(json!({"format": "filmagic-taste", "version": 2, "secretWords": 1})), "newer"),
            (file(json!({"format": "filmagic-taste", "version": 1, "remember": true, "next": 1, "preferences": [entry("a1"), entry("a1")]})), "damaged"),
            (file(json!({"format": "filmagic-taste", "version": 1, "remember": true, "next": 0, "preferences": [entry("a4")]})), "damaged"),
            (file(json!({"format": "filmagic-taste", "version": 1, "remember": true, "next": 1, "preferences": vec![entry("a1"); 500]})), "damaged"),
        ] {
            std::fs::write(&path, &bytes).unwrap();
            let mut s = at(&dir);
            let r = run(&mut s, json!({}));
            assert!(r["warnings"][0].as_str().unwrap().contains(says), "{r}");
            for p in [json!({"remember": true}), json!({"remember": false}), json!({"add": {"prefer": "y", "origin": "stated", "scope": "always"}})] {
                let e = err(&mut s, p);
                assert!(e.contains(says) && !e.contains(&*dir.to_string_lossy()), "{e}");
            }
            // the project's own still work, and the file is as it was
            run(&mut s, json!({"add": {"prefer": "y", "origin": "stated"}}));
            assert_eq!(relevant(&s).len(), 1);
            assert_eq!(std::fs::read(&path).unwrap(), bytes);
        }
        let mut s = at(&dir);
        run(&mut s, json!({"forget": "all", "remember": true}));
        assert_eq!(parse(&std::fs::read(&path).unwrap()).unwrap(), Remembered { remember: true, ..Default::default() });
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn undo_and_a_saved_project_keep_preferences() {
        let mut s = Session::default();
        s.execute("file.openDemoProject", json!({})).unwrap();
        s.execute("sequence.addTracks", json!({"video": 1, "audio": 0})).unwrap();
        let steps = s.history.undo.len();
        run(&mut s, json!({"add": {"about": "language", "prefer": "phụ đề tiếng Việt", "origin": "stated"}}));
        assert_eq!(s.history.undo.len(), steps, "a note is no edit");
        s.execute("edit.undo", json!({})).unwrap();
        assert_eq!(relevant(&s).len(), 1);
        s.execute("edit.redo", json!({})).unwrap();
        assert_eq!(relevant(&s)[0]["prefer"], "phụ đề tiếng Việt");
        let back = filmagic_format::decode(&filmagic_format::encode(&s.project, false)).unwrap().project;
        assert_eq!(back.editorial, s.project.editorial);
        // forgotten, undo does not bring it back
        run(&mut s, json!({"forget": "t1"}));
        s.execute("edit.undo", json!({})).unwrap();
        assert!(relevant(&s).is_empty());
    }

    #[test]
    fn hostile_calls_are_refused_and_change_nothing() {
        let dir = tmp_dir("taste-hostile");
        let mut s = at(&dir);
        run(&mut s, json!({"remember": true}));
        let before = std::fs::read(dir.join(FILE)).unwrap();
        let always = |t: &str| json!({"add": {"prefer": t, "origin": "stated", "scope": "always"}});
        let mut cases = vec![
            json!([]),
            json!({"ad": {}}),
            json!({"add": 3}),
            json!({"add": {}}),
            json!({"add": {"prefer": "  "}}),
            json!({"add": {"prefer": "x".repeat(401), "origin": "stated"}}),
            json!({"add": {"prefer": "a\u{0}b", "origin": "stated"}}),
            json!({"add": {"prefer": "x", "origin": "told", "why": "y"}}),
            json!({"add": {"prefer": "x", "about": "politics", "origin": "stated"}}),
            json!({"add": {"prefer": "x", "voiceprint": [1, 2]}}),
            json!({"change": {"prefer": "x"}}),
            json!({"change": {"id": "t99", "prefer": "x"}}),
            json!({"forget": ""}),
            json!({"forget": "t99"}),
            json!({"forget": 1}),
            json!({"remember": "yes"}),
            // one bad part refuses the whole call
            json!({"add": {"prefer": "fine", "origin": "stated"}, "forget": "t99"}),
        ];
        let print = (0..20).map(|i| format!("0.{i}")).collect::<Vec<_>>().join(" ");
        cases.extend(
            [
                "like /home/me/wedding",
                "as in C:\\films\\a",
                "see https://example.org/x",
                "like IMG_0012.MOV",
                "ask ann@example.org",
                "~/film",
                &print,
                &"f".repeat(90),
            ]
            .map(always),
        );
        for p in cases {
            let r = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| s.execute(CMD, p.clone())));
            assert!(r.expect("no panic").is_err(), "accepted {p}");
        }
        assert!(s.project.editorial.is_none());
        assert_eq!(std::fs::read(dir.join(FILE)).unwrap(), before);
        // ordinary words with slashes, numbers and dots are words
        run(&mut s, always("9:16 and/or 1:1, 24/7 energy... about 2.5 s a shot, Mr. T/B"));
        for i in 0..MAX_KEPT {
            run(&mut s, json!({"add": {"prefer": format!("n {i}"), "origin": "stated"}}));
        }
        assert!(err(&mut s, json!({"add": {"prefer": "one more", "origin": "stated"}})).contains("already"));
        assert_eq!(relevant(&s).len(), MAX_LISTED);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn a_damaged_file_never_panics() {
        let f = Remembered {
            remember: true,
            next: 2,
            preferences: vec![
                Preference { id: "a1".into(), prefer: "ấm áp".into(), ..Default::default() },
                Preference { id: "a2".into(), prefer: "b".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let good = serde_json::to_vec(&f).unwrap();
        assert_eq!(parse(&good).unwrap(), f);
        for i in 0..good.len() {
            for flip in [0x01u8, 0x20, 0x80, 0xff] {
                let mut b = good.clone();
                b[i] ^= flip;
                assert!(std::panic::catch_unwind(|| (parse(&b).is_ok(), parse(&b[..i]).is_ok())).is_ok(), "byte {i} ^ {flip}");
            }
        }
    }
}
