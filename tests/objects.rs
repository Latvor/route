mod support;

use std::process::Command;
fn witness(marker: &str, case: &str) {
    let root = support::fixture_root()
        .join("test-fixtures/objects")
        .join(case);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("index.json"),
        r#"{"manifests":[{"path":"manifest.json"}]}"#,
    )
    .unwrap();
    let key = if marker == "ordinary" {
        "safe"
    } else {
        "$serde_json::private::Number"
    };
    let metadata = format!(r#"{{"{key}":"{marker}"}}"#);
    std::fs::write(root.join("manifest.json"),format!(r#"{{"repo":"fixture","families":[{{"id":"assembler","kind":"assembler","artifact_types":["image"],"hand_offs":[{{"interim":"draft","judge":"suite","metadata":{metadata},"ordered":{{"z":1,"a":2,"middle":{{"tail":3,"first":4}}}}}}]}}]}}"#)).unwrap();
    let binary =
        std::env::var_os("ROUTE_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_route").into());
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    let out = cmd
        .args(["image", "--json", "--index"])
        .arg(root.join("index.json"))
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.stderr.is_empty());
    let value = artifact_route::value::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["assemblers"][0]["hand_offs"][0]["metadata"][key].as_str(),
        Some(marker)
    );
    let ordered = &value["assemblers"][0]["hand_offs"][0]["ordered"];
    assert_eq!(
        ordered
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["z", "a", "middle"]
    );
    assert_eq!(
        ordered["middle"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(k, _)| k.as_str().unwrap())
            .collect::<Vec<_>>(),
        vec!["tail", "first"]
    );
}
#[test]
fn numeric_private_key_remains_an_object() {
    witness("17", "number");
}
#[test]
fn nonnumeric_private_key_remains_an_object() {
    witness("not-a-number", "text");
}
#[test]
fn nonalphabetic_extension_key_order_is_preserved() {
    witness("ordinary", "ordered");
}
