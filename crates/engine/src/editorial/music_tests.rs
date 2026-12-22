//! `editorial.music` on generated sound files.

use std::path::{Path, PathBuf};
use std::time::Duration;

use filmagic_audio_dsp::remix::test_music;
use filmagic_audio_dsp::speech::test_signals::{noise, speech};

use super::*;
use crate::media_test_util::tmp_dir;

const SR: u32 = 48_000;

fn wav(dir: &Path, name: &str, x: &[f32]) -> PathBuf {
    let p = dir.join(name);
    std::fs::write(&p, filmagic_media::wav::write_wav16(x, 1, SR)).unwrap();
    p
}

fn import(s: &mut Session, p: &Path) -> u64 {
    s.execute("file.import", json!({"paths": [p.to_string_lossy()]})).unwrap()["items"][0].as_u64().unwrap()
}

fn run(s: &mut Session, p: Value) -> Value {
    s.execute(CMD, p.clone()).unwrap_or_else(|e| panic!("{p}: {e}"))
}

fn song(bars: usize) -> Vec<f32> {
    test_music(SR, 120.0, bars, 3).0.remove(0)
}

#[test]
fn a_song_gives_its_tempo_bars_and_parts() {
    let dir = tmp_dir("music-song");
    let mut s = Session::default();
    let item = import(&mut s, &wav(&dir, "song.wav", &song(24)));
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert_eq!((r["status"].as_str(), r["basis"].as_str()), (Some("done"), Some("measured")), "{r}");
    assert!((r["tempo"]["bpm"].as_f64().unwrap() - 120.0).abs() < 1.0 && r["tempo"]["confidence"].as_f64().unwrap() > 0.6, "{r}");
    assert_eq!(r["bars"]["beatsPerBar"], 4);
    assert!(r["beats"]["count"].as_u64().unwrap() >= 85 && r["beats"].get("atSeconds").is_none());
    assert!(!r["sections"].as_array().unwrap().is_empty() && r["energy"]["values"].as_array().unwrap().len() <= CURVE);
    assert!(!r["entries"].as_array().unwrap().is_empty() && !r["endings"].as_array().unwrap().is_empty());
    assert!(!r.to_string().contains("horus\""));
    // the beats, from what is kept
    let b = run(&mut s, json!({"item": item, "beats": true}));
    assert_eq!((b["cached"].as_bool(), b["beats"]["atSeconds"].as_array().unwrap().len() as u64), (Some(true), b["beats"]["count"].as_u64().unwrap()));
    assert!(
        b["bars"]["atSeconds"].as_array().unwrap().iter().all(|t| (t.as_f64().unwrap() / 2.0).fract().min(1.0 - (t.as_f64().unwrap() / 2.0).fract()) < 0.05)
    );
    // a part of it, in the media's own time
    let r = run(&mut s, json!({"item": item, "fromSeconds": 16, "toSeconds": 40, "wait": true}));
    assert_eq!((r["fromSeconds"].as_f64(), r["toSeconds"].as_f64()), (Some(16.0), Some(40.0)));
    assert!(r["beats"]["firstSeconds"].as_f64().unwrap() >= 16.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn a_clip_is_analysed_over_what_it_plays() {
    let dir = tmp_dir("music-clip");
    let mut s = Session::default();
    s.execute("file.newSequence", json!({"name": "M", "video": 1, "audio": 1, "fps": 25})).unwrap();
    let item = import(&mut s, &wav(&dir, "song.wav", &song(24)));
    let c = s.execute("timeline.place", json!({"item": item, "track": "A1", "seconds": 10.0})).unwrap()["clips"][0].as_u64().unwrap();
    s.execute("timeline.trim", json!({"clip": c, "edge": "in", "mode": "regular", "deltaFrames": 100})).unwrap();
    let r = run(&mut s, json!({"clip": c, "wait": true}));
    assert_eq!((r["clip"].as_u64(), r["fromSeconds"].as_f64(), r["addForSequenceSeconds"].as_f64()), (Some(c), Some(4.0), Some(10.0)), "{r}");
    assert!(s.execute(CMD, json!({"clip": 999_999})).is_err());
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn speech_noise_and_silence_get_no_made_up_grid() {
    let dir = tmp_dir("music-none");
    let mut s = Session::default();
    let talk = speech(40.0, SR, 0.4, |t| (t * 0.37).fract() > 0.22 && (t * 0.83 + (t * 0.21).sin()).fract() > 0.18);
    for (name, x) in [("talk.wav", talk), ("noise.wav", noise(20.0, SR, 0.2, 9))] {
        let item = import(&mut s, &wav(&dir, name, &x));
        let r = run(&mut s, json!({"item": item, "beats": true, "wait": true}));
        assert!(r["tempo"]["bpm"].is_null() && r["tempo"]["confidence"].as_f64().unwrap() < 0.35, "{r}");
        assert!(r.get("beats").is_none() && r.get("bars").is_none() && r["notes"].to_string().contains("no steady pulse"), "{r}");
    }
    let item = import(&mut s, &wav(&dir, "silent.wav", &vec![0.0; SR as usize * 4]));
    let r = run(&mut s, json!({"item": item, "wait": true}));
    assert!(r["silent"] == true && r.get("tempo").is_none() && r.get("entries").is_none(), "{r}");
    let item = import(&mut s, &wav(&dir, "scrap.wav", &song(1)[..4000]));
    assert_eq!(run(&mut s, json!({"item": item, "wait": true}))["status"], "done");
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn long_music_is_analysed_as_far_as_it_says_and_a_job_can_be_cancelled() {
    let dir = tmp_dir("music-long");
    let mut s = Session::default();
    let one = song(24);
    let long: Vec<f32> = one.iter().cycle().take(SR as usize * 620).copied().collect();
    let item = import(&mut s, &wav(&dir, "long.wav", &long));
    let r = run(&mut s, json!({"item": item}));
    let job = r["job"].as_u64().unwrap_or_else(|| panic!("{r}"));
    s.execute("jobs.cancel", json!({"job": job})).unwrap();
    let wait = |s: &mut Session, job: u64| {
        for _ in 0..6000 {
            let r = run(s, json!({"job": job}));
            if r["status"] != "running" {
                return r;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("job {job} never finished")
    };
    let first = wait(&mut s, job);
    assert!(first["status"] == "cancelled" || first["status"] == "done", "{first}");
    let t0 = std::time::Instant::now();
    let r = run(&mut s, json!({"item": item, "wait": true}));
    println!("ten minutes of music: {:?}", t0.elapsed());
    assert_eq!(r["toSeconds"], 600.0);
    assert!(r["notes"].to_string().contains("first 600 s"), "{}", r["notes"]);
    assert!((r["tempo"]["bpm"].as_f64().unwrap() - 120.0).abs() < 1.0);
    let _ = std::fs::remove_dir_all(dir);
}

#[test]
fn hostile_parameters_and_items_without_sound_are_refused() {
    let dir = tmp_dir("music-hostile");
    let mut s = Session::default();
    let item = import(&mut s, &wav(&dir, "song.wav", &song(8)));
    s.execute("file.newSequence", json!({"name": "S"})).unwrap();
    let seq = s.state.active_sequence.unwrap().0;
    let mute = dir.join("mute.mov");
    crate::media_test_util::make_shots_movie(&mute, &[(filmagic_media::DemoScene::Forest, 6)], 64, 36);
    let mute = import(&mut s, &mute);
    for p in [
        json!({}),
        json!([]),
        json!({"item": item, "clip": 1}),
        json!({"item": seq}),
        json!({"item": mute}),
        json!({"item": 77_777}),
        json!({"item": "a"}),
        json!({"item": item, "beats": 1}),
        json!({"item": item, "fromSeconds": "NaN"}),
        json!({"item": item, "fromSeconds": -2}),
        json!({"item": item, "fromSeconds": 9, "toSeconds": 3}),
        json!({"item": item, "toSeconds": 1e99}),
        json!({"item": item, "tempo": 120}),
        json!({"job": 4242}),
        json!({"job": 1, "item": item}),
    ] {
        assert!(s.execute(CMD, p.clone()).is_err(), "{p}");
    }
    let _ = std::fs::remove_dir_all(dir);
}
