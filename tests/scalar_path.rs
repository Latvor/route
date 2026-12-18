mod support;

#[test]
fn sixty_four_scalar_path_does_not_panic() {
    use std::process::Command;
    let root = support::fixture_root().join("scalar-path-fixture");
    std::fs::create_dir_all(&root).unwrap();
    let path: String = (0..64)
        .map(|n| char::from_u32(0xf0000 + n * 2048).unwrap())
        .chain(".md".chars())
        .collect();
    let manifest = serde_json::json!({"repo":"fixture","families":[{"id":"a","path":path,"kind":"assembler","artifact_types":["image"],"hand_offs":[]}]});
    std::fs::write(root.join("manifest.json"), manifest.to_string()).unwrap();
    std::fs::write(
        root.join("index.json"),
        r#"{"manifests":[{"path":"manifest.json"}]}"#,
    )
    .unwrap();
    let binary =
        std::env::var_os("ROUTE_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_route").into());
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let r = cmd
        .arg("image")
        .arg("--index")
        .arg(root.join("index.json"))
        .arg("--json")
        .output()
        .unwrap();
    assert!(
        r.status.success(),
        "status {:?}, stderr {}",
        r.status.code(),
        String::from_utf8_lossy(&r.stderr)
    );
    let v: serde_json::Value = serde_json::from_slice(&r.stdout).unwrap();
    assert_eq!(v["assemblers"].as_array().unwrap().len(), 1);
}
