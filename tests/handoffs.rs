mod support;

use std::path::{Path, PathBuf};
use std::process::Command;

struct Fixture(PathBuf);

impl Fixture {
    fn new(row: &str) -> Self {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = support::fixture_root()
            .join("test-fixtures/handoffs")
            .join(format!("{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(
            root.join("index.json"),
            r#"{"manifests":[{"path":"manifest.json"}]}"#,
        )
        .unwrap();
        std::fs::write(
            root.join("manifest.json"),
            format!(
                r#"{{"repo":"fixture","families":[{{"id":"a","kind":"assembler","artifact_types":["image"],"hand_offs":[{row}]}}]}}"#
            ),
        )
        .unwrap();
        Self(root)
    }

    fn index(&self) -> PathBuf {
        self.0.join("index.json")
    }

    fn receipt(&self, id: &str) -> artifact_route::Result<artifact_route::value::Value> {
        artifact_route::dispatch_observer(
            &"image".into(),
            None,
            &self.index().to_str().unwrap().into(),
            &id.into(),
        )
    }

    fn route(&self) -> artifact_route::Result<artifact_route::value::Value> {
        artifact_route::route("image", None, self.index().to_str().unwrap(), false)
    }

    fn dispatch(&self, id: &str) -> std::process::Output {
        self.run(&["--dispatch-observer", id])
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_route"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        command
            .args(["image", "--index"])
            .arg(self.index())
            .args(args)
            .output()
            .unwrap()
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        std::fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn nonobject_handoff_returns_a_library_error() {
    for row in [r#""draft""#, "true", "17", "[]"] {
        let fixture = Fixture::new(row);
        assert_eq!(fixture.route().unwrap_err(), "hand-off must be object");
    }
}

#[test]
fn nonobject_handoff_uses_the_cli_error_path() {
    for row in [r#""draft""#, "true", "17", "[]"] {
        let fixture = Fixture::new(row);
        let mut command = Command::new(env!("CARGO_BIN_EXE_route"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x08000000);
        }
        let output = command
            .args(["image", "--json", "--index"])
            .arg(fixture.index())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap().trim_end(),
            "route: hand-off must be object"
        );
    }
}

#[test]
fn null_and_empty_object_handoffs_keep_their_existing_normalization() {
    for row in ["null", "{}"] {
        let result = Fixture::new(row).route().unwrap();
        let handoff = &result["assemblers"][0]["hand_offs"][0];
        assert_eq!(
            handoff,
            &artifact_route::value::from_slice(br#"{"source":"declared","observers":[]}"#).unwrap()
        );
        assert_eq!(result["limits"].as_array().unwrap().len(), 1);
    }
}

#[test]
fn valid_object_handoffs_preserve_extensions_and_field_order() {
    let result = Fixture::new(r#"{"interim":"draft","judge":"suite","extension":{"z":1,"a":2}}"#)
        .route()
        .unwrap();
    let handoff = &result["assemblers"][0]["hand_offs"][0];
    assert_eq!(
        handoff.pretty(false),
        artifact_route::value::from_slice(
            br#"{"interim":"draft","judge":"suite","extension":{"z":1,"a":2},"source":"declared","observers":[]}"#
        )
        .unwrap()
        .pretty(false)
    );
    assert!(result["limits"].as_array().unwrap().is_empty());
}

#[test]
fn reference_assembler_switches_discovery_fallback_but_not_dispatch() {
    use serde_json::json;

    let fixture = Fixture::new("");
    let write = |status: &str| {
        let manifest = json!({"repo": "r", "families": [
            {"id": "photo", "path": "photo.md", "layer": "alignment", "artifact_types": ["image/photo"]},
            {"id": "a", "kind": "assembler", "status": status, "layer": "exploration",
             "artifact_types": ["image/text"], "hand_offs": []}
        ]});
        std::fs::write(fixture.0.join("manifest.json"), manifest.to_string()).unwrap();
    };
    let run_json = |args: &[&str]| {
        let output = fixture.run(args);
        assert!(output.status.success(), "{output:?}");
        serde_json::from_slice::<serde_json::Value>(&output.stdout).unwrap()
    };

    write("reference");
    let direct = run_json(&["--json", "--layer", "alignment"]);
    assert_eq!(direct["limits"], json!([]));
    assert_eq!(direct["assemblers"], json!([]));
    assert_eq!(direct["observers"][0]["id"], "r/photo");
    assert_eq!(direct["observers"][0]["named_by"], json!([]));

    let included = run_json(&["--json", "--layer", "alignment", "--include-reference"]);
    assert_eq!(included["limits"], json!([]));
    assert_eq!(included["assemblers"][0]["id"], "r/a");
    assert_eq!(included["observers"], json!([]));

    let dispatch = [
        "--layer",
        "alignment",
        "--include-reference",
        "--dispatch-observer",
        "r/photo",
    ];
    let receipt = run_json(&dispatch);
    assert_eq!(receipt["completion"], "complete");
    assert_eq!(receipt["observer"], direct["observers"][0]);

    write("active");
    let refused = fixture.run(&dispatch);
    assert_eq!(refused.status.code(), Some(2), "{refused:?}");
    assert!(refused.stdout.is_empty());
    assert!(String::from_utf8_lossy(&refused.stderr).contains("selected observer is not eligible"));
}

#[test]
fn dispatch_rejects_distinct_families_with_the_same_qualified_key() {
    use serde_json::json;

    let fixture = Fixture::new("");
    let select = |paths: &[&str]| {
        let manifests: Vec<_> = paths.iter().map(|path| json!({"path": path})).collect();
        let index = json!({"manifests": manifests});
        std::fs::write(fixture.index(), index.to_string()).unwrap();
    };
    let first = json!({"repo": "a/b", "families": [
        {"id": "c", "path": "first.md", "artifact_types": ["image"]}
    ]});
    std::fs::write(fixture.0.join("first.json"), first.to_string()).unwrap();
    let write_second = |path: &str| {
        let second = json!({"repo": "a", "families": [
            {"id": "b/c", "path": path, "artifact_types": ["image"]},
            {"id": "other", "path": "other.md", "artifact_types": ["image"]}
        ]});
        std::fs::write(fixture.0.join("second.json"), second.to_string()).unwrap();
    };
    write_second("second.md");

    select(&["first.json"]);
    check_dispatch(&fixture, "a/b/c", None);
    select(&["second.json"]);
    check_dispatch(&fixture, "a/b/c", None);
    check_dispatch(&fixture, "a/other", None);

    for paths in [["first.json", "second.json"], ["second.json", "first.json"]] {
        select(&paths);
        for id in ["a/b/c", "a/other"] {
            check_dispatch(&fixture, id, Some((2, "duplicate family ID")));
        }
    }

    // The colliding row's path is checked before its key.
    select(&["first.json", "second.json"]);
    write_second("/invalid");
    check_dispatch(&fixture, "a/b/c", Some((2, "family path must be relative")));
}

#[test]
fn dispatch_requires_complete_manifests_and_an_active_observer() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    let manifest = fixture.0.join("manifest.json");
    let write = |kind: &str, status: &str, named: &str| {
        std::fs::write(
            &manifest,
            format!(
                r#"{{"repo":"fixture","families":[
                {{"id":"a","kind":"assembler","artifact_types":["image"],
                  "hand_offs":[{{"interim":"draft","observers":["fixture/{named}"]}}]}},
                {{"id":"candidate","kind":"{kind}","status":"{status}","path":"observer.md"}}
            ]}}"#
            ),
        )
        .unwrap();
    };
    let dispatch = |id: &str| fixture.dispatch(id);
    write("observer", "active", "candidate");
    let output = dispatch("fixture/candidate");
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["schema"], "artifact-route/observer-dispatch/v1");
    assert_eq!(receipt["completion"], "complete");
    assert_eq!(receipt["observer"]["id"], "fixture/candidate");
    assert_eq!(receipt["observer"]["kind"], "observer");

    let refused = |id: &str, reason: &str| {
        let output = dispatch(id);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr).contains(reason),
            "{output:?}"
        );
    };
    refused("fixture/unknown", "selected observer is not eligible");
    write("producer", "active", "candidate");
    assert!(
        fixture.route().unwrap()["observers"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    refused("fixture/candidate", "whose kind is not observer");
    write("observer", "reference", "candidate");
    refused("fixture/candidate", "reference family");
    write("observer", "placeholder", "candidate");
    refused("fixture/candidate", "selected observer is not eligible");
    write("observer", "active", "missing");
    refused("fixture/candidate", "which is not in the index");

    write("observer", "active", "candidate");
    std::fs::write(
        fixture.index(),
        r#"{"manifests":[{"path":"manifest.json"},{"path":"other.json"}]}"#,
    )
    .unwrap();
    assert_eq!(
        fixture.route().unwrap()["observers"][0]["id"],
        "fixture/candidate"
    );
    refused("fixture/candidate", "manifest not found");
    std::fs::write(fixture.0.join("other.json"), "{").unwrap();
    refused("fixture/candidate", "manifest unreadable");
    std::fs::write(fixture.0.join("other.json"), "{}").unwrap();
    refused("fixture/candidate", "manifest families must be an array");
    std::fs::write(
        fixture.0.join("other.json"),
        r#"{"families":[{"kind":"observer","status":"active"}]}"#,
    )
    .unwrap();
    refused(
        "fixture/candidate",
        "manifest family has no nonempty string ID",
    );
    let other = fixture.0.join("other.json");
    std::fs::write(
        &other,
        r#"{"repo":"fixture","families":[{"id":"candidate","kind":"observer","status":"active","path":"different.md"}]}"#,
    )
    .unwrap();
    assert!(
        fixture.route().unwrap()["observers"][0]["path"]
            .as_pystr()
            .unwrap()
            .to_string()
            .ends_with("different.md")
    );
    refused(
        "fixture/candidate",
        "manifest declares a duplicate family ID",
    );

    std::fs::write(other, r#"{"families":[]}"#).unwrap();
    assert!(dispatch("fixture/candidate").status.success());
}

#[test]
fn dispatch_preserves_definition_selectors_from_the_selected_manifest() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    for (path, selector) in [
        ("catalog.json#module-規則", Some("#module-規則")),
        ("catalog.json:42", Some(":42")),
        ("catalog.json:42#heading", Some(":42#heading")),
        ("catalog.json", None),
    ] {
        std::fs::write(
            fixture.0.join("manifest.json"),
            format!(
                r#"{{"repo":"fixture","families":[
                    {{"id":"a","kind":"assembler","artifact_types":["image"],
                      "hand_offs":[{{"interim":"draft","observers":["fixture/candidate"]}}]}},
                    {{"id":"candidate","path":"{path}"}}
                ]}}"#
            ),
        )
        .unwrap();
        let output = fixture.dispatch("fixture/candidate");
        assert!(output.status.success(), "{path}: {output:?}");
        let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
        let observer = &receipt["observer"];
        let result = fixture.route().unwrap();
        let route_observer = &result["observers"][0];
        let resolved_path = route_observer["path"].as_str().unwrap();
        assert!(resolved_path.ends_with("/catalog.json"), "{path}");
        assert_eq!(observer["path"], resolved_path, "{path}");
        assert!(route_observer.get("definition_selector").is_none());
        assert_eq!(
            observer.get("definition_selector"),
            selector.map(serde_json::Value::from).as_ref(),
            "{path}"
        );
    }
}

#[test]
fn dispatch_refuses_observers_without_a_definition_file_path() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    for path in [
        "",
        r#", "path":17"#,
        r#", "path":"""#,
        r##", "path":"#anchor""##,
    ] {
        std::fs::write(
            fixture.0.join("manifest.json"),
            format!(
                r#"{{"repo":"fixture","families":[
                    {{"id":"candidate","artifact_types":["image"]{path}}}
                ]}}"#
            ),
        )
        .unwrap();
        assert_eq!(
            fixture.route().unwrap()["observers"][0]["id"],
            "fixture/candidate"
        );
        let output = fixture.dispatch("fixture/candidate");
        assert_eq!(output.status.code(), Some(2), "{path}: {output:?}");
        assert!(output.stdout.is_empty(), "{path}: {output:?}");
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .contains("selected observer has no definition path"),
            "{path}: {output:?}"
        );
    }
}

fn write_candidate(fixture: &Fixture, root: &str, path: &str) {
    let manifest = serde_json::json!({
        "repo": "fixture",
        "root": root,
        "families": [
            {"id": "a", "kind": "assembler", "artifact_types": ["image"],
             "hand_offs": [{"interim": "draft", "observers": ["fixture/candidate"]}]},
            {"id": "candidate", "kind": "observer", "status": "active", "path": path},
        ],
    });
    std::fs::write(fixture.0.join("manifest.json"), manifest.to_string()).unwrap();
}

fn assert_dispatch(fixture: &Fixture, path: &str, refusal: Option<&str>) {
    let output = fixture.dispatch("fixture/candidate");
    match refusal {
        Some(reason) => {
            assert_eq!(output.status.code(), Some(2), "{path}: {output:?}");
            assert!(output.stdout.is_empty(), "{path}: {output:?}");
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(reason),
                "{path}: {output:?}"
            );
        }
        None => {
            assert!(output.status.success(), "{path}: {output:?}");
            let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(receipt["completion"], "complete", "{path}");
        }
    }
}

#[test]
fn dispatch_refuses_definitions_that_name_the_manifest_root() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    for path in [".", "./", "a/..", "sub/..", "./#sel", ".:12"] {
        write_candidate(&fixture, ".", path);
        assert_dispatch(
            &fixture,
            path,
            Some("selected observer has no definition path"),
        );
    }
    std::fs::create_dir(fixture.0.join("sub")).unwrap();
    std::fs::write(fixture.0.join("sub/def.md"), "x").unwrap();
    for path in ["observer.md", "sub/def.md", "sub/../observer.md#heading"] {
        write_candidate(&fixture, ".", path);
        assert_dispatch(&fixture, path, None);
    }
}

#[test]
fn dispatch_refuses_mid_path_drive_segments() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    for path in [
        format!("./{}:outside-secret.md", 'X'),
        format!("sub/{}:/outside-secret.md", 'X'),
        format!("sub/../{}:outside-secret.md#anchor", 'X'),
    ] {
        write_candidate(&fixture, ".", &path);
        assert_dispatch(&fixture, &path, Some("must be relative"));
    }
}

#[cfg(windows)]
#[test]
fn dispatch_refuses_win32_root_and_device_aliases() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    for path in [".. ", "..."] {
        write_candidate(&fixture, ".", path);
        assert_dispatch(
            &fixture,
            path,
            Some("selected observer has no definition path"),
        );
    }
    for path in ["NUL", "sub/NUL", "NUL.", "sub/NUL/def.md"] {
        write_candidate(&fixture, ".", path);
        assert_dispatch(&fixture, path, Some("escapes manifest root"));
    }
    std::fs::create_dir_all(fixture.0.join("sub")).unwrap();
    std::fs::write(fixture.0.join("sub/def.md"), "x").unwrap();
    for path in ["observer.md", "sub/def.md", "sub/../observer.md#heading"] {
        write_candidate(&fixture, ".", path);
        assert_dispatch(&fixture, path, None);
    }
}

#[test]
fn nonfinite_constants_in_unused_fields_do_not_discard_manifest() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    std::fs::write(
        fixture.0.join("manifest.json"),
        r#"{"repo":"r","unused_inf":Infinity,"unused_neg":-Infinity,"families":[{"id":"obs","kind":"observer","artifact_types":["image"],"path":"o.md","calibration":{"status":"ok","score":NaN}}]}"#,
    )
    .unwrap();
    let result = fixture.route().unwrap();
    assert!(
        result["limits"].as_array().unwrap().is_empty(),
        "{result:?}"
    );
    assert_eq!(result["observers"][0]["id"], "r/obs");
    let output = fixture.dispatch("r/obs");
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["completion"], "complete");
    assert_eq!(receipt["observer"]["id"], "r/obs");
}

#[test]
fn numeric_repo_family_keys_match_python_decoded_str_identity() {
    // Case A: repo 1E2 resolves hand-off naming 100.0/obs and completes dispatch.
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    std::fs::write(
        fixture.0.join("manifest.json"),
        r#"{"repo":1E2,"families":[{"id":"obs","kind":"observer","artifact_types":["image"],"path":"obs.md"},{"id":"asm","kind":"assembler","artifact_types":["image"],"hand_offs":[{"interim":"draft","observers":["100.0/obs"]}]}]}"#,
    )
    .unwrap();
    let result = fixture.route().unwrap();
    assert!(
        result["limits"].as_array().unwrap().is_empty(),
        "{result:?}"
    );
    assert_eq!(result["observers"][0]["id"], "100.0/obs");
    let output = fixture.dispatch("100.0/obs");
    assert!(output.status.success(), "{output:?}");
    let receipt: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["completion"], "complete");
    assert_eq!(receipt["observer"]["id"], "100.0/obs");

    // Case B: repos 1.0 and 1.00 denote the same family and replace in order.
    std::fs::write(
        fixture.index(),
        r#"{"manifests":[{"path":"m1.json"},{"path":"m2.json"}]}"#,
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("m1.json"),
        r#"{"repo":1.0,"families":[{"id":"obs","kind":"observer","artifact_types":["image"],"name":"first","path":"o.md"}]}"#,
    )
    .unwrap();
    std::fs::write(
        fixture.0.join("m2.json"),
        r#"{"repo":1.00,"families":[{"id":"obs","kind":"observer","artifact_types":["image"],"name":"second","path":"o.md"}]}"#,
    )
    .unwrap();
    let merged = fixture.route().unwrap();
    let obs = merged["observers"].as_array().unwrap();
    assert_eq!(obs.len(), 1, "{merged:?}");
    assert_eq!(obs[0]["id"], "1.0/obs");
    assert_eq!(obs[0]["name"], "second");
    check_dispatch(&fixture, "1.0/obs", Some((2, "duplicate family ID")));
}

#[cfg(windows)]
const LINK_KINDS: [&str; 2] = ["junction", "symlink"];
#[cfg(not(windows))]
const LINK_KINDS: [&str; 1] = ["symlink"];

/// Create a directory link at `at`; `false` only when this host does not
/// permit symlinks (Windows without the privilege), so that kind is unknown.
fn link(kind: &str, at: &Path, target: &Path) -> bool {
    #[cfg(windows)]
    if kind == "junction" {
        use std::os::windows::process::CommandExt;
        // cmd reads a `/` inside an unquoted path as a switch.
        let native = |p: &Path| p.to_string_lossy().replace('/', "\\");
        let output = Command::new("cmd")
            .creation_flags(0x0800_0000)
            .args(["/c", "mklink", "/J"])
            .arg(native(at))
            .arg(native(target))
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        return true;
    }
    assert_eq!(kind, "symlink");
    #[cfg(windows)]
    let made = std::os::windows::fs::symlink_dir(target, at);
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(target, at);
    match made {
        Ok(()) => true,
        Err(e) if cfg!(windows) && e.raw_os_error() == Some(1314) => {
            eprintln!("symlink fixtures are UNKNOWN on this host: {e}");
            false
        }
        Err(e) => panic!("cannot create {kind} {at:?}: {e}"),
    }
}

#[test]
fn dispatch_refuses_definitions_that_escape_the_manifest_root_through_a_link() {
    let fixture = Fixture::new(r#"{"judge":"suite"}"#);
    let defs = fixture.0.join("defs");
    let outside = fixture.0.join("outside");
    std::fs::create_dir_all(defs.join("real")).unwrap();
    std::fs::create_dir(&outside).unwrap();
    std::fs::write(defs.join("real/def.md"), "x").unwrap();
    std::fs::write(outside.join("def.md"), "x").unwrap();
    let escape = Some("escapes manifest root");
    let mut checked = Vec::new();
    for kind in LINK_KINDS {
        if !link(kind, &defs.join(format!("{kind}-out")), &outside) {
            continue;
        }
        let missing = fixture.0.join("no-such-target");
        assert!(link(kind, &defs.join(format!("{kind}-dangling")), &missing));
        assert!(link(
            kind,
            &defs.join(format!("{kind}-in")),
            &defs.join("real")
        ));
        for (path, refusal) in [
            (format!("{kind}-out/def.md"), escape),
            (format!("{kind}-out/missing.md"), escape),
            (format!("{kind}-out/def.md:3#heading"), escape),
            (format!("{kind}-dangling/def.md"), escape),
            (format!("{kind}-in/def.md"), None),
            (format!("{kind}-in/missing.md"), None),
        ] {
            write_candidate(&fixture, "defs", &path);
            assert_dispatch(&fixture, &path, refusal);
        }
        checked.push(kind);
    }
    assert!(cfg!(not(windows)) || checked.contains(&"junction"));
    for path in ["missing.md", "real/def.md", "absent/def.md"] {
        write_candidate(&fixture, "defs", path);
        assert_dispatch(&fixture, path, None);
    }
}

fn check_dispatch(fixture: &Fixture, id: &str, refusal: Option<(i32, &str)>) {
    let result = fixture.receipt(id);
    for args in [
        &["--dispatch-observer", id][..],
        &["--json", "--dispatch-observer", id],
    ] {
        let output = fixture.run(args);
        if let Some((code, reason)) = refusal {
            assert!(result.as_ref().unwrap_err().contains(reason), "{result:?}");
            assert_eq!(output.status.code(), Some(code), "{output:?}");
            assert!(output.stdout.is_empty());
            assert!(
                String::from_utf8_lossy(&output.stderr).contains(reason),
                "{output:?}"
            );
        } else {
            let receipt = result.as_ref().unwrap();
            assert_eq!(receipt["completion"], "complete");
            assert_eq!(receipt["observer"]["id"], id);
            assert!(
                output.status.success() && output.stderr.is_empty(),
                "{output:?}"
            );
            assert_eq!(
                String::from_utf8(output.stdout)
                    .unwrap()
                    .replace("\r\n", "\n"),
                format!("{}\n", receipt.pretty(false))
            );
        }
    }
}

#[test]
fn dispatch_checks_only_projected_number_tokens_at_any_depth() {
    let fixture = Fixture::new("null");
    let write = |fields: &str| {
        std::fs::write(fixture.0.join("manifest.json"), format!(
            r#"{{"repo":"r","families":[{{"id":"obs","kind":"observer","artifact_types":["image"],"path":"o.md",{fields}}},{{"id":"other","kind":"observer","artifact_types":["image"],"path":"other.md"}}]}}"#
        )).unwrap();
    };
    for token in ["NaN", "Infinity", "-Infinity"] {
        for fields in [
            format!(r#""name":{token}"#),
            format!(r#""assembler":{{"items":[{token}]}}"#),
        ] {
            write(&fields);
            assert!(fixture.route().unwrap().pretty(false).contains(token));
            check_dispatch(&fixture, "r/obs", Some((2, "non-finite number")));
            check_dispatch(&fixture, "r/other", None);
        }
    }
    write(
        r#""name":"NaN","assembler":{"Infinity":["-Infinity",1e400,18446744073709551616]},"unused":"\ud800""#,
    );
    check_dispatch(&fixture, "r/obs", None);
    let text = fixture.receipt("r/obs").unwrap().pretty(false);
    for token in ["1e400", "18446744073709551616"] {
        assert!(text.contains(token));
    }
}

#[test]
fn nominated_constants_preserve_earlier_refusals_and_other_nominations() {
    let fixture = Fixture::new("null");
    for (fields, extra, reason) in [
        (r#""path":"o.md:12#s""#, "", "non-finite number"),
        (r#""name":"no path""#, "", "no definition path"),
        (r#""path":"o.md","status":"inactive""#, "", "not eligible"),
        (
            r#""path":"o.md""#,
            r#",{"id":"obs"}"#,
            "duplicate family ID",
        ),
        (r#""path":"o.md""#, r#",{}"#, "incomplete route"),
        (r#""path":"o.md","name":"\ud800""#, "", "UnicodeEncodeError"),
    ] {
        std::fs::write(fixture.0.join("manifest.json"),format!(
            r#"{{"repo":"r","families":[{{"id":"a","kind":"assembler","artifact_types":["image"],"hand_offs":[{{"observers":["r/obs"],"interim":{{"v":[-Infinity]}}}},{{"observers":["r/other"],"interim":"ok"}}]}},{{"id":"obs","kind":"observer",{fields}}},{{"id":"other","kind":"observer","path":"other.md"}}{extra}]}}"#
        )).unwrap();
        let code = if reason == "UnicodeEncodeError" { 1 } else { 2 };
        check_dispatch(&fixture, "r/obs", Some((code, reason)));
        if extra.is_empty() {
            check_dispatch(&fixture, "r/other", None);
        }
    }
}

#[test]
fn container_repo_keys_keep_number_spelling_and_scalar_overrides() {
    let fixture = Fixture::new("null");
    std::fs::write(fixture.0.join("manifest.json"),
        r#"{"repo":"r","families":[{"id":"asm","kind":"assembler","artifact_types":["image"],"hand_offs":[{"interim":{"a":[1,2]}}]}]}"#).unwrap();
    assert_eq!(
        fixture.route().unwrap()["limits"][0],
        r#"r/asm: hand-off '{"a":[1,2]}' names neither observers nor a judge"#
    );
    let mut manifests = Vec::new();
    let cases = [
        ("[1E2]", "[1E2]"),
        ("[100.0]", "[100.0]"),
        (r#""1E2""#, "1E2"),
        ("null", "None"),
        ("0", "0"),
    ];
    for (i, (repo, _)) in cases.iter().enumerate() {
        std::fs::write(fixture.0.join(format!("{i}.json")),format!(
            r#"{{"repo":{repo},"families":[{{"id":"obs","name":"row{i}","kind":"observer","artifact_types":["image"],"path":"o.md"}}]}}"#
        )).unwrap();
        manifests.push(serde_json::json!({"repo":"fallback","path":format!("{i}.json")}));
    }
    std::fs::write(
        fixture.index(),
        serde_json::json!({"manifests":manifests}).to_string(),
    )
    .unwrap();
    let listing = fixture.route().unwrap();
    for (i, (_, key)) in cases.iter().enumerate() {
        let id = format!("{key}/obs");
        assert_eq!(listing["observers"][i]["id"], id.as_str());
        let receipt = fixture.receipt(&id).unwrap();
        assert_eq!(receipt["observer"]["name"], format!("row{i}").as_str());
    }
}

#[test]
fn drive_components_fail_before_family_filtering() {
    let fixture = Fixture::new("null");
    for path in ["X:o.md", "sub/X:o.md", r"sub\X:o.md"] {
        for (selected, other) in [(path, "other.md"), ("o.md", path)] {
            let manifest = serde_json::json!({"repo":"r","families":[
                {"id":"obs","kind":"observer","artifact_types":["image"],"path":selected},
                {"id":"other","kind":"observer","artifact_types":["text"],"path":other}
            ]});
            std::fs::write(fixture.0.join("manifest.json"), manifest.to_string()).unwrap();
            assert!(fixture.route().unwrap_err().contains("must be relative"));
            check_dispatch(&fixture, "r/obs", Some((2, "must be relative")));
        }
    }
}
