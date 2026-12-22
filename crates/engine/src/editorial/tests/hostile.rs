//! Nothing an agent, or a stranger's project, can send brings Filmagic down or half changes a project.

use std::panic::{AssertUnwindSafe, catch_unwind};

use super::*;

fn try_run(k: &mut Kit, id: &str, p: &Value) -> crate::Result<Value> {
    catch_unwind(AssertUnwindSafe(|| k.s.execute(id, p.clone()))).unwrap_or_else(|_| panic!("{id} {p} panicked"))
}

fn commands() -> Vec<&'static str> {
    crate::commands::command_specs().iter().map(|c| c.id).filter(|id| id.starts_with("editorial.")).collect()
}

/// Nonsense of every type.
fn nonsense() -> Vec<Value> {
    let mut deep = json!("x");
    for _ in 0..200 {
        deep = json!([deep]);
    }
    vec![
        json!(null),
        json!(true),
        json!(-1),
        json!(0),
        json!(1.0e308),
        json!(-1.0e308),
        json!(u64::MAX),
        json!(i64::MIN),
        json!(""),
        json!("\u{0}\u{1b}[2J"),
        json!("ữ".repeat(50_000)),
        json!([]),
        json!({}),
        json!([[], {}, null]),
        json!([{}]),
        json!({"id": 5}),
        json!([{"op": "change"}]),
        deep,
    ]
}

#[test]
fn every_parameter_of_every_command_survives_nonsense() {
    let mut k = Kit::built();
    let keys = [
        "request",
        "brief",
        "inferred",
        "rules",
        "inferredRules",
        "clear",
        "genres",
        "maxCycles",
        "direction",
        "version",
        "observations",
        "change",
        "remove",
        "add",
        "query",
        "about",
        "tag",
        "claim",
        "limit",
        "offset",
        "standing",
        "group",
        "compare",
        "set",
        "patch",
        "part",
        "dryRun",
        "name",
        "base",
        "fresh",
        "hypothesis",
        "hands",
        "findings",
        "strengths",
        "settle",
        "settles",
        "sound",
        "feedback",
        "a",
        "b",
        "choose",
        "reject",
        "why",
        "exported",
        "anyway",
    ];
    let plan = k.s.project.editorial.as_ref().unwrap().plan.clone();
    for id in commands() {
        for bad in nonsense() {
            assert!(!bad.is_array() && !bad.is_string() || try_run(&mut k, id, &bad).is_err(), "{id} takes {bad}");
            for key in keys {
                let _ = try_run(&mut k, id, &json!({key: bad}));
            }
        }
        let e = try_run(&mut k, id, &json!({"no-such-parameter": 1})).unwrap_err().to_string();
        assert!(e.contains("no-such-parameter"), "{id}: {e}");
    }
    assert!(plan.is_some() && k.s.project.editorial.is_some());
}

#[test]
fn every_field_of_a_plan_survives_nonsense() {
    let mut k = Kit::planned();
    let whole = k.first_plan();
    let mut paths: Vec<Vec<String>> = Vec::new();
    fn walk(v: &Value, at: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
        out.push(at.clone());
        let next: Vec<(String, &Value)> = match v {
            Value::Object(o) => o.iter().map(|(k, v)| (k.clone(), v)).collect(),
            Value::Array(a) => a.iter().enumerate().map(|(i, v)| (i.to_string(), v)).collect(),
            _ => Vec::new(),
        };
        for (k, v) in next {
            at.push(k);
            walk(v, at, out);
            at.pop();
        }
    }
    walk(&whole, &mut Vec::new(), &mut paths);
    for path in &paths {
        for bad in nonsense() {
            let mut p = whole.clone();
            if let Some(x) = p.pointer_mut(&path.iter().map(|x| format!("/{x}")).collect::<String>()) {
                *x = bad.clone();
            }
            if try_run(&mut k, "editorial.plan", &json!({"set": p})).is_ok_and(|r| r["ok"] == true) && bad.is_number() {
                // what validation lets through must build, or be refused in words
                let _ = try_run(&mut k, "editorial.validate", &json!({"dryRun": true}));
            }
        }
    }
}

#[test]
fn a_treatment_cannot_reach_beyond_its_shot() {
    let mut k = Kit::planned();
    let other = k.bike;
    let t = |cmd: &str, params: Value| json!({"patch": [{"op": "change", "id": "ride", "treatments": [{"command": cmd, "params": params, "reason": "r"}]}]});
    for cmd in ["file.exportMedia", "file.open", "assets.install", "edit.clear", "editorial.apply", "prefs.set", "command.batch"] {
        let r = k.ok("editorial.plan", t(cmd, json!({"clip": "$clip"})));
        assert!(r["ok"] == false && r["errors"].to_string().contains("cannot be a treatment"), "{cmd}: {r}");
    }
    for params in [
        json!({"clip": other, "effect": "brightness_contrast"}),
        json!({"clips": ["$clip", 4], "effect": "brightness_contrast"}),
        json!({"effect": "brightness_contrast"}),
    ] {
        k.ok("editorial.plan", t("effects.apply", params.clone()));
        let before = k.s.project.clone();
        let e = k.refused("editorial.apply", json!({}));
        assert!(e.contains("treatment"), "{params}: {e}");
        assert_eq!(*before, *k.s.project);
    }
}

#[test]
fn a_notebook_from_a_damaged_project_is_no_danger() {
    use filmagic_project::editorial::{Anchor, Cue, Editorial, Shot, Span};
    let mut k = Kit::built();
    let hostile = |f: &dyn Fn(&mut Editorial)| {
        let mut e = (**k.s.project.editorial.as_ref().unwrap()).clone();
        f(&mut e);
        e
    };
    let wild = Span { from: Tick(i64::MAX), to: Tick(i64::MIN) };
    let damaged: Vec<Editorial> = vec![
        hostile(&|e| {
            let mut p = (**e.plan.as_ref().unwrap()).clone();
            p.shots.iter_mut().for_each(|x: &mut Shot| (x.span, x.speed) = (wild, f64::NAN));
            p.cues.iter_mut().for_each(|x: &mut Cue| (x.gain_db, x.from) = (f64::INFINITY, Anchor { shot: "nobody".into(), ..x.from.clone() }));
            e.plan = Some(std::sync::Arc::new(p));
        }),
        hostile(&|e| {
            // versions that are each other's parents, and one that is twice there
            let mut v = e.versions[0].clone();
            (v.id, v.parent) = ("v2".into(), Some("v1".into()));
            e.versions[0].parent = Some("v2".into());
            e.versions.push(v.clone());
            e.versions.push(v);
        }),
        hostile(&|e| {
            e.moments.iter_mut().for_each(|m| (m.span, m.item) = (wild, ItemId(u64::MAX)));
            e.next = u64::MAX;
            e.versions[0].tracks.clear();
            e.versions[0].built.clear();
        }),
        hostile(&|e| {
            let mut p = (*e.versions[0].plan).clone();
            p.shots.iter_mut().for_each(|x| x.id = "same".into());
            p.revision = u32::MAX;
            e.versions[0].plan = std::sync::Arc::new(p);
        }),
    ];
    for e in damaged {
        k.s.note(|x| {
            *x = e.clone();
            Ok(())
        })
        .unwrap();
        for id in commands() {
            let _ = try_run(&mut k, id, &json!({}));
        }
        let _ = try_run(&mut k, "editorial.revise", &json!({"hypothesis": "h", "patch": [{"op": "remove", "id": "tune"}]}));
        let _ = try_run(&mut k, "editorial.apply", &json!({"fresh": true}));
        let _ = try_run(&mut k, "editorial.compare", &json!({"choose": "v1"}));
    }
}
