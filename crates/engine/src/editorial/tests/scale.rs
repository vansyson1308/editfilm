//! A long film: hundreds of decisions and thousands of notes stay workable, and a change to one of
//! them costs one.

use web_time::Instant;

use super::*;

const SHOTS: usize = 300;

/// `cargo test -p filmagic-engine --lib a_long_film -- --nocapture` prints the times. The limits
/// here are only there to notice something that grows out of all proportion.
#[test]
fn a_long_film_with_thousands_of_notes_is_changed_one_title_at_a_time() {
    let mut k = Kit::new();
    let mut times: Vec<(&str, f64)> = Vec::new();
    let mut timed = |k: &mut Kit, what: &'static str, id: &str, p: Value| {
        let t = Instant::now();
        let r = k.ok(id, p);
        times.push((what, t.elapsed().as_secs_f64() * 1000.0));
        r
    };
    k.ok("editorial.begin", json!({"request": "x"}));
    for _ in 0..30 {
        let some: Vec<Value> = (0..100)
            .map(|i| json!({"item": k.bike, "fromSeconds": f64::from(i % 19), "toSeconds": f64::from(i % 19) + 0.5, "text": format!("something small, number {i}"), "basis": "watched"}))
            .collect();
        timed(&mut k, "annotate 100", "editorial.annotate", json!({"observations": some}));
    }
    let shots: Vec<Value> = (0..SHOTS)
        .map(|i| {
            let from = f64::from(u32::try_from(i % 16).unwrap());
            json!({"id": format!("s{i}"), "item": k.bike, "fromSeconds": from, "toSeconds": from + 2.0, "reason": "r"})
        })
        .collect();
    let titles: Vec<Value> = (0..SHOTS)
        .step_by(10)
        .map(|i| json!({"id": format!("t{i}"), "text": "A title", "at": {"shot": format!("s{i}")}, "seconds": 1.8, "reason": "r"}))
        .collect();
    let plan = json!({"premise": "p", "shots": shots, "titles": titles,
        "cues": [{"id": "tune", "role": "music", "item": k.music, "from": {"shot": "s0"}, "to": {"shot": "s8", "edge": "end"}, "gainDb": -15.0, "reason": "r"}]});
    let r = timed(&mut k, "plan 300 shots", "editorial.plan", json!({"set": plan}));
    assert_eq!(r["ok"], true, "{r}");
    timed(&mut k, "validate", "editorial.validate", json!({}));
    timed(&mut k, "build", "editorial.apply", json!({}));
    let before = k.story("v1");
    assert_eq!(before.len(), SHOTS);
    let r = timed(&mut k, "revise one title", "editorial.revise", json!({"hypothesis": "h", "patch": [{"op": "change", "id": "t100", "text": "Another"}]}));
    assert_eq!(k.story("v2"), before);
    assert!(r["changed"].to_string().len() < 2000, "{r}");
    timed(&mut k, "revise one shot", "editorial.revise", json!({"hypothesis": "h", "patch": [{"op": "change", "id": "s150", "toSeconds": 7.0}]}));
    timed(&mut k, "compare", "editorial.compare", json!({"a": "v1", "b": "v3"}));
    let r = timed(&mut k, "status", "editorial.status", json!({}));
    println!("status is {} bytes", r.to_string().len());
    assert!(r.to_string().len() < 40_000, "a status an agent can read: {} bytes", r.to_string().len());
    println!("notebook is {} bytes", serde_json::to_string(&k.s.project.editorial).unwrap().len());
    for (what, ms) in &times {
        println!("{what}: {ms:.1} ms");
        assert!(*ms < 30_000.0, "{what} took {ms:.0} ms");
    }
}
