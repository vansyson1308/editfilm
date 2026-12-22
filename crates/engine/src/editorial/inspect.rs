//! `editorial.inspect`: what can be measured about the footage, from the whole project down to a
//! few seconds, so that whoever edits knows where to look.
//!
//! - **`{}`** lists all footage from what the project already knows. No media is read.
//! - **`{item}`** maps one item: how loud it is, where speech is, how much the picture moves, how
//!   light and how detailed it is. Neighbours that measure alike are one *stretch*; `lookAt` names
//!   the few places where something changes, with the calls that show them.
//! - **`{item, fromSeconds, toSeconds}`** maps a part of it, finer.
//!
//! These are numbers, not understanding: every answer says so and sends the reader to look.
//!
//! **Cost.** The picture is sampled at most [`MOST_COARSE`] times an item (two seconds apart or
//! more past a minute and a half), each sample one seek and a frame a moment later for movement;
//! an attached proxy is read instead of the original. What a seek costs is up to the file, so a
//! sample takes the key frame of its stretch where there is one. Sound is read whole up to an hour an item,
//! in equal parts of every half minute beyond that. Work is cut into chunks (eight samples, half a
//! minute of sound) kept in a bounded cache under what the media *is* ([`Footage::key`]): a file
//! that changes on disk loses its own chunks and nothing else, and no edit, rename or title loses
//! any. A cancelled job keeps its finished chunks, so asking again goes on from there. At most
//! [`WORKERS`] items are read at a time, the others wait their turn. Without threads (the web
//! build) a call works for [`SLICE`] and answers what it has; the same call goes on.

use std::collections::{BTreeMap, HashMap, VecDeque};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use filmagic_audio_dsp::speech::{SpeechDetector, SpeechParams};
use filmagic_export::Progress;
use filmagic_media::{FrameRequest, MediaInfo, MediaKind, SharedSource};
use filmagic_project::{ItemKind, MediaRef, Transcript};
use filmagic_render::highlights::{AUDIO_RATE, luma_grid};
use filmagic_time::{FrameRate, TICKS_PER_SECOND};
use web_time::Instant;

use super::{
    CommandSpec, ItemId, Map, Result, Session, Tick, Value, bad, book, flag_p, fnv, footage, guided, json, only, page, round3, secs, short, spec, stamp,
    suggest,
};
use crate::EngineError;

const CMD: &str = "editorial.inspect";
const NOTE: &str = "measured, not understood: Filmagic has not watched or listened to this. Look at the places that matter (story.board), then write down what is there with editorial.annotate";
/// Frames sampled of a whole item, and of a part of one, at most.
const MOST_COARSE: i64 = 300;
const MOST_FINE: i64 = 96;
/// Milliseconds between samples: the first that keeps within the counts above is used.
const STEPS_MS: [i64; 13] = [100, 250, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000, 60_000, 120_000, 300_000, 600_000];
/// Longest stretch of media one call maps.
const MOST_SECONDS: i64 = 12 * 3600;
/// Samples in one chunk of picture.
const LOOKS: i64 = 8;
/// Seconds in one chunk of sound.
const WINDOW: i64 = 30;
/// Sound read of one item at most, by reading only the start of every window.
const MOST_SOUND: i64 = 3600;
/// Level readings a second.
const BINS: i64 = 4;
/// Movement is the change from a sampled frame to one this much later.
const MOMENT: Tick = Tick(TICKS_PER_SECOND / 8);
/// Longest side of the frames measured.
const SIDE: f32 = 480.0;
const THUMB: (usize, usize) = (16, 9);
const MOST_STRETCHES: usize = 40;
const MOST_LOOK_AT: usize = 6;
const SILENT_DB: f32 = -60.0;
/// The cache: enough for some two hundred whole items.
const CACHE_BYTES: usize = 32 * 1024 * 1024;
const WORKERS: usize = 2;
const MOST_WAITING: usize = 32;
/// How long a call waits for its own job before it answers `running`.
const PATIENCE: Duration = Duration::from_millis(250);
/// How long a call works where there are no threads.
const SLICE: Duration = Duration::from_secs(3);
const RESULTS: usize = 16;

pub(super) fn commands() -> Vec<CommandSpec> {
    vec![spec(
        CMD,
        "Inspect Footage",
        r#"{} -> all footage at a glance, no media read ("limit":n=50,"offset":n=0) | {"item":id} -> a map of it | {"item":id,"fromSeconds":f64,"toSeconds":f64} -> a finer map of that part (media seconds); "wait":bool=false (else long work answers {job,status:"running",resultCommand}) | {"job":id} -> {stretches:[{fromSeconds,toSeconds,sound,db,speech?,picture?,motion?,light?,soft?,sourceCuts?}],lookAt:[{fromSeconds,toSeconds,why,next}]} (measurements only: look before judging)"#,
        inspect,
        false,
    )]
}

// ---------- jobs, shared with editorial.music ----------

/// The jobs of one command: `A` is what was asked, `T` what the work yields.
pub(super) struct Jobs<A, T> {
    pending: Vec<Pending<A, T>>,
    results: VecDeque<(u64, Value)>,
}

struct Pending<A, T> {
    job: u64,
    ask: A,
    out: Arc<Mutex<Option<T>>>,
    /// `Session::document_epoch` when it started: another project since, and its ids mean nothing.
    epoch: u64,
}

impl<A, T> Default for Jobs<A, T> {
    fn default() -> Self {
        Jobs { pending: Vec::new(), results: VecDeque::new() }
    }
}

/// What makes one command's jobs its own.
pub(super) struct Line<A, T> {
    pub cmd: &'static str,
    pub label: &'static str,
    pub jobs: fn(&mut Session) -> &mut Jobs<A, T>,
    /// The answer, from what was asked and found.
    pub report: fn(&mut Session, &A, T) -> Value,
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

pub(super) fn say(p: &Progress, text: String) {
    *lock(&p.status) = text;
}

/// Why work ended early because of `jobs.cancel`.
pub(super) const STOPPED: &str = "stopped";

pub(super) fn cancelled(p: &Progress) -> bool {
    p.cancel.load(Ordering::Relaxed)
}

impl<A: PartialEq + 'static, T: Send + 'static> Line<A, T> {
    /// Run `work` as a job and answer: the result when it is done at once (or `wait`), else
    /// `running` with the call that reads it.
    pub fn start(
        &self,
        s: &mut Session,
        ask: A,
        total: u64,
        wait: bool,
        work: impl FnOnce(&Progress) -> std::result::Result<T, String> + Send + 'static,
    ) -> Result<Value> {
        self.poll(s);
        // the same question again while it is being worked on: the same job
        let same = (self.jobs)(s).pending.iter().find(|p| p.ask == ask).map(|p| p.job);
        if let Some(job) = same.filter(|j| s.jobs.iter().any(|x| x.id == *j && !cancelled(&x.progress))) {
            return Ok(self.running(job));
        }
        if (self.jobs)(s).pending.len() >= MOST_WAITING {
            return Err(bad(self.cmd, format!("{MOST_WAITING} analyses are running or waiting already: poll jobs.list and ask again when some have finished")));
        }
        let id = s.next_job_id();
        let job = crate::Job { id, label: self.label.into(), progress: Default::default(), result: Default::default() };
        job.progress.total.store(total.max(1), Ordering::Relaxed);
        let out: Arc<Mutex<Option<T>>> = Arc::default();
        let (prog, res, slot) = (job.progress.clone(), job.result.clone(), out.clone());
        let run = move || {
            let t0 = Instant::now();
            let r = work(&prog);
            let (secs, done) = (t0.elapsed().as_secs_f64(), prog.done.load(Ordering::Relaxed));
            let r = r.map(|t| {
                *lock(&slot) = Some(t);
                say(&prog, format!("Done in {secs:.1} s"));
                filmagic_export::Report { frames: done, seconds: secs, ..Default::default() }
            });
            if r.is_err() {
                say(&prog, "Stopped: what was read so far is kept".into());
            }
            *lock(&res) = Some(r);
            prog.finished.store(true, Ordering::Relaxed);
        };
        let run = crate::export_tools::guard_job(job.progress.clone(), job.result.clone(), run);
        let finished = job.progress.clone();
        s.jobs.push(job);
        let epoch = s.document_epoch;
        (self.jobs)(s).pending.push(Pending { job: id, ask, out, epoch });
        if wait || !crate::source_cuts::background_threads() {
            run();
        } else {
            std::thread::Builder::new().name("filmagic-editorial".into()).spawn(run).map_err(|e| EngineError::Other(e.to_string()))?;
            let t0 = Instant::now();
            while !finished.finished.load(Ordering::Relaxed) {
                if t0.elapsed() >= PATIENCE {
                    return Ok(self.running(id));
                }
                std::thread::sleep(Duration::from_millis(4));
            }
        }
        let r = self.answer(s, id)?;
        match r.get("status").and_then(Value::as_str) {
            Some("failed") => Err(EngineError::Other(format!("{}: {}", self.cmd, r["error"].as_str().unwrap_or("it failed")))),
            _ => Ok(r),
        }
    }

    fn running(&self, id: u64) -> Value {
        json!({
            "job": id,
            "status": "running",
            "poll": "jobs.list",
            "cancel": "jobs.cancel",
            "resultCommand": {"command": self.cmd, "params": {"job": id}},
        })
    }

    /// The answer of job `id`, or how far it is.
    pub fn answer(&self, s: &mut Session, id: u64) -> Result<Value> {
        self.poll(s);
        if let Some(r) = (self.jobs)(s).results.iter().find(|r| r.0 == id).map(|r| r.1.clone()) {
            return Ok(r);
        }
        if (self.jobs)(s).pending.iter().any(|p| p.job == id) {
            let mut r = self.running(id);
            if let Some(j) = s.jobs.iter().find(|j| j.id == id).map(crate::Job::to_json) {
                r["progress"] = json!(round3(j["progress"].as_f64().unwrap_or(0.0)));
                r["etaSeconds"] = j["etaSeconds"].clone();
                r["doing"] = j["status"].clone();
            }
            return Ok(r);
        }
        Err(bad(self.cmd, format!("no {} job {id} (the answers of the last {RESULTS} are kept); ask for the item again: what was read is kept", self.cmd)))
    }

    /// Turn finished jobs into answers.
    pub fn poll(&self, s: &mut Session) {
        let mut i = 0;
        while let Some(p) = (self.jobs)(s).pending.get(i) {
            let (id, epoch) = (p.job, p.epoch);
            let job = s.jobs.iter().find(|j| j.id == id);
            if job.is_some_and(|j| !j.progress.finished.load(Ordering::Relaxed)) {
                i += 1;
                continue;
            }
            let why = job.and_then(|j| lock(&j.result).clone()).and_then(std::result::Result::err);
            let pj = (self.jobs)(s).pending.remove(i);
            let got = lock(&pj.out).take();
            let value = match (got, why) {
                _ if epoch != s.document_epoch => json!({"job": id, "status": "failed", "error": "the project was closed or replaced meanwhile"}),
                (Some(t), _) => (self.report)(s, &pj.ask, t),
                (None, Some(e)) if e == STOPPED => {
                    json!({"job": id, "status": "cancelled", "error": "stopped; the parts that were finished are kept, and the same call goes on from there"})
                }
                (None, e) => json!({"job": id, "status": "failed", "error": e.unwrap_or_else(|| "it ended without a result".into())}),
            };
            let jobs = (self.jobs)(s);
            jobs.results.push_back((id, value));
            while jobs.results.len() > RESULTS {
                jobs.results.pop_front();
            }
        }
    }
}

pub(super) fn id_p(p: &Value, key: &str, cmd: &str) -> Result<Option<u64>> {
    match p.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => v.as_u64().map(Some).ok_or_else(|| bad(cmd, format!("`{key}` must be an id (a whole number)"))),
    }
}

/// `fromSeconds` and `toSeconds` within `lo..hi`, and whether either was given.
pub(super) fn range_p(p: &Value, lo: Tick, hi: Tick, cmd: &str) -> Result<(Tick, Tick, bool)> {
    let at = |key: &str| -> Result<Option<Tick>> {
        let x = crate::recipes::number(p, key, 0.0, 1e7, -1.0, cmd)?;
        Ok((x >= 0.0).then(|| Tick::from_seconds_f64(x)))
    };
    let (from, to) = (at("fromSeconds")?, at("toSeconds")?);
    let (a, b) = (from.map_or(lo, |t| t.clamp(lo, hi)), to.map_or(hi, |t| t.clamp(lo, hi)));
    if b <= a {
        return Err(bad(cmd, format!("nothing between `fromSeconds` and `toSeconds`: this footage runs from {} to {} s", secs(lo), secs(hi))));
    }
    Ok((a, b, from.is_some() || to.is_some()))
}

// ---------- the footage ----------

/// An item's media, as far as the project knows it.
pub(super) struct Footage {
    pub item: ItemId,
    pub root: ItemId,
    pub name: String,
    pub info: MediaInfo,
    /// The part of the media the item is.
    pub lo: Tick,
    pub hi: Tick,
    /// Where the media ends.
    end: Tick,
    rate: FrameRate,
    proxy: Option<String>,
    /// What the media is, wherever its file lies and whatever the item is called.
    pub key: u64,
}

impl Footage {
    pub fn of(s: &Session, item: ItemId, cmd: &str) -> Result<Footage> {
        let pi = s.project.item(item).ok_or_else(|| bad(cmd, format!("no project item {} (editorial.inspect {{}} lists the footage)", item.0)))?;
        let name = short(&pi.name, 80);
        if matches!(pi.kind, ItemKind::Sequence(_)) {
            return Err(bad(cmd, format!("`{name}` is a sequence, not footage: name the items it is cut from (editorial.inspect {{}} lists them)")));
        }
        let (root, m, range) = s.project.resolve_media(item).ok_or_else(|| bad(cmd, format!("`{name}` has no media behind it")))?;
        if m.offline {
            return Err(bad(cmd, format!("`{name}` was made offline: link it again (media.relink) first")));
        }
        let now = stamp(s, item);
        if now == 0 {
            return Err(bad(cmd, format!("the file of `{name}` is not there: find it with media.relink")));
        }
        let end = s.project.item(root).map_or(Tick::ZERO, |i| crate::commands::full_duration(s, i));
        let (lo, hi) = range.map_or((Tick::ZERO, end), |r| (r.start.max(Tick::ZERO), r.end().min(end)));
        if hi <= lo {
            return Err(bad(cmd, format!("`{name}` has no length")));
        }
        let proxy = m.proxy.as_ref().and_then(|r| if let MediaRef::File { path } = r { Some(path.clone()) } else { None });
        // two files can share size and time (unpacked from one archive): the item tells them apart
        let key = fnv(&[&root.0.to_le_bytes(), &now.to_le_bytes()]);
        Ok(Footage { item, root, name, info: m.info.clone(), lo, hi, end, rate: m.frame_rate().sane(), proxy, key })
    }

    /// The media opened for this work alone, so that it neither disturbs the monitors' decoder nor
    /// reads a file that was replaced since. Fails where the pool would show the offline slate.
    pub fn open(&self, s: &Session, cmd: &str) -> Result<SharedSource> {
        let no = |e: String| EngineError::Other(format!("{cmd}: `{}` cannot be read: {e}", self.name));
        let media = s.project.item(self.root).and_then(|i| i.as_media()).map(|m| &m.media);
        if let Some(MediaRef::File { path }) = media
            && self.info.kind != MediaKind::ImageSequence
            && !cfg!(target_arch = "wasm32")
        {
            let file = s.media.follow(path).map_err(|e| no(e.to_string()))?;
            return s.media.open_file(&file, &*s.services).map_err(|e| no(e.to_string()));
        }
        let src = s.source(self.root).ok_or_else(|| no("it has no media".into()))?;
        match s.media.offline_status(self.root) {
            Some(o) => Err(no(o.error)),
            None => Ok(src),
        }
    }

    /// The attached proxy, when it can be opened: the same picture for much less decoding.
    fn open_proxy(&self, s: &Session) -> Option<SharedSource> {
        let file = s.media.follow(self.proxy.as_ref()?).ok()?;
        s.media.open_file(&file, &*s.services).ok().filter(|p| p.info().has_video())
    }

    fn still(&self) -> bool {
        self.info.kind == MediaKind::Still
    }
}

// ---------- what is measured ----------

/// One level reading.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Bin {
    /// Mean level, dBFS.
    db: f32,
    peak: f32,
}

/// The sound of one window.
#[derive(Debug, Default)]
struct Sound {
    bins: Vec<Bin>,
    /// Where the speech detector hears speech, media seconds.
    speech: Vec<(f64, f64)>,
}

/// One sampled frame.
#[derive(Debug)]
struct Look {
    /// Mean brightness, 0 to 1.
    light: f32,
    /// Fine detail for the contrast there is; only means something next to other frames.
    detail: f32,
    /// Share of the picture that is different a moment later.
    motion: Option<f32>,
    /// The picture in 16×9 colours.
    thumb: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum Level {
    /// Seconds read of each window.
    Sound {
        read: i64,
    },
    Picture {
        step: Tick,
        proxy: bool,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct Key {
    media: u64,
    level: Level,
    chunk: i64,
}

#[derive(Clone)]
enum Part {
    Sound(Arc<Sound>),
    /// By sample; None where no frame could be read.
    Picture(Arc<Vec<Option<Look>>>),
}

impl Part {
    fn bytes(&self) -> usize {
        128 + match self {
            Part::Sound(s) => s.bins.len() * size_of::<Bin>() + s.speech.len() * 16,
            Part::Picture(p) => p.len() * (size_of::<Option<Look>>() + THUMB.0 * THUMB.1 * 3),
        }
    }
}

#[derive(Default)]
struct Cache {
    parts: HashMap<Key, (u64, Part)>,
    clock: u64,
    bytes: usize,
    /// Chunks measured so far, for tests: what was asked again must not be measured again.
    measured: u64,
}

impl Cache {
    fn get(&mut self, k: &Key) -> Option<Part> {
        self.clock += 1;
        let p = self.parts.get_mut(k)?;
        p.0 = self.clock;
        Some(p.1.clone())
    }

    fn put(&mut self, k: Key, p: Part) {
        self.clock += 1;
        self.measured += 1;
        self.bytes += p.bytes();
        if let Some(old) = self.parts.insert(k, (self.clock, p)) {
            self.bytes = self.bytes.saturating_sub(old.1.bytes());
        }
        if self.bytes <= CACHE_BYTES {
            return;
        }
        // drop what was used longest ago, a quarter at a time so that it does not sort at every put
        let mut order: Vec<(u64, Key)> = self.parts.iter().map(|(k, v)| (v.0, *k)).collect();
        order.sort_unstable_by_key(|o| o.0);
        for (_, k) in order {
            if self.bytes <= CACHE_BYTES / 4 * 3 {
                break;
            }
            if let Some(old) = self.parts.remove(&k) {
                self.bytes = self.bytes.saturating_sub(old.1.bytes());
            }
        }
    }
}

#[derive(Default)]
pub(super) struct State {
    cache: Arc<Mutex<Cache>>,
    /// Workers reading media now.
    live: Arc<AtomicUsize>,
    jobs: Jobs<Ask, Found>,
}

const LINE: Line<Ask, Found> = Line { cmd: CMD, label: "Inspect Footage", jobs: |s| &mut s.editorial.inspect.jobs, report };

pub(super) fn poll(s: &mut Session) {
    LINE.poll(s);
}

/// What one map needs measured.
#[derive(Clone, Debug, PartialEq)]
struct Ask {
    item: ItemId,
    media: u64,
    from: Tick,
    to: Tick,
    end: Tick,
    fine: bool,
    /// Between sampled frames, or between readings when there is no picture.
    step: Tick,
    moment: Tick,
    /// Seconds read of each window of sound; 0 without sound.
    read: i64,
    picture: bool,
    proxy: bool,
    /// The footage goes on past `to`, which is as far as one call goes.
    cut: bool,
}

/// What was measured, by chunk.
#[derive(Default)]
struct Found {
    sound: BTreeMap<i64, Arc<Sound>>,
    picture: BTreeMap<i64, Arc<Vec<Option<Look>>>>,
    /// Why some of it is missing.
    trouble: Vec<String>,
    complete: bool,
}

fn step_for(len: Tick, least_ms: i64, most: i64) -> Tick {
    let ms = |x: i64| Tick(TICKS_PER_SECOND / 1000 * x);
    let fits = STEPS_MS.iter().map(|x| ms(*x)).find(|t| *t >= ms(least_ms) && len.0 / t.0 < most);
    fits.unwrap_or_else(|| Tick((len.0 / most.max(1)).max(1)))
}

impl Ask {
    fn new(f: &Footage, from: Tick, to: Tick, part: bool) -> Ask {
        let most = Tick(TICKS_PER_SECOND * MOST_SECONDS);
        let whole = (f.hi - f.lo).min(most);
        let cut = to - from > most;
        let to = to.min(from + most);
        let least = if whole.seconds() <= 20.0 {
            500
        } else if whole.seconds() <= 90.0 {
            1000
        } else {
            2000
        };
        let coarse = step_for(whole, least, MOST_COARSE);
        let fine = part && to - from < whole;
        let frame = f.rate.frame_duration().max(Tick(1));
        let step = if f.still() {
            to.max(Tick(1))
        } else if fine {
            step_for(to - from, 100, MOST_FINE).max(frame).min(coarse)
        } else {
            coarse
        };
        let read = if fine { WINDOW } else { (MOST_SOUND * WINDOW / (whole.0 / TICKS_PER_SECOND).max(1)).clamp(2, WINDOW) };
        Ask {
            item: f.item,
            media: f.key,
            from,
            to,
            end: f.end,
            fine,
            step,
            moment: Tick(((MOMENT.0 / frame.0).max(1)).saturating_mul(frame.0)),
            read: if f.info.has_audio() { read } else { 0 },
            picture: f.info.has_video(),
            proxy: f.proxy.is_some(),
            cut,
        }
    }

    /// Samples within the range (the one before it when none is).
    fn samples(&self) -> std::ops::Range<i64> {
        let step = self.step.0.max(1);
        let (a, b) = (self.from.0.div_euclid(step) + i64::from(self.from.0.rem_euclid(step) != 0), (self.to.0 - 1).div_euclid(step) + 1);
        if a < b { a..b } else { b - 1..b }
    }

    fn windows(&self) -> std::ops::Range<i64> {
        let w = WINDOW * TICKS_PER_SECOND;
        if self.read == 0 { 0..0 } else { self.from.0.div_euclid(w)..(self.to.0 - 1).div_euclid(w) + 1 }
    }

    fn chunks(&self) -> std::ops::Range<i64> {
        let s = self.samples();
        if self.picture { s.start.div_euclid(LOOKS)..(s.end - 1).div_euclid(LOOKS) + 1 } else { 0..0 }
    }

    fn sound_key(&self, chunk: i64, read: i64) -> Key {
        Key { media: self.media, level: Level::Sound { read }, chunk }
    }

    fn picture_key(&self, chunk: i64) -> Key {
        Key { media: self.media, level: Level::Picture { step: self.step, proxy: self.proxy }, chunk }
    }

    /// What the cache has of it, and how many chunks it lacks.
    fn known(&self, cache: &mut Cache) -> (Found, u64) {
        let mut f = Found::default();
        let mut lacks = 0;
        for c in self.windows() {
            // sound read whole serves a map that would have read a part of it
            match cache.get(&self.sound_key(c, WINDOW)).or_else(|| cache.get(&self.sound_key(c, self.read))) {
                Some(Part::Sound(p)) => _ = f.sound.insert(c, p),
                _ => lacks += 1,
            }
        }
        for c in self.chunks() {
            match cache.get(&self.picture_key(c)) {
                Some(Part::Picture(p)) => _ = f.picture.insert(c, p),
                _ => lacks += 1,
            }
        }
        f.complete = lacks == 0;
        (f, lacks)
    }
}

/// A place among the [`WORKERS`]; given back when dropped, however the work ends.
struct Turn(Arc<AtomicUsize>);

impl Turn {
    fn take(live: &Arc<AtomicUsize>, p: &Progress) -> Option<Turn> {
        loop {
            if cancelled(p) {
                return None;
            }
            if live.fetch_update(Ordering::AcqRel, Ordering::Acquire, |n| (n < WORKERS).then_some(n + 1)).is_ok() {
                return Some(Turn(live.clone()));
            }
            say(p, "Waiting for another analysis to finish".into());
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Turn {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Reads what the cache lacks.
struct Reader {
    ask: Ask,
    cache: Arc<Mutex<Cache>>,
    sound: SharedSource,
    picture: SharedSource,
    /// Stop reading then (hosts without threads).
    until: Option<Instant>,
}

enum Halt {
    Stopped,
    OutOfTime,
}

impl Reader {
    fn go_on(&self, p: &Progress) -> std::result::Result<(), Halt> {
        if cancelled(p) {
            return Err(Halt::Stopped);
        }
        if self.until.is_some_and(|t| Instant::now() >= t) { Err(Halt::OutOfTime) } else { Ok(()) }
    }

    fn run(&self, p: &Progress) -> std::result::Result<Found, String> {
        let (mut found, _) = self.ask.known(&mut lock(&self.cache));
        let r = self.listen(&mut found, p).and_then(|()| self.watch(&mut found, p));
        match r {
            Err(Halt::Stopped) => return Err(STOPPED.into()),
            Err(Halt::OutOfTime) => {}
            Ok(()) => found.complete = true,
        }
        if found.sound.is_empty() && found.picture.is_empty() && !found.trouble.is_empty() {
            return Err(found.trouble.join("; "));
        }
        Ok(found)
    }

    fn listen(&self, found: &mut Found, p: &Progress) -> std::result::Result<(), Halt> {
        let all = self.ask.windows();
        let mut failed = 0;
        for c in all.clone().filter(|c| !found.sound.contains_key(c)).collect::<Vec<_>>() {
            say(p, format!("Listening: {} of {} s", (c - all.start) * WINDOW, (all.end - all.start) * WINDOW));
            match self.sound(c, p)? {
                Ok(s) => {
                    let s = Arc::new(s);
                    lock(&self.cache).put(self.ask.sound_key(c, self.ask.read), Part::Sound(s.clone()));
                    found.sound.insert(c, s);
                }
                Err(e) => {
                    failed += 1;
                    if failed == 1 {
                        found.trouble.push(format!("some of the sound could not be read (from {} s): {e}", c * WINDOW));
                    }
                    if failed >= 2 && found.sound.is_empty() {
                        break;
                    }
                }
            }
            p.done.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    /// One window of sound; the outer error is a halt, the inner one the media's.
    fn sound(&self, c: i64, p: &Progress) -> std::result::Result<std::result::Result<Sound, String>, Halt> {
        let rate = i64::from(AUDIO_RATE);
        let start = c.saturating_mul(WINDOW * rate);
        let end = start.saturating_add(self.ask.read * rate).min(self.ask.end.to_units_floor(rate));
        let bin = (rate / BINS) as usize;
        let mut out = Sound::default();
        let mut speech = SpeechDetector::new(f64::from(AUDIO_RATE), SpeechParams::default());
        let mut at = start;
        while at < end {
            self.go_on(p)?;
            let n = (end - at).min(5 * rate) as usize;
            let x = match self.sound.audio(at, n, AUDIO_RATE) {
                Ok(b) => crate::highlights::mono(&b.channels, n),
                Err(e) => return Ok(Err(short(&e.to_string(), 200))),
            };
            speech.process(&x);
            out.bins.extend(x.chunks(bin).map(|b| {
                let power = b.iter().map(|v| f64::from(*v).powi(2)).sum::<f64>() / b.len().max(1) as f64;
                let peak = b.iter().fold(0f32, |m, v| m.max(v.abs()));
                Bin { db: (10.0 * (power + 1e-12).log10()) as f32, peak: 20.0 * (peak + 1e-6).log10() }
            }));
            at += n as i64;
        }
        let off = (c * WINDOW) as f64;
        out.speech = speech.finish().segments.iter().map(|g| (g.start_s + off, g.end_s + off)).collect();
        Ok(Ok(out))
    }

    fn watch(&self, found: &mut Found, p: &Progress) -> std::result::Result<(), Halt> {
        let all = self.ask.chunks();
        let mut blind = 0;
        let mut error: Option<String> = None;
        for c in all.clone().filter(|c| !found.picture.contains_key(c)).collect::<Vec<_>>() {
            let mut looks = Vec::with_capacity(LOOKS as usize);
            for k in c * LOOKS..(c + 1) * LOOKS {
                let t = Tick(k.saturating_mul(self.ask.step.0));
                if t >= self.ask.end {
                    break;
                }
                self.go_on(p)?;
                say(p, format!("Watching: {} s", secs(t).round()));
                looks.push(self.look(t).map_err(|e| error.get_or_insert(format!("at {} s: {e}", secs(t)))).ok());
            }
            p.done.fetch_add(1, Ordering::Relaxed);
            // nothing seen may be a passing fault of the disk or network: it is not remembered
            if looks.iter().all(Option::is_none) {
                blind += 1;
                if blind >= 2 && found.picture.is_empty() {
                    break;
                }
                continue;
            }
            let looks = Arc::new(looks);
            lock(&self.cache).put(self.ask.picture_key(c), Part::Picture(looks.clone()));
            found.picture.insert(c, looks);
        }
        if let Some(e) = error {
            found.trouble.push(format!("some frames could not be read ({})", short(&e, 200)));
        }
        Ok(())
    }

    fn look(&self, t: Tick) -> std::result::Result<Look, String> {
        let scale = self.picture.info().video.as_ref().map_or(1.0, |v| (SIDE / v.width.max(v.height).max(1) as f32).min(1.0));
        let frame = |t: Tick| {
            let f = self.picture.video_frame(FrameRequest { time: t, scale }).map_err(|e| e.to_string())?;
            let (w, h) = (f.width as usize, f.height as usize);
            let rgba = f.to_rgba8();
            let grid = luma_grid(&rgba, w, h).ok_or("an empty frame")?;
            Ok::<_, String>((rgba, w, h, grid))
        };
        // any frame of the stretch this sample stands for will do: one that decodes on its own is
        // read many times faster than one in the middle of a long group of pictures
        let frames = self.ask.moment.max(Tick(1));
        let alone = |t: Tick| self.picture.quick_time(t);
        let last = (t + self.ask.step).min(self.ask.end) - frames - frames;
        let t = if alone(t).is_none_or(|k| t - k < frames) { t } else { alone(last).filter(|k| *k > t).unwrap_or(t) };
        let (rgba, w, h, grid) = frame(t)?;
        let later = t + self.ask.moment;
        let motion = if later < self.ask.end { frame(later).ok().map(|l| changed(&grid, &l.3)) } else { None };
        let light = grid.iter().map(|v| f32::from(*v)).sum::<f32>() / grid.len().max(1) as f32 / 255.0;
        Ok(Look { light, detail: detail(&rgba, w, h), motion, thumb: thumb(&rgba, w, h) })
    }
}

/// Share of cells whose brightness differs by more than grain does.
fn changed(a: &[u8], b: &[u8]) -> f32 {
    a.iter().zip(b).filter(|(x, y)| x.abs_diff(**y) > 6).count() as f32 / a.len().max(1) as f32
}

/// Mean second difference of the green channel over its spread.
fn detail(rgba: &[u8], w: usize, h: usize) -> f32 {
    let d = (w.max(h) / SIDE as usize).max(1);
    let at = |x: usize, y: usize| rgba.get((y * w + x) * 4 + 1).copied().map_or(0.0, f32::from);
    let (mut fine, mut sum, mut square, mut n) = (0f64, 0f64, 0f64, 0f64);
    for y in (d..h.saturating_sub(d)).step_by(d) {
        for x in (d..w.saturating_sub(d)).step_by(d) {
            let c = at(x, y);
            fine += f64::from((2.0 * c - at(x - d, y) - at(x + d, y)).abs() + (2.0 * c - at(x, y - d) - at(x, y + d)).abs());
            sum += f64::from(c);
            square += f64::from(c * c);
            n += 1.0;
        }
    }
    if n < 1.0 {
        return 0.0;
    }
    let spread = (square / n - (sum / n).powi(2)).max(0.0).sqrt();
    (fine / n / (spread + 4.0)) as f32
}

fn thumb(rgba: &[u8], w: usize, h: usize) -> Vec<u8> {
    let mut sum = vec![[0u32; 4]; THUMB.0 * THUMB.1];
    let (sx, sy) = ((w / (THUMB.0 * 8)).max(1), (h / (THUMB.1 * 8)).max(1));
    for y in (0..h).step_by(sy) {
        for x in (0..w).step_by(sx) {
            let cell = sum.get_mut((y * THUMB.1 / h.max(1)) * THUMB.0 + x * THUMB.0 / w.max(1));
            let (Some(c), Some(px)) = (cell, rgba.get((y * w + x) * 4..(y * w + x) * 4 + 3)) else { continue };
            c.iter_mut().zip(px).for_each(|(c, v)| *c += u32::from(*v));
            c[3] += 1;
        }
    }
    sum.iter().flat_map(|c| [c[0], c[1], c[2]].map(|v| (v / c[3].max(1)).min(255) as u8)).collect()
}

// ---------- the command ----------

fn inspect(s: &mut Session, p: &Value) -> Result<Value> {
    only(p, &["item", "fromSeconds", "toSeconds", "wait", "job", "limit", "offset"], CMD)?;
    let has = |k: &str| p.get(k).is_some_and(|v| !v.is_null());
    let wait = flag_p(p, "wait", false, CMD)?;
    if let Some(job) = id_p(p, "job", CMD)? {
        if has("item") {
            return Err(bad(CMD, "`job` reads the answer of an earlier call: pass it alone"));
        }
        let r = LINE.answer(s, job)?;
        return Ok(guided(s, r));
    }
    let Some(item) = id_p(p, "item", CMD)? else {
        if has("fromSeconds") || has("toSeconds") {
            return Err(bad(CMD, "`fromSeconds` and `toSeconds` need the `item` they are in"));
        }
        return overview(s, p);
    };
    if has("limit") || has("offset") {
        return Err(bad(CMD, "`limit` and `offset` page the list of all footage; with `item`, use `fromSeconds` and `toSeconds`"));
    }
    let f = Footage::of(s, ItemId(item), CMD)?;
    if !f.info.has_audio() && !f.info.has_video() {
        return Err(bad(CMD, format!("`{}` has neither picture nor sound", f.name)));
    }
    let (from, to, part) = range_p(p, f.lo, f.hi, CMD)?;
    let ask = Ask::new(&f, from, to, part);
    let cache = s.editorial.inspect.cache.clone();
    let (found, lacks) = ask.known(&mut lock(&cache));
    if lacks == 0 {
        let mut r = report(s, &ask, found);
        r["cached"] = json!(true);
        return Ok(guided(s, r));
    }
    let src = f.open(s, CMD)?;
    let picture = f.open_proxy(s).unwrap_or_else(|| src.clone());
    let mut reader = Reader { ask: ask.clone(), cache, sound: src, picture, until: None };
    let r = if !wait && !crate::source_cuts::background_threads() {
        reader.until = Some(Instant::now() + SLICE);
        let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| reader.run(&Progress::default())));
        let found = done.unwrap_or_else(|_| Err("internal error (see the crash log)".into())).map_err(|e| EngineError::Other(format!("{CMD}: {e}")))?;
        report(s, &ask, found)
    } else {
        let live = s.editorial.inspect.live.clone();
        let threads = !wait;
        LINE.start(s, ask, lacks, wait, move |p| {
            let _turn = if threads { Some(Turn::take(&live, p).ok_or(STOPPED)?) } else { None };
            reader.run(p)
        })?
    };
    Ok(guided(s, r))
}

/// `v` without what is null or empty, so that a list of hundreds stays readable.
fn slim(v: Value) -> Value {
    match v {
        Value::Object(o) => {
            o.into_iter().filter(|(_, v)| !(v.is_null() || v.as_array().is_some_and(Vec::is_empty) || v.as_object().is_some_and(Map::is_empty))).collect()
        }
        v => v,
    }
}

fn kind_name(k: MediaKind) -> &'static str {
    match k {
        MediaKind::Movie => "video",
        MediaKind::AudioOnly => "audio",
        MediaKind::Still => "still",
        MediaKind::ImageSequence => "imageSequence",
        MediaKind::Synthetic => "generated",
    }
}

fn overview(s: &mut Session, p: &Value) -> Result<Value> {
    let all = footage(s);
    let (some, page) = page(&all, p, 50, CMD)?;
    let count = |f: fn(&MediaInfo) -> bool| all.iter().filter(|i| s.project.item(**i).and_then(|i| i.as_media()).is_some_and(|m| f(&m.info))).count();
    let totals = json!({
        "items": all.len(),
        // a still lasts as long as it is asked to
        "seconds": round3(all.iter().filter_map(|i| s.project.item(*i)?.as_media()).filter(|m| m.info.kind != MediaKind::Still).map(|m| m.info.duration.seconds().max(0.0)).sum()),
        "withPicture": count(MediaInfo::has_video),
        "withSound": count(MediaInfo::has_audio),
        "withTranscript": all.iter().filter(|i| s.project.transcripts.contains_key(i)).count(),
    });
    let items: Vec<Value> = some.iter().filter_map(|i| about(s, *i)).collect();
    let fresh = some.iter().zip(&items).find(|(_, v)| v.get("mapped").is_none() && v.get("offline").is_none()).map(|(i, _)| i.0);
    let mut out = json!({"basis": "measured", "totals": totals, "items": items, "note": NOTE});
    if let (Some(o), Some(page)) = (out.as_object_mut(), page.as_object()) {
        o.extend(page.iter().filter(|(k, _)| k.as_str() != "total").map(|(k, v)| (k.clone(), v.clone())));
    }
    if let Some(i) = fresh {
        out["lookAt"] = json!([suggest(CMD, json!({"item": i}), "map the first item that has not been mapped yet")]);
    }
    Ok(guided(s, out))
}

/// One item in the overview, from the project alone.
fn about(s: &Session, id: ItemId) -> Option<Value> {
    let pi = s.project.item(id)?;
    let m = pi.as_media()?;
    let offline = if m.offline {
        Some("made offline".to_string())
    } else if stamp(s, id) == 0 {
        Some("the file is not there".into())
    } else {
        s.media.offline_status(id).map(|o| short(&o.error, 120))
    };
    let notes = book(s);
    let of = |n: usize| (n > 0).then_some(n);
    let recorded: Map<String, Value> = pi
        .metadata
        .iter()
        .filter(|(k, v)| !crate::project_panel::is_internal_key(k) && !v.trim().is_empty())
        .take(8)
        .map(|(k, v)| (short(k, 40), json!(short(v, 80))))
        .collect();
    let mapped = Footage::of(s, id, CMD).ok().map_or(0.0, |f| {
        let ask = Ask::new(&f, f.lo, f.hi, false);
        let need = (ask.windows().end - ask.windows().start + ask.chunks().end - ask.chunks().start).max(1) as f64;
        1.0 - ask.known(&mut lock(&s.editorial.inspect.cache)).1 as f64 / need
    });
    Some(slim(json!({
        "item": id.0,
        "name": short(&pi.name, 80),
        "kind": kind_name(m.info.kind),
        "seconds": (m.info.kind != MediaKind::Still).then(|| secs(m.info.duration)),
        "frame": m.info.video.as_ref().map(|v| [v.width, v.height]),
        "fps": m.info.video.as_ref().filter(|_| m.info.kind != MediaKind::Still).map(|_| round3(m.frame_rate().sane().as_f64())),
        "channels": m.info.audio_streams.iter().map(|a| a.channels).collect::<Vec<_>>(),
        "startTimecode": m.info.start_timecode.filter(|t| *t != 0).map(|t| filmagic_time::format_timecode_frames(t, m.frame_rate().sane(), false)),
        "recorded": recorded,
        "transcript": s.project.transcripts.get(&id).map(|t| json!({"words": t.words.len(), "language": short(&t.language, 12)})),
        "offline": offline,
        "mapped": (mapped > 0.0).then(|| round3(mapped)),
        "observations": notes.as_ref().and_then(|b| of(b.observations.iter().filter(|o| o.item == id).count())),
        "moments": notes.as_ref().and_then(|b| of(b.moments.iter().filter(|o| o.item == id).count())),
    })))
}

// ---------- the map ----------

/// The time around one sampled frame, or one step of sound.
struct Cell<'a> {
    from: f64,
    to: f64,
    db: Option<f32>,
    peak: f32,
    /// Share of it with speech.
    speech: Option<f32>,
    look: Option<&'a Look>,
}

/// Cells that measure alike, and what they measure together.
#[derive(Clone)]
struct Group {
    first: usize,
    end: usize,
    /// Level, speech, movement and light, each scaled so that 1 is a plain difference.
    is: [Option<f32>; 4],
    thumb: Vec<f32>,
}

impl Group {
    fn len(&self) -> f32 {
        (self.end - self.first) as f32
    }

    fn with(&self, o: &Group) -> Group {
        let (a, b) = (self.len(), o.len());
        let mix = |x: f32, y: f32| (x * a + y * b) / (a + b);
        let mut is = self.is;
        is.iter_mut().zip(o.is).for_each(|(x, y)| {
            *x = match (*x, y) {
                (Some(x), Some(y)) => Some(mix(x, y)),
                (x, y) => x.or(y),
            }
        });
        let thumb = if self.thumb.is_empty() {
            o.thumb.clone()
        } else if o.thumb.is_empty() {
            self.thumb.clone()
        } else {
            self.thumb.iter().zip(&o.thumb).map(|(x, y)| mix(*x, *y)).collect()
        };
        Group { first: self.first, end: o.end, is, thumb }
    }

    /// What is lost by calling the two one (Ward's criterion): small for short or alike ones.
    fn cost(&self, o: &Group) -> f32 {
        let mut d: f32 = self.is.iter().zip(o.is).filter_map(|(x, y)| Some(((*x)? - y?).powi(2))).sum();
        if !self.thumb.is_empty() && self.thumb.len() == o.thumb.len() {
            d += (self.thumb.iter().zip(&o.thumb).map(|(x, y)| (x - y).abs()).sum::<f32>() / self.thumb.len() as f32 / 40.0).powi(2);
        }
        d * self.len() * o.len() / (self.len() + o.len())
    }
}

/// Join the most alike neighbours until all that is left differs, and is few enough.
fn stretches(cells: &[Cell]) -> Vec<Group> {
    let mut g: Vec<Group> = cells
        .iter()
        .enumerate()
        .map(|(i, c)| Group {
            first: i,
            end: i + 1,
            is: [c.db.map(|d| d.max(-70.0) / 10.0), c.speech, c.look.and_then(|l| l.motion).map(|m| 2.0 * m.sqrt()), c.look.map(|l| 2.5 * l.light)],
            thumb: c.look.map(|l| l.thumb.iter().map(|v| f32::from(*v)).collect()).unwrap_or_default(),
        })
        .collect();
    let mut cost: Vec<f32> = g.windows(2).map(|w| w[0].cost(&w[1])).collect();
    while let Some((i, least)) = cost.iter().copied().enumerate().min_by(|a, b| a.1.total_cmp(&b.1)) {
        if g.len() <= MOST_STRETCHES && least > 0.5 {
            break;
        }
        let (Some(a), Some(b)) = (g.get(i), g.get(i + 1)) else { break };
        let one = a.with(b);
        g.remove(i + 1);
        cost.remove(i);
        if let Some(slot) = g.get_mut(i) {
            *slot = one;
        }
        for j in [i.checked_sub(1), Some(i)].into_iter().flatten() {
            if let (Some(a), Some(b), Some(c)) = (g.get(j), g.get(j + 1), cost.get_mut(j)) {
                *c = a.cost(b);
            }
        }
    }
    g
}

fn median(mut x: Vec<f32>) -> Option<f32> {
    x.sort_by(f32::total_cmp);
    x.get(x.len() / 2).copied()
}

fn overlap(a: (f64, f64), b: (f64, f64)) -> f64 {
    (a.1.min(b.1) - a.0.max(b.0)).max(0.0)
}

/// Where words are spoken, pauses of up to 0.6 s included.
fn spoken(t: &Transcript) -> Vec<(f64, f64)> {
    let mut out: Vec<(f64, f64)> = Vec::new();
    for w in &t.words {
        let (a, b) = (w.start.seconds(), w.end.seconds());
        match out.last_mut() {
            Some(l) if a - l.1 <= 0.6 => l.1 = l.1.max(b),
            _ => out.push((a, b)),
        }
    }
    out
}

/// The measured cells of the range.
fn cells<'a>(ask: &Ask, found: &'a Found, words: Option<&[(f64, f64)]>) -> Vec<Cell<'a>> {
    let heard: Vec<(f64, f64)> = found.sound.values().flat_map(|s| s.speech.iter().copied()).collect();
    let speech = words.unwrap_or(&heard);
    let samples = ask.samples();
    let mut next = 0;
    samples
        .clone()
        .map(|k| {
            let from = if k == samples.start { ask.from } else { Tick(k.saturating_mul(ask.step.0)) }.seconds();
            let to = if k + 1 == samples.end { ask.to } else { Tick((k + 1).saturating_mul(ask.step.0)) }.seconds();
            let (mut power, mut peak, mut n) = (0f64, -120f32, 0usize);
            let bins = BINS as f64;
            for w in (from / WINDOW as f64) as i64..=(to / WINDOW as f64) as i64 {
                let Some(s) = found.sound.get(&w) else { continue };
                let at = |t: f64| ((t - (w * WINDOW) as f64) * bins).max(0.0);
                let part = s.bins.get(at(from) as usize..(at(to).ceil() as usize).min(s.bins.len())).unwrap_or_default();
                power += part.iter().map(|b| 10f64.powf(f64::from(b.db) / 10.0)).sum::<f64>();
                peak = part.iter().fold(peak, |m, b| m.max(b.peak));
                n += part.len();
            }
            // segments are in order: those that ended before this cell are behind the next one too
            while speech.get(next).is_some_and(|g| g.1 <= from) {
                next += 1;
            }
            let said: f64 = speech.iter().skip(next).take_while(|g| g.0 < to).map(|g| overlap(*g, (from, to))).sum();
            let read = if words.is_some() { to - from } else { (n as f64 / bins).min(to - from) };
            Cell {
                from,
                to,
                db: (n > 0).then(|| (10.0 * (power / n as f64 + 1e-12).log10()) as f32),
                peak,
                speech: (read > 0.0 && (n > 0 || words.is_some())).then(|| (said / read).min(1.0) as f32),
                look: found.picture.get(&k.div_euclid(LOOKS)).and_then(|c| c.get(k.rem_euclid(LOOKS) as usize)).and_then(Option::as_ref),
            }
        })
        .collect()
}

/// What is usual in this footage; `loud`, `quiet` and `soft` are relative to it.
struct Usual {
    db: f32,
    detail: f32,
}

/// The middle of all that is known of the item, not only of the part asked about: a stretch that
/// is loud in the whole is loud in a closer look at it too.
fn usual(s: &Session, ask: &Ask, found: &Found) -> Usual {
    let whole = Footage::of(s, ask.item, CMD).ok().map(|f| Ask::new(&f, f.lo, f.hi, false).known(&mut lock(&s.editorial.inspect.cache)).0);
    let of = || whole.iter().chain([found]);
    let level = |b: &[Bin]| (10.0 * (b.iter().map(|b| 10f64.powf(f64::from(b.db) / 10.0)).sum::<f64>() / b.len().max(1) as f64).log10()) as f32;
    let levels = of().flat_map(|f| f.sound.values()).flat_map(|w| w.bins.chunks(BINS as usize)).map(level).filter(|d| *d >= SILENT_DB);
    let details = of().flat_map(|f| f.picture.values()).flat_map(|c| c.iter().flatten()).map(|l| l.detail);
    Usual { db: median(levels.collect()).unwrap_or(SILENT_DB), detail: median(details.collect()).unwrap_or(0.0) }
}

fn sound_word(db: f32, usual: f32) -> &'static str {
    if db < SILENT_DB {
        "silent"
    } else if db >= usual + 6.0 && db > -35.0 {
        "loud"
    } else if db <= usual - 8.0 || db < -48.0 {
        "quiet"
    } else {
        "steady"
    }
}

fn motion_word(m: f32) -> &'static str {
    if m < 0.02 {
        "still"
    } else if m < 0.35 {
        "moving"
    } else {
        "busy"
    }
}

fn round1(x: f32) -> f64 {
    if x.is_finite() { (f64::from(x) * 10.0).round() / 10.0 } else { 0.0 }
}

fn round2(x: f32) -> f64 {
    if x.is_finite() { (f64::from(x) * 100.0).round() / 100.0 } else { 0.0 }
}

struct Facts {
    from: f64,
    to: f64,
    db: Option<f32>,
    motion: Option<f32>,
}

/// One stretch: what is measured of it, and as it is reported.
fn stretch(cells: &[Cell], usual: &Usual, still: bool) -> (Facts, Value) {
    let (from, to) = (cells.first().map_or(0.0, |c| c.from), cells.last().map_or(0.0, |c| c.to));
    let long = |f: &dyn Fn(&Cell) -> Option<f32>| {
        let (s, n) = cells.iter().filter_map(|c| Some((f64::from(f(c)?), c.to - c.from))).fold((0.0, 0.0), |a, x| (a.0 + x.0 * x.1, a.1 + x.1));
        (n > 0.0).then(|| (s / n) as f32)
    };
    let db = long(&|c| c.db.map(|d| 10f32.powf(d / 10.0))).map(|p| 10.0 * (p + 1e-12).log10());
    let speech = long(&|c| c.speech);
    let looks: Vec<&Look> = cells.iter().filter_map(|c| c.look).collect();
    let motion = median(looks.iter().filter_map(|l| l.motion).collect()).filter(|_| !still);
    let light = (!looks.is_empty()).then(|| looks.iter().map(|l| l.light).sum::<f32>() / looks.len().max(1) as f32);
    let soft = looks.iter().filter(|l| l.detail < 0.5 * usual.detail).count() * 5 >= looks.len() * 3 && !looks.is_empty();
    let v = json!({
        "fromSeconds": round3(from),
        "toSeconds": round3(to),
        "sound": db.map(|d| sound_word(d, usual.db)),
        "db": db.map(round1),
        "peakDb": db.filter(|d| *d >= SILENT_DB).map(|_| round1(cells.iter().fold(-120.0, |m, c| c.peak.max(m)))),
        "speech": speech.filter(|x| *x >= 0.05).map(round2),
        "picture": motion.map(motion_word),
        "motion": motion.map(round2),
        "light": light.and_then(|l| if l < 0.16 { Some("dark") } else if l > 0.72 { Some("bright") } else { None }),
        "soft": soft.then_some(true),
    });
    (Facts { from, to, db, motion }, slim(v))
}

fn report(s: &mut Session, ask: &Ask, found: Found) -> Value {
    let (root, name, still) = match s.project.resolve_media(ask.item) {
        Some((r, m, _)) => (r, s.project.item(ask.item).map(|i| short(&i.name, 80)), m.info.kind == MediaKind::Still),
        None => (ask.item, None, false),
    };
    let transcript = s.project.transcripts.get(&root).cloned().filter(|t| !t.words.is_empty());
    let words = transcript.as_deref().map(spoken);
    let cells = cells(ask, &found, words.as_deref());
    let usual = usual(s, ask, &found);
    let rate = s.project.item(root).map(filmagic_project::ProjectItem::frame_rate).unwrap_or_default().sane();
    let cuts = crate::source_cuts::cached(s, ask.item, rate.frame_at(ask.from), rate.frame_at(ask.to - Tick(1)));
    let cut_at: Vec<f64> = cuts.iter().flat_map(|c| c.cuts.iter().map(|f| secs(c.rate.tick_of(*f)))).collect();
    let mut facts = Vec::new();
    let list: Vec<Value> = stretches(&cells)
        .iter()
        .filter_map(|g| {
            let (f, mut v) = stretch(cells.get(g.first..g.end)?, &usual, still);
            let inside: Vec<f64> = cut_at.iter().copied().filter(|c| *c >= f.from && *c < f.to).take(8).collect();
            if !inside.is_empty() {
                v["sourceCuts"] = json!(inside);
            }
            if let Some(said) = transcript.as_deref().map(|t| said(t, f.from, f.to)).filter(|t| !t.is_empty()) {
                v["said"] = json!(said);
            }
            facts.push(f);
            Some(v)
        })
        .collect();
    let mut notes = found.trouble.clone();
    if ask.cut {
        notes.push(format!("this goes to {} s, as far as one call does; ask for the rest with `fromSeconds`", secs(ask.to)));
    }
    if !found.complete {
        notes.push("not finished: the same call goes on from here (\"wait\": true finishes it)".into());
    }
    let looks = if still { Vec::new() } else { look_at(ask, &cells, &facts, &usual) };
    slim(json!({
        "status": if found.complete { "done" } else { "partial" },
        "basis": "measured",
        "item": ask.item.0,
        "name": name,
        "level": if ask.fine { "fine" } else { "coarse" },
        "fromSeconds": secs(ask.from),
        "toSeconds": secs(ask.to),
        "sampled": slim(json!({
            "frameEverySeconds": (ask.picture && !still).then(|| secs(ask.step)),
            "soundShare": (ask.read > 0).then(|| round2(ask.read as f32 / WINDOW as f32)),
            "speechFrom": (ask.read > 0).then_some(if transcript.is_some() { "transcript" } else { "detector" }),
        })),
        "usualDb": (ask.read > 0).then(|| round1(usual.db)),
        "stretches": list,
        "lookAt": looks,
        "sourceCuts": cuts.filter(|c| c.checked.is_some() || !c.cuts.is_empty()).map(|c| json!({"known": c.cuts.len(), "allChecked": c.complete})),
        "notes": notes,
        "note": NOTE,
    }))
}

/// The first words of a stretch.
fn said(t: &Transcript, from: f64, to: f64) -> String {
    let r = filmagic_time::TimeRange::new(Tick::from_seconds_f64(from), Tick::from_seconds_f64((to - from).max(0.0)));
    let words = t.words.get(t.words_in(r)).unwrap_or_default();
    short(&words.iter().take(14).map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "), 70)
}

/// How different two pictures are, mean difference of the 16×9 colours, 0 to 255.
fn apart(a: &Look, b: &Look) -> f32 {
    a.thumb.iter().zip(&b.thumb).map(|(x, y)| f32::from(x.abs_diff(*y))).sum::<f32>() / a.thumb.len().max(1) as f32
}

/// The few places worth looking at more closely, and why, the clearest kinds of change first.
fn look_at(ask: &Ask, cells: &[Cell], facts: &[Facts], usual: &Usual) -> Vec<Value> {
    let step = ask.step.seconds();
    let half = (1.5 * step).max(if ask.fine { 1.0 } else { 3.0 });
    let mut found: Vec<(f64, f64, String)> = Vec::new();
    let mut around = |t: f64, why: String| found.push((t - half, t + half, why));
    let best = |it: &mut dyn Iterator<Item = (f32, usize)>| it.max_by(|a, b| a.0.total_cmp(&b.0).then(b.1.cmp(&a.1)));
    // another picture between one sample and the next
    let turns = cells.windows(2).enumerate().filter_map(|(i, w)| Some((apart(w[0].look?, w[1].look?), i + 1)));
    if let Some((d, i)) = best(&mut turns.filter(|t| t.0 >= 18.0)) {
        around(cells[i].from, format!("the picture changes most here, within {} s ({:.0} % of full scale)", round3(step), d / 2.55));
    }
    let jumps = cells.windows(2).enumerate().filter_map(|(i, w)| Some((w[1].db?.max(-70.0) - w[0].db?.max(-70.0), i + 1)));
    if let Some((d, i)) = best(&mut jumps.filter(|j| j.0 >= 10.0)) {
        around(cells[i].from, format!("the sound rises by {d:.0} dB"));
    }
    if let Some((d, i)) = best(&mut cells.iter().enumerate().filter_map(|(i, c)| Some((c.db?, i))).filter(|l| l.0 >= usual.db + 4.0)) {
        around((cells[i].from + cells[i].to) / 2.0, format!("the loudest: {d:.0} dB, usual is {:.0}", usual.db));
    }
    let falls = facts.windows(2).enumerate().filter_map(|(i, w)| Some((w[0].db?.max(-70.0) - w[1].db?.max(-70.0), i + 1)));
    if let Some((d, i)) = best(&mut falls.filter(|f| f.0 >= 10.0)) {
        around(facts[i].from, format!("the sound falls by {d:.0} dB and stays down for {:.0} s", facts[i].to - facts[i].from));
    }
    if let Some(t) = speech_onset(cells) {
        around(t, "speech starts after a stretch without any".into());
    }
    if let Some((a, b)) = stillness(cells) {
        found.push((a, b.min(a + 60.0), format!("hardly anything moves for {:.0} s", b - a)));
    }
    let moving = facts.iter().enumerate().filter_map(|(i, f)| Some((f.motion?, i)));
    let typical = median(facts.iter().filter_map(|f| f.motion).collect()).unwrap_or(0.0);
    if let Some((m, i)) = best(&mut moving.filter(|m| m.0 >= 0.1 && m.0 >= 1.5 * typical)) {
        let f = &facts[i];
        found.push((f.from, f.to.min(f.from + 60.0), format!("the most movement: {:.0} % of the picture changes from moment to moment", m * 100.0)));
    }
    let mut out: Vec<(f64, f64, String)> = Vec::new();
    for (a, b, why) in found {
        let (a, b) = (a.max(ask.from.seconds()), b.min(ask.to.seconds()));
        // two findings about one place are one place to look at
        if let Some(o) = out.iter_mut().find(|o| overlap((o.0, o.1), (a, b)) > 0.6 * (b - a).min(o.1 - o.0)) {
            o.2 = format!("{}; {why}", o.2);
        } else if b > a && out.len() < MOST_LOOK_AT {
            out.push((a, b, why));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0));
    out.iter().map(|(a, b, why)| closer(ask, *a, *b, why)).collect()
}

fn speech_onset(cells: &[Cell]) -> Option<f64> {
    let mut quiet = 0.0;
    let mut out: Option<(f64, f64)> = None;
    for c in cells {
        match c.speech {
            Some(x) if x >= 0.3 => {
                if quiet >= 4.0 && out.is_none_or(|o| quiet > o.0) {
                    out = Some((quiet, c.from));
                }
                quiet = 0.0;
            }
            Some(x) if x < 0.1 => quiet += c.to - c.from,
            _ => {}
        }
    }
    out.map(|o| o.1)
}

/// The longest time without movement, when it is long and not nearly all there is.
fn stillness(cells: &[Cell]) -> Option<(f64, f64)> {
    let mut runs: Vec<(f64, f64)> = Vec::new();
    let mut open = false;
    for c in cells {
        let still = c.look.and_then(|l| l.motion).is_some_and(|m| m < 0.02);
        match runs.last_mut() {
            Some(r) if still && open => r.1 = c.to,
            _ if still => runs.push((c.from, c.to)),
            _ => {}
        }
        open = still;
    }
    let whole = cells.last()?.to - cells.first()?.from;
    runs.into_iter().max_by(|a, b| (a.1 - a.0).total_cmp(&(b.1 - b.0))).filter(|r| (5.0..0.8 * whole).contains(&(r.1 - r.0)))
}

/// A place to look at with the calls that show it.
fn closer(ask: &Ask, a: f64, b: f64, why: &str) -> Value {
    let (a, b) = (round3(a), round3(b));
    let mut next = Vec::new();
    if ask.step.seconds() > 0.1 && b - a < 0.95 * (ask.to - ask.from).seconds() {
        next.push(json!({"command": CMD, "params": {"item": ask.item.0, "fromSeconds": a, "toSeconds": b}}));
    }
    if ask.picture {
        let mut p = json!({"item": ask.item.0, "fromSeconds": a, "toSeconds": b, "path": "…png"});
        if b - a <= 4.0 {
            p["fps"] = json!(4);
        } else if b - a <= 12.0 {
            p["fps"] = json!(2);
        } else {
            p["count"] = json!(12);
        }
        next.push(json!({"command": "story.board", "params": p}));
    }
    json!({"fromSeconds": a, "toSeconds": b, "why": why, "next": next})
}

#[cfg(test)]
#[path = "inspect_tests.rs"]
mod tests;
