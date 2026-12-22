//! `editorial.inspect` on scripted media that counts how often it is read.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64};

use filmagic_audio_dsp::speech::test_signals::speech;
use filmagic_frame::{AudioBuffer, VideoFrame};
use filmagic_media::{AudioStreamInfo, DemoScene, Generator, MediaError, MediaSource, VideoStreamInfo};
use filmagic_project::{Label, MediaClip};

use super::*;
use crate::media_test_util::{make_movie, tmp_dir};

const SR: u32 = 16_000;

/// What scripted media shows at a time: brightness, how fast bars cross the frame, and level.
type Scene = fn(f64) -> (u8, f64, f32);

/// Media made on the spot. Speech sounds between 40 and 50 s.
struct Scripted {
    info: MediaInfo,
    scene: Scene,
    talk: Vec<f32>,
    frames: AtomicU64,
    sounds: AtomicU64,
    /// Frames and sound fail, panic, or take this many milliseconds.
    broken: AtomicBool,
    panics: AtomicBool,
    slow: AtomicU64,
    /// Seconds between frames that decode on their own; 0: not known.
    keys: AtomicU64,
    asked: Mutex<Vec<f64>>,
}

impl Scripted {
    fn new(seconds: f64, picture: bool, sound: bool, scene: Scene) -> Arc<Scripted> {
        let video = VideoStreamInfo {
            width: 96,
            height: 54,
            frame_rate: FrameRate::FPS_24,
            par: (1, 1),
            codec: "test".into(),
            pixel_format: "rgba".into(),
            color: Default::default(),
            has_alpha: false,
            bitrate: None,
            hdr: None,
            color_assumed: None,
        };
        let audio = AudioStreamInfo { sample_rate: SR, channels: 1, codec: "test".into(), bits_per_sample: None };
        Arc::new(Scripted {
            info: MediaInfo {
                name: "scripted".into(),
                kind: if picture { MediaKind::Movie } else { MediaKind::AudioOnly },
                duration: Tick::from_seconds_f64(seconds),
                video: picture.then_some(video),
                audio_streams: if sound { vec![audio] } else { vec![] },
                container: "test".into(),
                start_timecode: None,
                file_size: None,
            },
            scene,
            talk: speech(10.0, SR, 0.3, |t| t % 3.0 < 2.6),
            frames: Default::default(),
            sounds: Default::default(),
            broken: Default::default(),
            panics: Default::default(),
            slow: Default::default(),
            keys: Default::default(),
            asked: Default::default(),
        })
    }

    fn trouble(&self) -> filmagic_media::Result<()> {
        assert!(!self.panics.load(Ordering::Relaxed), "a decoder that panics");
        std::thread::sleep(Duration::from_millis(self.slow.load(Ordering::Relaxed)));
        if self.broken.load(Ordering::Relaxed) { Err(MediaError::Io("the disk went away".into())) } else { Ok(()) }
    }

    fn reads(&self) -> (u64, u64) {
        (self.frames.load(Ordering::Relaxed), self.sounds.load(Ordering::Relaxed))
    }
}

impl MediaSource for Scripted {
    fn info(&self) -> &MediaInfo {
        &self.info
    }
    fn video_frame(&self, req: FrameRequest) -> filmagic_media::Result<Arc<VideoFrame>> {
        self.frames.fetch_add(1, Ordering::Relaxed);
        self.trouble()?;
        let t = req.time.seconds();
        lock(&self.asked).push(t);
        let (light, speed, _) = (self.scene)(t);
        let mut px = Vec::with_capacity(96 * 54 * 4);
        for y in 0..54 {
            for x in 0..96 {
                let bar = (x as f64 + t * speed * 96.0 + if y < 27 { 0.0 } else { 8.0 }).rem_euclid(24.0) < 6.0;
                let v = if bar { light.saturating_add(60) } else { light };
                px.extend([v, v, v, 255]);
            }
        }
        Ok(Arc::new(VideoFrame::rgba8(96, 54, px)))
    }
    fn quick_time(&self, time: Tick) -> Option<Tick> {
        let every = i64::try_from(self.keys.load(Ordering::Relaxed)).ok().filter(|k| *k > 0)? * TICKS_PER_SECOND;
        Some(Tick(time.0.div_euclid(every) * every))
    }
    fn audio(&self, start: i64, frames: usize, rate: u32) -> filmagic_media::Result<AudioBuffer> {
        self.sounds.fetch_add(1, Ordering::Relaxed);
        self.trouble()?;
        let x = (0..frames as i64)
            .map(|i| {
                let t = (start + i) as f64 / f64::from(rate);
                let hum = (self.scene)(t).2 * (std::f64::consts::TAU * 200.0 * t).sin() as f32;
                let talk = if (40.0..50.0).contains(&t) { self.talk.get(((t - 40.0) * f64::from(SR)) as usize).copied().unwrap_or(0.0) } else { 0.0 };
                hum + talk
            })
            .collect();
        Ok(AudioBuffer { sample_rate: rate, channels: vec![x] })
    }
}

/// Still and quiet, then (20 to 30 s) moving and loud, then still; dark from 60 s.
fn story(t: f64) -> (u8, f64, f32) {
    match t {
        t if (20.0..30.0).contains(&t) => (100, 0.6, 0.5),
        t if t >= 60.0 => (5, 0.0, 0.003),
        _ => (100, 0.0, 0.003),
    }
}

/// Put `src` into the project as an item (behind a generator, so that no file is needed).
fn add(s: &mut Session, name: &str, src: &Arc<Scripted>) -> u64 {
    let mut p = (*s.project).clone();
    let clip = MediaClip {
        media: MediaRef::Generator(Generator::Demo(DemoScene::Forest)),
        info: src.info.clone(),
        interpret: Default::default(),
        mark_in: None,
        mark_out: None,
        markers: vec![],
        offline: false,
        proxy: None,
        identity: None,
    };
    let item = p.add_item(name, Label::Iris, ItemKind::Media(Box::new(clip)), None);
    s.project = Arc::new(p);
    s.media.insert(item, src.clone());
    item.0
}

fn run(s: &mut Session, p: Value) -> Value {
    s.execute(CMD, p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn refused(s: &mut Session, p: Value) -> String {
    match s.execute(CMD, p.clone()) {
        Ok(v) => panic!("{p} was taken: {v}"),
        Err(e) => e.to_string(),
    }
}

fn finish(s: &mut Session, job: u64) -> Value {
    for _ in 0..4000 {
        let r = run(s, json!({"job": job}));
        if r["status"] != "running" {
            return r;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    panic!("job {job} never finished")
}

fn at(r: &Value, t: f64) -> &Value {
    let all = r["stretches"].as_array().unwrap();
    all.iter().find(|x| x["fromSeconds"].as_f64().unwrap() <= t && t < x["toSeconds"].as_f64().unwrap()).unwrap_or_else(|| panic!("nothing at {t}: {r}"))
}

fn measured(s: &Session) -> u64 {
    lock(&s.editorial.inspect.cache).measured
}

#[test]
fn all_footage_at_a_glance_without_reading_any() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    for i in 0..300 {
        add(&mut s, &format!("shot {i}"), &src);
    }
    let t0 = std::time::Instant::now();
    let r = run(&mut s, json!({}));
    let took = t0.elapsed();
    assert_eq!(src.reads(), (0, 0));
    assert_eq!((r["totals"]["items"].as_u64(), r["totals"]["seconds"].as_f64()), (Some(300), Some(24000.0)));
    assert_eq!((r["items"].as_array().unwrap().len(), r["nextOffset"].as_u64()), (50, Some(50)));
    let one = &r["items"][0];
    assert_eq!((one["name"].as_str(), one["seconds"].as_f64(), one["fps"].as_f64()), (Some("shot 0"), Some(80.0), Some(24.0)));
    assert_eq!((&one["frame"], &one["channels"]), (&json!([96, 54]), &json!([1])));
    assert!(one.get("offline").is_none() && one.get("mapped").is_none(), "{one}");
    let last = run(&mut s, json!({"offset": 280, "limit": 100}));
    assert_eq!((last["items"].as_array().unwrap().len(), &last["nextOffset"]), (20, &Value::Null));
    assert!(took < Duration::from_secs(2), "{took:?}");
    assert!(r.to_string().len() < 12_000, "{}", r.to_string().len());
}

#[test]
fn the_map_says_what_differs_and_where_to_look() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    let item = add(&mut s, "a", &src);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert_eq!((r["status"].as_str(), r["basis"].as_str(), r["level"].as_str()), (Some("done"), Some("measured"), Some("coarse")), "{r}");
    let n = r["stretches"].as_array().unwrap().len();
    assert!((4..=12).contains(&n), "{r}");
    let (calm, busy, talk, dark) = (at(&r, 10.0), at(&r, 25.0), at(&r, 45.0), at(&r, 70.0));
    assert_eq!((calm["picture"].as_str(), calm.get("speech")), (Some("still"), None), "{r}");
    assert_eq!(busy["sound"], "loud", "{r}");
    assert_ne!(busy["picture"], "still", "{r}");
    assert!((busy["fromSeconds"].as_f64().unwrap() - 20.0).abs() <= 1.0 && (busy["toSeconds"].as_f64().unwrap() - 30.0).abs() <= 1.0, "{busy}");
    assert!((busy["db"].as_f64().unwrap() + 9.0).abs() < 1.0, "{busy}");
    assert!(talk["speech"].as_f64().unwrap() > 0.6, "{talk}");
    assert_eq!(dark["light"], "dark");
    // the stretches run on from each other and cover it all
    let all = r["stretches"].as_array().unwrap();
    assert!(all.windows(2).all(|w| w[0]["toSeconds"] == w[1]["fromSeconds"]));
    assert_eq!((&all[0]["fromSeconds"], &all[n - 1]["toSeconds"]), (&json!(0.0), &json!(80.0)));
    let looks = r["lookAt"].as_array().unwrap();
    let why = |w: &str| looks.iter().find(|l| l["why"].as_str().unwrap().contains(w)).unwrap_or_else(|| panic!("no `{w}` in {looks:?}"));
    assert!((2..=6).contains(&looks.len()));
    let rise = why("rises");
    assert!(rise["fromSeconds"].as_f64().unwrap() < 20.0 && rise["toSeconds"].as_f64().unwrap() > 20.0, "{rise}");
    assert!(why("speech starts")["fromSeconds"].as_f64().unwrap() > 35.0);
    why("falls");
    // the calls it names work as they are, but for where the picture goes
    let next = rise["next"].as_array().unwrap();
    let closer = run(&mut s, next[0]["params"].clone());
    assert_eq!(closer["level"], "fine");
    let mut board = next[1]["params"].clone();
    let dir = tmp_dir("inspect-board");
    board["path"] = json!(dir.join("b.png").to_string_lossy());
    s.execute("story.board", board).unwrap();
    let _ = std::fs::remove_dir_all(dir);
    // numbers and places, no feelings
    let text = r.to_string().to_lowercase();
    for w in ["happy", "sad", "emotion", "joy", "tense", "beautiful", "exciting", "dramatic", "funny"] {
        assert!(!text.contains(w), "{w}");
    }
}

#[test]
fn what_was_measured_is_not_measured_again() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    let item = add(&mut s, "a", &src);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    let (n, reads) = (measured(&s), src.reads());
    // 80 samples a second apart, each with the moment after it; 80 s of sound in pieces of 5
    assert!(reads.0 <= 160 && reads.1 == 16, "{reads:?}");
    // renaming, new sequences and titles change nothing about the media
    s.execute("file.newSequence", json!({"name": "S"})).unwrap();
    s.execute("clip.rename", json!({"item": item, "name": "b"})).unwrap();
    let again = run(&mut s, json!({"item": item}));
    assert_eq!((again["cached"].as_bool(), &again["stretches"], again["name"].as_str()), (Some(true), &r["stretches"], Some("b")));
    assert_eq!((measured(&s), src.reads()), (n, reads));
    assert_eq!(run(&mut s, json!({}))["items"][0]["mapped"], 1.0);
    // a part: the sound is known already, only frames are read, and parts that overlap share them
    run(&mut s, json!({"item": item, "fromSeconds": 18, "toSeconds": 24, "wait": true}));
    assert_eq!(src.reads().1, reads.1);
    let before = src.reads().0;
    run(&mut s, json!({"item": item, "fromSeconds": 18.5, "toSeconds": 23.5}));
    assert_eq!(src.reads().0, before);
}

fn wav(dir: &Path, name: &str, level: f32, seconds: usize) -> PathBuf {
    let x: Vec<f32> = (0..seconds * 16_000).map(|i| level * (i as f32 * 0.1).sin()).collect();
    let p = dir.join(name);
    std::fs::write(&p, filmagic_media::wav::write_wav16(&x, 1, SR)).unwrap();
    p
}

fn import(s: &mut Session, p: &Path) -> u64 {
    s.execute("file.import", json!({"paths": [p.to_string_lossy()]})).unwrap()["items"][0].as_u64().unwrap()
}

#[test]
fn a_changed_file_is_measured_again_and_no_other() {
    let dir = tmp_dir("inspect-changed");
    let (a, b) = (wav(&dir, "a.wav", 0.5, 40), wav(&dir, "b.wav", 0.5, 40));
    let mut s = Session::default();
    let (ia, ib) = (import(&mut s, &a), import(&mut s, &b));
    let first = run(&mut s, json!({"item": ia, "wait": true}));
    run(&mut s, json!({"item": ib, "wait": true}));
    assert!((first["stretches"][0]["db"].as_f64().unwrap() + 9.0).abs() < 0.5, "{first}");
    let n = measured(&s);
    std::thread::sleep(Duration::from_millis(20));
    wav(&dir, "a.wav", 0.05, 40);
    assert_eq!(run(&mut s, json!({"item": ib}))["cached"], true);
    assert_eq!(measured(&s), n);
    let now = run(&mut s, json!({"item": ia, "wait": true}));
    assert!((now["stretches"][0]["db"].as_f64().unwrap() + 29.0).abs() < 0.5, "the new file is what is read: {now}");
    assert_eq!(measured(&s), n + 2);
    // gone: said, not measured
    std::fs::remove_file(&a).unwrap();
    assert!(refused(&mut s, json!({"item": ia})).contains("not there"));
    assert!(run(&mut s, json!({}))["items"][0]["offline"].is_string());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_cancelled_job_goes_on_where_it_stopped() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    src.slow.store(8, Ordering::Relaxed);
    let item = add(&mut s, "a", &src);
    let r = run(&mut s, json!({"item": item}));
    assert_eq!((r["status"].as_str(), r["resultCommand"]["command"].as_str()), (Some("running"), Some(CMD)), "{r}");
    let job = r["job"].as_u64().unwrap();
    // asked again meanwhile: the same job
    assert_eq!(run(&mut s, json!({"item": item}))["job"].as_u64(), Some(job));
    while measured(&s) < 5 {
        std::thread::sleep(Duration::from_millis(2));
    }
    s.execute("jobs.cancel", json!({"job": job})).unwrap();
    let r = finish(&mut s, job);
    assert_eq!(r["status"], "cancelled", "{r}");
    let kept = measured(&s);
    assert!((5..13).contains(&kept), "{kept}");
    src.slow.store(0, Ordering::Relaxed);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert_eq!(r["status"], "done");
    // three windows of sound and ten chunks of frames, each measured once
    assert_eq!(measured(&s), 13);
    assert_eq!(s.editorial.inspect.live.load(Ordering::Relaxed), 0);
}

#[test]
fn jobs_take_turns() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, false, story);
    src.slow.store(1, Ordering::Relaxed);
    let items: Vec<u64> = (0..6).map(|i| add(&mut s, &format!("{i}"), &src)).collect();
    let jobs: Vec<Value> = items.iter().map(|i| run(&mut s, json!({"item": i}))).collect();
    assert!(s.editorial.inspect.live.load(Ordering::Relaxed) <= WORKERS);
    for j in jobs {
        if let Some(j) = j["job"].as_u64() {
            assert_eq!(finish(&mut s, j)["status"], "done");
        }
    }
    assert_eq!(s.editorial.inspect.live.load(Ordering::Relaxed), 0);
}

#[test]
fn without_threads_a_call_answers_what_it_has_and_the_next_goes_on() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    src.slow.store(25, Ordering::Relaxed);
    let item = add(&mut s, "a", &src);
    crate::source_cuts::pretend_no_threads(true);
    let mut calls = 0;
    let r = loop {
        let r = run(&mut s, json!({"item": item}));
        calls += 1;
        assert!(s.jobs.is_empty() && calls < 20);
        if r["status"] == "done" {
            break r;
        }
        assert_eq!(r["status"], "partial", "{r}");
    };
    crate::source_cuts::pretend_no_threads(false);
    assert!(calls >= 2);
    assert_eq!((at(&r, 25.0)["sound"].as_str(), measured(&s)), (Some("loud"), 13));
}

#[test]
fn hostile_parameters_are_refused() {
    let mut s = Session::default();
    let item = add(&mut s, "a", &Scripted::new(80.0, true, true, story));
    let seq = s.execute("file.newSequence", json!({"name": "S"})).unwrap()["item"].as_u64();
    let seq = seq.unwrap_or_else(|| s.state.active_sequence.unwrap().0);
    for p in [
        json!([1]),
        json!("item"),
        json!({"itme": item}),
        json!({"item": "1"}),
        json!({"item": -1}),
        json!({"item": 1.5}),
        json!({"item": u64::MAX}),
        json!({"item": [item]}),
        json!({"item": item, "fromSeconds": "NaN"}),
        json!({"item": item, "fromSeconds": -1}),
        json!({"item": item, "toSeconds": 1e300}),
        json!({"item": item, "fromSeconds": 30, "toSeconds": 20}),
        json!({"item": item, "fromSeconds": 5, "toSeconds": 5}),
        json!({"item": item, "fromSeconds": 500}),
        json!({"item": item, "wait": "yes"}),
        json!({"item": item, "limit": 5}),
        json!({"fromSeconds": 1}),
        json!({"limit": 0}),
        json!({"limit": 1e9}),
        json!({"offset": -4}),
        json!({"job": 99999}),
        json!({"job": "x"}),
        json!({"job": 1, "item": item}),
    ] {
        refused(&mut s, p);
    }
    assert!(refused(&mut s, json!({"item": seq})).contains("sequence"));
    assert_eq!(run(&mut s, json!({"offset": 4_000_000_000u64}))["items"], json!([]));
}

#[test]
fn footage_without_sound_without_picture_and_silent() {
    let mut s = Session::default();
    let mute = add(&mut s, "mute", &Scripted::new(30.0, true, false, story));
    let r = run(&mut s, json!({"item": mute, "wait": true}));
    assert!(r["stretches"].as_array().unwrap().iter().all(|x| x.get("sound").is_none() && x.get("picture").is_some()), "{r}");
    assert!(r.get("usualDb").is_none());
    let audio = add(&mut s, "audio", &Scripted::new(80.0, false, true, story));
    let r = run(&mut s, json!({"item": audio, "wait": true}));
    assert!(r["stretches"].as_array().unwrap().iter().all(|x| x.get("picture").is_none()));
    assert!(!r.to_string().contains("story.board\""), "{r}");
    let silent = add(&mut s, "silent", &Scripted::new(30.0, true, true, |_| (90, 0.0, 0.0)));
    let r = run(&mut s, json!({"item": silent, "wait": true}));
    let one = r["stretches"].as_array().unwrap();
    assert_eq!((one.len(), one[0]["sound"].as_str(), r.get("lookAt")), (1, Some("silent"), None), "{r}");
    // shorter than one step, and shorter than a frame
    for t in [0.3, 0.001] {
        let short = add(&mut s, "short", &Scripted::new(t, true, true, story));
        assert_eq!(run(&mut s, json!({"item": short, "wait": true}))["stretches"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn hours_of_footage_are_sampled_not_read_through() {
    let mut s = Session::default();
    let src = Scripted::new(3.0 * 3600.0, true, true, |t| (100, 0.0, if t > 7000.0 { 0.4 } else { 0.01 }));
    let item = add(&mut s, "long", &src);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    let (frames, sounds) = src.reads();
    assert!(frames <= 600 && sounds <= 3600 / 5 + 10, "{frames} {sounds}");
    assert!(r["stretches"].as_array().unwrap().len() <= 40);
    assert_eq!(r["sampled"]["soundShare"], 0.33);
    assert_eq!((at(&r, 3000.0)["sound"].as_str(), at(&r, 9000.0)["sound"].as_str()), (Some("steady"), Some("loud")));
    // a day and more: as far as one call goes, and it says so
    let src = Scripted::new(40.0 * 3600.0, true, true, story);
    let item = add(&mut s, "endless", &src);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert!(src.reads().0 <= 600 && r["notes"].to_string().contains("43200"), "{}", r["notes"]);
}

#[test]
fn broken_media_is_an_error_and_not_remembered() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    let item = add(&mut s, "a", &src);
    src.broken.store(true, Ordering::Relaxed);
    assert!(refused(&mut s, json!({"item": item, "wait": true})).contains("disk went away"));
    // it did not try every frame of it
    assert!(src.reads().0 <= 20, "{:?}", src.reads());
    src.broken.store(false, Ordering::Relaxed);
    src.panics.store(true, Ordering::Relaxed);
    refused(&mut s, json!({"item": item, "wait": true}));
    refused(&mut s, json!({"item": item}));
    assert_eq!(s.editorial.inspect.live.load(Ordering::Relaxed), 0);
    src.panics.store(false, Ordering::Relaxed);
    assert_eq!(run(&mut s, json!({"item": item, "wait": true}))["status"], "done");
}

#[test]
fn damaged_files_never_crash_it() {
    let dir = tmp_dir("inspect-damaged");
    let good = dir.join("good.mp4");
    make_movie(&good, DemoScene::Forest, 96, 54, 40);
    let bytes = std::fs::read(&good).unwrap();
    let mut s = Session::default();
    let item = import(&mut s, &good);
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert_eq!(r["status"], "done", "{r}");
    let mut seed = 0x1234_5678_9abc_def1u64;
    let mut random = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for k in 0..24 {
        let mut b = bytes.clone();
        if k % 3 == 0 {
            b.truncate(random(b.len()));
        } else {
            for _ in 0..=random(60) {
                let i = random(b.len());
                b[i] ^= 1 << random(8);
            }
        }
        std::fs::write(&good, &b).unwrap();
        // measured or refused; the project's own idea of the file is out of date by now
        let _ = s.execute(CMD, json!({"item": item, "wait": true}));
        let _ = s.execute("editorial.music", json!({"item": item, "wait": true}));
    }
    std::fs::write(&good, b"not a movie").unwrap();
    refused(&mut s, json!({"item": item, "wait": true}));
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_subclip_is_mapped_within_its_range_from_its_parents_chunks() {
    let mut s = Session::default();
    let src = Scripted::new(80.0, true, true, story);
    let parent = add(&mut s, "a", &src);
    let mut p = (*s.project).clone();
    let range = filmagic_time::TimeRange::new(Tick::from_seconds_f64(18.0), Tick::from_seconds_f64(14.0));
    let sub = p.add_item("sub", Label::Iris, ItemKind::Subclip { parent: ItemId(parent), range, restrict_trims: true }, None).0;
    s.project = Arc::new(p);
    // loud is loud for the footage as a whole, once that is known
    run(&mut s, json!({"item": parent, "wait": true}));
    let r = run(&mut s, json!({"item": sub, "wait": true}));
    assert_eq!((r["fromSeconds"].as_f64(), r["toSeconds"].as_f64()), (Some(18.0), Some(32.0)), "{r}");
    assert_eq!(at(&r, 25.0)["sound"], "loud");
    assert!(refused(&mut s, json!({"item": sub, "toSeconds": 10})).contains("18"));
}

#[test]
fn the_cache_is_bounded_and_drops_what_was_used_longest_ago() {
    let mut c = Cache::default();
    let key = |chunk| Key { media: 1, level: Level::Sound { read: 30 }, chunk };
    let part = || Part::Sound(Arc::new(Sound { bins: vec![Bin { db: 0.0, peak: 0.0 }; 100_000], speech: vec![] }));
    for i in 0..200 {
        c.put(key(i), part());
        c.get(&key(0));
        assert!(c.bytes <= CACHE_BYTES);
    }
    assert!(c.get(&key(0)).is_some() && c.get(&key(199)).is_some() && c.get(&key(1)).is_none());
    assert_eq!(c.bytes, c.parts.values().map(|p| p.1.bytes()).sum::<usize>());
}

/// Within the stretch a sample stands for, the frame that needs no other is read; where there is
/// none, the sample's own.
#[test]
fn frames_that_decode_alone_are_preferred() {
    let looks = |keys: u64| {
        let mut s = Session::default();
        let src = Scripted::new(300.0, true, false, story);
        src.keys.store(keys, Ordering::Relaxed);
        let item = add(&mut s, "long", &src);
        run(&mut s, json!({"item": item, "wait": true}));
        // (the second frame of each pair is there for movement)
        let asked = lock(&src.asked).clone();
        asked.chunks(2).map(|p| p[0]).collect::<Vec<_>>()
    };
    let plain = looks(0);
    assert_eq!(plain.get(..3), Some(&[0.0, 2.0, 4.0][..]));
    let near = looks(3);
    assert_eq!(near.len(), plain.len(), "as many places are looked at");
    // 2 to 4 s has the one at 3 s, 4 to 6 s has none before 6
    assert_eq!(near.get(..5), Some(&[0.0, 3.0, 4.0, 6.0, 9.0][..]));
    assert!(near.iter().zip(&plain).all(|(n, p)| (0.0..2.0).contains(&(n - p))), "each within its own stretch");
}
