mod support;

use std::process::Command;
#[test]
fn configured_empty_index_is_a_routing_result() {
    let root = support::fixture_root().join("test-fixtures/empty");
    std::fs::create_dir_all(&root).unwrap();
    let index = root.join("index.json");
    std::fs::write(&index, "{\"manifests\":[]}").unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_route"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let output = cmd
        .args(["image", "--json"])
        .env("ROUTE_INDEX", index)
        .output()
        .unwrap();
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    let result: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(result["artifact_type"], "image");
    assert_eq!(result["assemblers"], serde_json::json!([]));
    assert!(result.get("layer").unwrap().is_null());
    assert!(result.get("limits").is_some());
}

#[test]
fn index_selection_is_lazy_and_relative_to_the_executable() {
    use std::fs;
    use std::path::Path;

    let root = std::path::absolute(support::fixture_root())
        .unwrap()
        .join("test-fixtures")
        .join(format!("route install {}", std::process::id()));
    let bin = root.join("bin");
    fs::create_dir_all(&bin).unwrap();
    let exe = bin.join(format!("route{}", std::env::consts::EXE_SUFFIX));
    fs::copy(env!("CARGO_BIN_EXE_route"), &exe).unwrap();
    let config = bin.join("machine-paths.conf");
    let index = root.join("artifact index.json");
    fs::write(&index, r#"{"manifests":[]}"#).unwrap();
    let invoke = |env_index: Option<&Path>, explicit: Option<&Path>| {
        let mut cmd = Command::new(&exe);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.current_dir(&root)
            .env_remove("ROUTE_INDEX")
            .args(["image", "--json"]);
        if let Some(path) = env_index {
            cmd.env("ROUTE_INDEX", path);
        }
        if let Some(path) = explicit {
            cmd.arg("--index").arg(path);
        }
        cmd.output().unwrap()
    };
    let missing = invoke(None, None);
    assert_eq!(missing.status.code(), Some(2));
    assert!(missing.stdout.is_empty());

    let body = serde_json::json!({"ROUTE_INDEX": index});
    fs::write(&config, format!("\u{feff}{body}")).unwrap();
    let configured = invoke(None, None);
    assert!(configured.status.success(), "{configured:?}");
    let result: serde_json::Value = serde_json::from_slice(&configured.stdout).unwrap();
    assert_eq!(result["index"], index.to_str().unwrap().replace('\\', "/"));

    fs::write(&config, "invalid config").unwrap();
    let bad = invoke(None, None);
    assert_eq!(bad.status.code(), Some(2));
    assert!(bad.stdout.is_empty());
    assert!(
        String::from_utf8(bad.stderr)
            .unwrap()
            .contains("machine-paths.conf")
    );
    for output in [
        invoke(Some(&index), None),
        invoke(Some(&root.join("missing")), Some(&index)),
    ] {
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, configured.stdout);
        assert!(output.stderr.is_empty());
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn only_indexed_siblings_are_readable_for_discovery_and_never_dispatch() {
    use std::fs;

    let root = support::fixture_root().join("test-fixtures/peer-definitions");
    fs::create_dir_all(root.join("observers")).unwrap();
    fs::create_dir_all(root.join("definitions/audio")).unwrap();
    let file = root.join("definitions/audio/voice.txt");
    fs::write(&file, "voice").unwrap();
    let index = root.join("index.json");
    let manifest = root.join("observers/manifest.json");
    let index = index.to_str().unwrap();
    let entry = "observers/manifest.json";
    let allowed = "../definitions/audio";
    let write_family = |path: &str| {
        let data = serde_json::json!({
            "repo":"fixture", "root":".", "discovery_roots":[allowed],
            "families":[{"id":"voice", "kind":"observer", "artifact_types":["sound"], "path":path}]
        });
        fs::write(&manifest, data.to_string()).unwrap();
    };
    let route = || artifact_route::route("sound", None, index, false);
    write_family("../definitions/audio/voice.txt#heading");
    fs::write(
        index,
        serde_json::json!({"manifests":[{"path":entry}]}).to_string(),
    )
    .unwrap();
    assert!(route().unwrap_err().contains("escapes manifest root"));

    let declaration =
        serde_json::json!({"manifests":[{"path":entry, "discovery_roots":[allowed]}]});
    fs::write(index, declaration.to_string()).unwrap();
    let result = route().unwrap();
    let expected = std::path::absolute(file).unwrap();
    let observed = result["observers"].as_array().unwrap();
    assert_eq!(
        observed[0]["path"].as_str().unwrap(),
        expected.to_str().unwrap().replace('\\', "/")
    );
    assert!(
        artifact_route::dispatch_observer(
            &"sound".into(),
            None,
            &index.into(),
            &"fixture/voice".into()
        )
        .unwrap_err()
        .contains("escapes manifest root")
    );
    for denied in [
        "../definitions/other.txt",
        "../definitions/audio/../other.txt",
        "../definitions/audio-other/voice.txt",
        "../definitions/audio/sub/X:other.txt",
        "../../elsewhere.txt",
    ] {
        write_family(denied);
        assert!(route().is_err(), "{denied}");
    }
}

#[test]
fn slash_prefix_is_not_a_string_prefix() {
    assert!(artifact_route::matches("image/photo", "image"));
    assert!(!artifact_route::matches("image", "imagery"));
}

#[test]
fn nonobject_family_returns_library_and_cli_error() {
    for family in [r#""bad""#, "17", "true", "[]", "null"] {
        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let root = support::fixture_root()
            .join("test-fixtures/nonobject-family")
            .join(format!("{}-{unique}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let index = root.join("index.json");
        std::fs::write(&index, r#"{"manifests":[{"path":"manifest.json"}]}"#).unwrap();
        std::fs::write(
            root.join("manifest.json"),
            format!(r#"{{"repo":"fixture","families":[{family}]}}"#),
        )
        .unwrap();
        assert_eq!(
            artifact_route::route("image", None, index.to_str().unwrap(), false).unwrap_err(),
            "family must be object"
        );
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_route"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd
            .args(["image", "--json", "--index"])
            .arg(&index)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2));
        assert!(out.stdout.is_empty());
        assert_eq!(
            String::from_utf8(out.stderr).unwrap().trim_end(),
            "route: family must be object"
        );
        std::fs::remove_dir_all(&root).unwrap();
    }
}

#[test]
fn boolean_flags_reject_inline_values() {
    let root = support::fixture_root().join("test-fixtures/bool-flags");
    std::fs::create_dir_all(&root).unwrap();
    let index = root.join("index.json");
    std::fs::write(&index, r#"{"manifests":[]}"#).unwrap();
    for bad in [
        "--json=false",
        "--json=true",
        "--include-reference=false",
        "--help=foo",
        "-h=foo",
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_route"));
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let out = cmd
            .args(["image", "--index"])
            .arg(&index)
            .arg(bad)
            .output()
            .unwrap();
        assert_eq!(out.status.code(), Some(2), "{bad}: {out:?}");
        assert!(out.stdout.is_empty(), "{bad}: stdout was not empty");
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("flag does not take a value"),
            "{bad}: {:?}",
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[test]
fn malformed_index_root_or_manifests_returns_error() {
    for (name, body, expected) in [
        ("array-root", "[]", "index must be object"),
        ("number-root", "123", "index must be object"),
        ("missing-manifests", "{}", "index manifests must be array"),
        (
            "null-manifests",
            r#"{"manifests":null}"#,
            "index manifests must be array",
        ),
        (
            "object-manifests",
            r#"{"manifests":{}}"#,
            "index manifests must be array",
        ),
    ] {
        let root = support::fixture_root()
            .join("test-fixtures/bad-index")
            .join(name);
        std::fs::create_dir_all(&root).unwrap();
        let index = root.join("index.json");
        std::fs::write(&index, body).unwrap();
        assert_eq!(
            artifact_route::route("image", None, index.to_str().unwrap(), false).unwrap_err(),
            expected,
            "{name}"
        );
    }
}

#[cfg(windows)]
#[test]
fn embedded_crlf_is_not_doubled_on_windows() {
    let root = support::fixture_root().join("test-fixtures/crlf-text");
    std::fs::create_dir_all(&root).unwrap();
    let index = root.join("index.json");
    std::fs::write(&index, r#"{"manifests":[{"path":"manifest.json"}]}"#).unwrap();
    std::fs::write(
        root.join("manifest.json"),
        r#"{"repo":"fixture","families":[{"id":"a","kind":"assembler","artifact_types":["image"],"hand_offs":[{"interim":"line1\r\nline2","judge":"suite"}]}]}"#,
    )
    .unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_route"));
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.args(["image", "--index"]).arg(&index).output().unwrap();
    assert!(out.status.success(), "{out:?}");
    let stdout = String::from_utf8(out.stdout).unwrap();
    assert!(stdout.contains("line1\r\nline2"), "stdout: {stdout:?}");
    assert!(
        !stdout.contains("\r\r\n"),
        "doubled CR found in stdout: {stdout:?}"
    );
}
