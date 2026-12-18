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
