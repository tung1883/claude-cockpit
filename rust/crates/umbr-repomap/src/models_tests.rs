use super::*;

fn host() -> crate::Host {
    // process numbers come round again, and what an earlier run approved must not count in this one
    static DIR: std::sync::OnceLock<std::path::PathBuf> = std::sync::OnceLock::new();
    let dir = DIR.get_or_init(|| std::env::temp_dir().join(format!("umbr-models-data-{}", uuid::Uuid::new_v4().simple())));
    crate::Host { data_dir: dir.clone(), drop_env: vec!["UMBR_REPOMAP_DROPPED".to_string()] }
}

#[test]
fn a_page_names_its_models_in_comments() {
    let page = "# Hand off\n\n<!-- umbr:model docs/models/handoff.qnt main=locked invariant=safe -->\n  <!--cockpit:model docs/models/handoff.qnt invariant=safe main=unlocked-->\n<!-- cockpit:model ../secret.qnt main=a invariant=b -->\n<!-- cockpit:model m.qnt main=a;rm invariant=b -->\n<!-- cockpit:model m.tla main=a invariant=b -->\n<!-- other -->\n";
    let (found, bad) = refs_in(page);
    assert_eq!(found, [
        ModelRef { path: "docs/models/handoff.qnt".into(), main: "locked".into(), invariant: "safe".into() },
        ModelRef { path: "docs/models/handoff.qnt".into(), main: "unlocked".into(), invariant: "safe".into() },
    ]);
    assert_eq!(bad.len(), 3, "outside the repository, an odd name, not Quint: {bad:?}");
}

const HOLDS: &str = "Model checking completed. No error has been found.\n  Estimates of the probability ...\n298288 states generated, 240784 distinct states found, 0 states left on queue.\nThe depth of the complete state graph search is 29.\n";

const VIOLATED: &str = "Finished computing initial states: 16 distinct states generated at 2026-11-28 11:33:02.
Error: Invariant q_inv is violated.
Error: The behavior up to this point is:
State 1: <Initial predicate>
/\\ unlocked_handoff_todo = << {\"subagents\", \"tasks\"},
   {\"subagents\", \"tasks\"} >>
/\\ unlocked_handoff_pc = <<\"start\", \"start\">>
/\\ unlocked_handoff_holder = 0

State 2: <unlocked_handoff_lock(1) line 122, col 3 to line 135, col 54 of module unlocked>
/\\ unlocked_handoff_todo = <<{\"tasks\"}, {\"subagents\", \"tasks\"}>>
/\\ unlocked_handoff_pc = <<\"check\", \"start\">>
/\\ unlocked_handoff_holder = 0

1008491 states generated, 509168 distinct states found, 158487 states left on queue.
The depth of the complete state graph search is 17.
";

#[test]
fn what_tlc_printed_is_read() {
    let modules = ["handoff".to_string(), "unlocked".to_string()];
    assert_eq!(read_output(HOLDS, "locked", &modules), (Verdict::Holds, Some(240784), Vec::new()));
    let (verdict, states, trace) = read_output(VIOLATED, "unlocked", &modules);
    assert_eq!((verdict, states), (Verdict::Violated, Some(509168)));
    assert_eq!(trace.iter().map(|s| s.action.as_str()).collect::<Vec<_>>(), ["start", "lock(1)"]);
    assert_eq!(trace[0].values, [("holder".to_string(), "0".to_string()), ("pc".to_string(), "[start, start]".to_string()), ("todo".to_string(), "[{subagents, tasks}, {subagents, tasks}]".to_string())]);
    assert_eq!(read_output("error: [QNT404] Name 'x' not found", "m", &modules).0, Verdict::Error);
}

#[test]
fn a_result_is_about_the_model_as_it_was() {
    let root = crate::repomap::tests::repo("models", &[("m.qnt", "module m {\n  var x: int\n}\n")]);
    let model = ModelRef { path: "m.qnt".into(), main: "m".into(), invariant: "ok".into() };
    assert!(status(&host(), &root, std::slice::from_ref(&model))[0].latest.is_none());
    let check = Check { model: model.clone(), hash: hash_of(&root, &model).unwrap(), verdict: Verdict::Holds, states: Some(3), started: 0, seconds: 1.0, trace: Vec::new(), output: String::new() };
    save(&host(), &root, &check).unwrap();
    assert!(status(&host(), &root, std::slice::from_ref(&model))[0].current);
    // Line endings alone are not a change; anything else is.
    std::fs::write(root.join("m.qnt"), "module m {\r\n  var x: int\r\n}\r\n").unwrap();
    assert!(status(&host(), &root, std::slice::from_ref(&model))[0].current);
    std::fs::write(root.join("m.qnt"), "module m {\n  var y: int\n}\n").unwrap();
    let now = &status(&host(), &root, std::slice::from_ref(&model))[0];
    assert!(!now.current && now.latest.is_some());
    std::fs::remove_file(root.join("m.qnt")).unwrap();
    assert!(status(&host(), &root, &[model])[0].hash.is_none());
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(host().data_dir);
}
