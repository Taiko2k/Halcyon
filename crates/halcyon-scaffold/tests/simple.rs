//! Simple gizmos, from the function to the result.

mod common;

use common::{Place, wait};
use halcyon_scaffold::{Event, Folders, Input, Root, Runner, SIMPLE, Simple, TempStore, find};
use serde_json::json;

fn simple(code: &str) -> Simple {
    serde_json::from_value(json!({
        "id": "shout", "name": "Shout", "action": "Shout", "code": code,
        "inputs": [{ "id": "words", "label": "Words", "type": "text" }, { "id": "end", "label": "End", "type": "choice", "choices": ["!", "?"] },
            { "id": "more", "label": "More", "type": "file", "extensions": ["txt"], "optional": true }]
    })).unwrap()
}

#[test]
fn one_is_built_and_works() {
    let place = Place::new();
    let root = place.0.join("own");
    simple("import os\nprint('noise')\ndef run(inputs, out):\n    if inputs['words'] == 'no': raise ValueError('not that')\n    if inputs['words'] == 'sleep':\n        import time; time.sleep(60)\n    if inputs['more']: return open(inputs['more']).read()\n    return inputs['words'].upper() + inputs['end']\n").build(&root).unwrap();
    let found = find(&[Root { path: root, builtin: false }], |s| !s.builtin);
    assert!(found.problems.is_empty() && found.scaffolds[0].gizmos[0].speak, "{:?}", found.problems);
    let r = Runner::new(found.scaffolds, Folders { temp: TempStore::new(&place.0.join("temp")).unwrap(), data: place.0.join("data") }).unwrap();
    r.gizmo_taken("shout", "g", SIMPLE, None);
    r.run("shout", "g");
    let missing = wait(&r, 10.0, |e| if let Event::Failed { inputs, .. } = e { Some(inputs.clone()) } else { None });
    assert_eq!(missing, ["words"]);
    let result = |e: &Event| if let Event::Result { files, .. } = e { Some(std::fs::read_to_string(&files[0]).unwrap()) } else { None };
    r.input("shout", "g", "words", Input::Text("hey".into()));
    r.choose("shout", "g", "end", "?");
    r.run("shout", "g");
    assert_eq!(wait(&r, 10.0, result), "HEY?");
    r.spoken("shout", "g", "no");
    let (text, detail) = wait(&r, 10.0, |e| if let Event::Failed { text, detail, .. } = e { Some((text.clone(), detail.clone())) } else { None });
    assert!(text.contains("not that") && detail.contains("gizmo.py"), "{text} {detail}");
    // One that takes too long can be stopped, and the next one runs.
    let long = r.spoken("shout", "g", "sleep");
    wait(&r, 10.0, |e| matches!(e, Event::Progress { job, .. } if *job == long).then_some(()));
    r.cancel(long);
    r.spoken("shout", "g", "yes");
    assert_eq!(wait(&r, 10.0, result), "YES?");
    let file = place.0.join("a.txt");
    std::fs::write(&file, "from a file").unwrap();
    r.input("shout", "g", "more", Input::Files(vec![file]));
    r.run("shout", "g");
    assert_eq!(wait(&r, 10.0, result), "from a file");
    r.shut_down();
}

#[test]
fn a_wrong_one_is_refused_and_an_older_one_is_kept() {
    let place = Place::new();
    let root = place.0.join("own");
    let good = "def run(inputs, out):\n    return 'x'\n";
    let mark = place.0.join("ran");
    for (code, why) in [("def run(inputs, out:\n", "line 1"), ("x = 1", "run(inputs, out)"), (&format!("open({mark:?}, 'w')\n"), "run(inputs, out)")] {
        assert!(simple(code).build(&root).unwrap_err().contains(why));
    }
    assert!(!mark.exists(), "the code is only read");
    let bad = |change: &dyn Fn(&mut Simple)| {
        let mut s = simple(good);
        change(&mut s);
        s.build(&root).unwrap_err()
    };
    assert!(bad(&|s| s.id = "../x".into()).contains("not allowed"));
    assert!(bad(&|s| s.inputs[0].takes = "number".into()).contains("number"));
    assert!(bad(&|s| s.inputs[1].choices.clear()).contains("choices"));
    assert!(std::fs::read_dir(&root).map_or(0, |d| d.count()) == 0, "nothing is left");
    simple(good).build(&root).unwrap();
    simple("def run(inputs, out):\n    return 'y'\n").build(&root).unwrap();
    let old = std::fs::read_dir(root.join(".old")).unwrap().next().unwrap().unwrap().path();
    assert_eq!(std::fs::read_to_string(old.join("gizmo.py")).unwrap(), good);
    // What somebody else has made stays.
    std::fs::write(root.join("shout/main.py"), "mine").unwrap();
    assert!(simple(good).build(&root).unwrap_err().contains("another id"));
}
