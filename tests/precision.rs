mod support;

use std::process::Command;
fn extension_roundtrip(number: &str, case: &str) {
    let root = support::fixture_root().join("test-fixtures").join(case);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("index.json"),
        r#"{"manifests":[{"path":"manifest.json"}]}"#,
    )
    .unwrap();
    std::fs::write(root.join("manifest.json"), format!(r#"{{"repo":"fixture","families":[{{"id":"assembler","kind":"assembler","artifact_types":["image"],"hand_offs":[{{"interim":"draft","judge":"suite","expected_count":{number}}}]}}]}}"#)).unwrap();
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_route"));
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
    assert!(out.status.success());
    assert!(out.stderr.is_empty());
    let value = artifact_route::value::from_slice(&out.stdout).unwrap();
    assert_eq!(
        value["assemblers"][0]["hand_offs"][0]["expected_count"].to_string(),
        number
    );
}
#[test]
fn unsigned_extension_beyond_u64_is_exact() {
    extension_roundtrip("18446744073709551617", "large-positive");
}
#[test]
fn signed_extension_below_i64_is_exact() {
    extension_roundtrip("-9223372036854775809", "large-negative");
}
