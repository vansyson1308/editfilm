//! From a casual request to a delivered film, over the public MCP interface and nothing else: the
//! messages below are what a client sends and what it gets back.
//!
//! What an agent would see, hear and decide is written in (a scripted editor, not a model): the
//! test shows that the way through is there, real and complete. It does not show that the film is
//! good.

use std::path::{Path, PathBuf};

use super::*;

const SR: u32 = 48_000;

/// A voice-like sound over `[a, b)`: harmonics of 140 Hz at a syllable rate of 4 Hz.
fn voice(x: &mut [f32], a: f64, b: f64) {
    use std::f64::consts::TAU;
    for (i, v) in x.iter_mut().enumerate() {
        let t = i as f64 / f64::from(SR);
        if t >= a && t < b {
            let tone: f64 = (1..8).map(|k| (TAU * 140.0 * f64::from(k) * t).sin() / f64::from(k)).sum();
            *v += (0.12 * (0.5 + 0.5 * (TAU * 4.0 * t).sin()) * tone) as f32;
        }
    }
}

/// Real files in `dir`: two short movies with sound, written by Filmagic's own encoder, and a
/// piece of music at 120 beats a minute.
fn footage(dir: &Path) -> Vec<PathBuf> {
    let mut s = Session::default();
    let pictures = ["#264653", "#e9c46a", "#e76f51", "#2a9d8f"].map(|c| s.execute("file.newColorMatte", json!({"color": c})).unwrap()["item"].clone());
    let mut out = Vec::new();
    for (k, (name, seconds, spoken)) in [("ride", 16.0, &[(2.0, 4.0), (9.0, 11.5)][..]), ("garden", 8.0, &[][..])].into_iter().enumerate() {
        let n = (seconds * f64::from(SR)) as usize;
        let mut x: Vec<f32> = (0..n).map(|i| 0.002 * ((i * 7919 % 1000) as f32 / 500.0 - 1.0)).collect();
        spoken.iter().for_each(|(a, b)| voice(&mut x, *a, *b));
        let wav = dir.join(format!("{name}.wav"));
        std::fs::write(&wav, wav16(&x, SR)).unwrap();
        let sound = s.execute("file.import", json!({"paths": [wav]})).unwrap()["items"][0].clone();
        s.execute("file.newSequence", json!({"name": name, "width": 320, "height": 180, "fps": 25, "video": 1, "audio": 1})).unwrap();
        for i in 0..(seconds / 4.0) as u32 {
            let item = &pictures[(k + i as usize) % pictures.len()];
            s.execute("timeline.place", json!({"item": item, "track": "V1", "time": {"seconds": 4 * i}, "duration": {"seconds": 4}, "audio": false})).unwrap();
        }
        s.execute("timeline.place", json!({"item": sound, "track": "A1", "time": 0})).unwrap();
        let mov = dir.join(format!("{name}.mov"));
        s.execute("file.exportMedia", json!({"path": mov, "format": "prores", "wait": true})).unwrap();
        out.push(mov);
    }
    let music: Vec<f32> = (0..SR as usize * 30)
        .map(|i| {
            let t = i as f64 / f64::from(SR);
            let beat = (-(t % 0.5) * 12.0).exp() * (std::f64::consts::TAU * 110.0 * t).sin();
            (0.3 * beat + 0.05 * (std::f64::consts::TAU * 330.0 * t).sin()) as f32
        })
        .collect();
    let wav = dir.join("guitar.wav");
    std::fs::write(&wav, wav16(&music, SR)).unwrap();
    out.push(wav);
    out
}

/// A scripted client.
struct Agent {
    c: Client,
    id: u64,
}

impl Agent {
    async fn tool(&mut self, name: &str, p: Value) -> Value {
        self.id += 1;
        let t = std::time::Instant::now();
        let r = self.c.call(self.id, name, p.clone()).await;
        println!("{:>6} ms  {name} {}", t.elapsed().as_millis(), p["id"].as_str().unwrap_or_default());
        assert!(r["result"].is_object() && r["result"]["isError"] != true, "{name} {p}: {r}");
        r["result"].clone()
    }
    async fn run(&mut self, command: &str, params: Value) -> Value {
        let r = self.tool("command_run", json!({"id": command, "params": params})).await;
        serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap()
    }
    /// The frames of a stretch, as a client gets them: a picture, and what is in it.
    async fn look(&mut self, p: Value) -> Value {
        let r = self.tool("story_board", p).await;
        assert_eq!(r["content"][0]["type"], "image", "{r}");
        r
    }
}

fn next_command(r: &Value) -> &str {
    r["next"][0]["command"].as_str().unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread")]
async fn from_a_casual_request_to_a_delivered_film() {
    let t = std::time::Instant::now();
    let dir = tempfile::tempdir().unwrap();
    let files = {
        let d = dir.path().to_path_buf();
        tokio::task::spawn_blocking(move || footage(&d)).await.unwrap()
    };
    println!("footage made after {} ms", t.elapsed().as_millis());
    let mut c = Client::start(Session::default());
    // an agent that has only the server's own words to go by
    let init = c.init().await;
    assert!(init["result"]["instructions"].as_str().unwrap().contains("editorial.begin"), "{init}");
    let mut a = Agent { c, id: 0 };
    let r = a.run("guide.find", json!({"goal": "make a nice film of my son learning to ride a bike"})).await;
    assert_eq!(r["topics"][0]["steps"][0]["command"], "editorial.begin", "{r}");

    // 1, 3: the request in the person's words, and what is only supposed
    let request = "Can you make something nice out of these? It's Minh learning to ride. Not too much, keep it real.";
    let r = a
        .run(
            "editorial.begin",
            json!({"request": request, "inferred": {"audience": "family"}, "inferredRules": {"music": "restrained", "effects": "none"}, "genres": ["family"]}),
        )
        .await;
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("understand"), "file.import"), "{r}");
    // 2, 4: the footage, an overview first
    let r = a.tool("media_import", json!({"paths": files})).await;
    let r: Value = serde_json::from_str(r["content"][0]["text"].as_str().unwrap()).unwrap();
    let [ride, garden, music] = [0, 1, 2].map(|i| r["items"][i].as_u64().unwrap());
    let r = a.run("editorial.inspect", json!({})).await;
    assert!(r.to_string().contains("ride.mov"), "{r}");
    let r = a.run("editorial.inspect", json!({"item": ride, "wait": true})).await;
    assert!(r["lookAt"].as_array().is_some_and(|l| !l.is_empty()) && r["note"].to_string().contains("not understood"), "{r}");
    a.look(json!({"item": ride, "count": 8, "width": 96})).await;
    a.look(json!({"item": garden, "count": 4, "width": 96})).await;
    // 5: closer where something may happen
    a.look(json!({"item": ride, "from_seconds": 8.0, "to_seconds": 12.0, "fps": 2, "width": 96})).await;
    let r = a.run("audio.speechSegments", json!({"item": ride})).await;
    assert!(r["segments"].as_array().is_some_and(|s| !s.is_empty()), "{r}");
    // 6: what was seen and measured, each with its basis
    let r = a
        .run(
            "editorial.annotate",
            json!({"observations": [
                {"item": ride, "fromSeconds": 2.0, "toSeconds": 4.0, "text": "somebody speaks", "claim": "fact", "basis": "measured"},
                {"item": ride, "fromSeconds": 9.0, "toSeconds": 11.5, "text": "a second voice", "claim": "fact", "basis": "measured", "tags": ["voice"]},
                {"item": ride, "fromSeconds": 9.0, "toSeconds": 11.5, "text": "this may be the laugh the person will want", "claim": "interpretation", "basis": "reasoned", "confidence": 0.5},
                {"item": garden, "fromSeconds": 0.0, "toSeconds": 8.0, "text": "a quiet place, nobody in it", "basis": "frames"},
            ]}),
        )
        .await;
    assert_eq!((r["added"].as_array().map(Vec::len), r["stage"].as_str()), (Some(4), Some("select")), "{r}");
    let heard = r["added"][1].clone();
    // 7: moments, one of them protected
    let r = a
        .run(
            "editorial.moments",
            json!({"add": [
                {"title": "hold on", "item": ride, "fromSeconds": 1.6, "toSeconds": 4.2, "standing": "supporting", "meaning": "somebody is there"},
                {"title": "the laugh", "item": ride, "fromSeconds": 8.0, "toSeconds": 11.8, "standing": "essential", "protect": {"picture": true, "sound": true, "reason": "what they will want to hear again"}, "meaning": "it went well", "evidence": [heard]},
                {"title": "the garden", "item": garden, "fromSeconds": 1.0, "toSeconds": 4.0, "standing": "optional"},
            ]}),
        )
        .await;
    let ids: Vec<Value> = r["added"].as_array().unwrap().clone();
    // 11: the music is looked at before it is used
    let r = a.run("editorial.music", json!({"item": music, "wait": true})).await;
    assert!((r["tempo"]["bpm"].as_f64().unwrap() - 120.0).abs() < 4.0, "{r}");
    // 8, 9: a story of three beats, and shots that each have a reason
    let r = a
        .run(
            "editorial.plan",
            json!({"set": {
                "premise": "Somebody lets go, and it works",
                "ending": {"kind": "fade", "frames": 20, "reason": "the afternoon is over"},
                "beats": [
                    {"id": "held", "purpose": "he is held", "feeling": "safe"},
                    {"id": "free", "purpose": "he is not held any more", "feeling": "joy", "claim": "he laughs", "evidence": [heard]},
                    {"id": "after", "purpose": "the place stays", "feeling": "calm"},
                ],
                "shots": [
                    {"id": "hold", "beat": "held", "moment": ids[0], "reason": "a hand and a voice"},
                    {"id": "laugh", "beat": "free", "moment": ids[1], "reason": "all of it, from the breath before", "cut": {"kind": "J", "frames": 8, "reason": "we hear it coming"}},
                    {"id": "garden", "beat": "after", "moment": ids[2], "reason": "quiet again"},
                ],
                "cues": [{"id": "guitar", "role": "music", "item": music, "from": {"shot": "hold"}, "to": {"shot": "garden", "edge": "end"}, "gainDb": -14.0, "fadeOutSeconds": 1.0, "reason": "a thread through the three places", "licence": "recorded by the family"}],
                "titles": [{"id": "name", "text": "Minh tập xe", "at": {"shot": "hold", "offsetSeconds": 0.2}, "seconds": 2.0, "reason": "whose day it is"}],
            }}),
        )
        .await;
    assert_eq!((r["ok"].as_bool(), next_command(&r)), (Some(true), "editorial.validate"), "{r}");
    let r = a.run("editorial.validate", json!({"dryRun": true})).await;
    assert!(r["dryRun"]["steps"].as_array().is_some_and(|s| !s.is_empty()), "{r}");
    // 10: a real sequence
    let r = a.run("editorial.apply", json!({"name": "Minh, first cut"})).await;
    assert_eq!((r["version"].as_str(), next_command(&r)), (Some("v1"), "editorial.review"), "{r}");
    let q = a.run("sequence.inspect", json!({})).await;
    assert!(q.to_string().contains("Minh, first cut"), "{q}");
    // 12: a draft that can be looked at
    a.look(json!({"width": 96})).await;
    let draft = dir.path().join("draft.mp4");
    a.run("file.exportMedia", json!({"path": draft, "draft": true, "wait": true})).await;
    assert!(std::fs::metadata(&draft).unwrap().len() > 1000);
    // 13: criticism that says what it rests on
    let r = a.run("editorial.review", json!({})).await;
    assert!(r["coverage"]["framesOfThisCut"].as_u64() >= Some(3) && r["measured"]["mix"]["mix"].is_object(), "{r}");
    let r = a
        .run(
            "editorial.review",
            json!({"findings": [{"seat": "sound", "severity": "important", "text": "music from the first frame to the last: the laugh is one more thing in it", "basis": ["measured", "reasoned"], "decisions": ["guitar"], "suggestion": "let it stop before the laugh"}],
                   "strengths": ["the laugh is whole, with the breath before it"]}),
        )
        .await;
    assert_eq!((r["stage"].as_str(), next_command(&r)), (Some("revise"), "editorial.revise"), "{r}");
    let finding = r["added"][0].clone();
    // 14: a revision that touches one decision
    let r = a
        .run(
            "editorial.revise",
            json!({"hypothesis": "when the music stops, the laugh is the loudest thing in the film", "settles": [finding],
                   "patch": [{"op": "change", "id": "guitar", "to": {"shot": "hold", "edge": "end"}}]}),
        )
        .await;
    assert_eq!((r["version"].as_str(), &r["changed"], r["kept"].as_u64()), (Some("v2"), &json!(["guitar"]), Some(4)), "{r}");
    // 15: against the version before
    let r = a.run("editorial.compare", json!({})).await;
    assert!(r["a"]["figures"]["musicShare"].as_f64() > Some(0.9) && r["b"]["figures"]["musicShare"].as_f64() < Some(0.4), "{r}");
    assert_eq!(r["decisions"]["changed"][0]["id"], "guitar", "{r}");
    // 16: back, and forward again
    a.run("edit.undo", json!({})).await;
    assert_eq!(a.run("editorial.status", json!({})).await["current"], "v1");
    a.run("edit.redo", json!({})).await;
    let r = a.run("editorial.status", json!({})).await;
    assert_eq!((r["current"].as_str(), r["stage"].as_str()), (Some("v2"), Some("critique")), "{r}");
    a.look(json!({"width": 96})).await;
    a.run("editorial.review", json!({"strengths": ["the laugh stands alone"]})).await;
    // 17: the film
    let r = a.run("editorial.finish", json!({})).await;
    assert_eq!((r["ready"].as_bool(), r["export"]["command"].as_str()), (Some(true), Some("file.exportMedia")), "{r}");
    let film = dir.path().join("minh.mp4");
    a.run("file.exportMedia", json!({"path": film, "wait": true})).await;
    // 18: what to tell the person, in plain words, and what nobody checked
    let r = a.run("editorial.finish", json!({"exported": film})).await;
    assert_eq!(r["summary"]["askedFor"].as_str().map(|t| t.contains("keep it real")), Some(true), "{r}");
    assert_eq!(r["summary"]["keptWhole"], json!(["the laugh"]), "{r}");
    assert!(r["notChecked"].to_string().contains("nobody listened"), "{r}");
    let r = a.run("editorial.status", json!({})).await;
    assert_eq!(r["versions"][1]["exports"], json!(["minh.mp4"]), "the name, not the folder: {r}");
    // the file is a film of the right length, by our own reader
    let mut s = Session::default();
    let i = s.execute("file.import", json!({"paths": [film]})).unwrap()["items"][0].as_u64().unwrap();
    let got = s.project.items[&filmagic_engine::project::ItemId(i)].duration().seconds();
    assert!((got - 9.4).abs() < 0.1, "{got} s");
}

/// The playbook can be read without knowing its command.
#[tokio::test(flavor = "multi_thread")]
async fn the_playbook_is_a_resource() {
    let mut c = Client::start(Session::default());
    c.init().await;
    let r = c.ask(json!({"jsonrpc":"2.0","id":1,"method":"resources/read","params":{"uri":EDITORIAL_URI}})).await;
    let text = r["result"]["contents"][0]["text"].as_str().unwrap();
    assert!(text.contains("What would be lost if this silence disappeared?") && text.contains("editorial.begin"), "{text}");
}

/// A precise request goes straight to its command: nothing asks for a brief first.
#[tokio::test(flavor = "multi_thread")]
async fn a_precise_edit_needs_no_brief() {
    let mut c = Client::start(demo());
    c.init().await;
    let mut a = Agent { c, id: 0 };
    let r = a.run("sequence.addEditAllTracks", json!({"seconds": 2.0})).await;
    assert!(r["cuts"].as_u64() >= Some(2) && r.get("stage").is_none(), "{r}");
}
