mod support;

#[test]
fn observer_sources_use_python_code_point_order() {
    let root = support::fixture_root().join("test-fixtures/ordering");
    std::fs::create_dir_all(&root).unwrap();
    let index = root.join("index.json");
    std::fs::write(&index, r#"{"manifests":[{"path":"manifest.json"}]}"#).unwrap();
    std::fs::write(root.join("manifest.json"),r#"{"repo":"fixture","families":[{"id":"o","kind":"observer"},{"id":"a","kind":"assembler","artifact_types":["image"],"hand_offs":[{"interim":"one","observers":["fixture/o"],"source":"\ufffd"},{"interim":"two","observers":["fixture/o"],"source":"\udfffa"},{"interim":"three","observers":["fixture/o"],"source":"\ue000"},{"interim":"four","observers":["fixture/o"],"source":"\ud800z"}]}]}"#).unwrap();
    let result = if let Some(binary) = std::env::var_os("ROUTE_VALUE_PROJECTION") {
        let mut cmd = std::process::Command::new(binary);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x08000000);
        }
        let out = cmd.arg(&index).output().unwrap();
        assert!(out.status.success());
        artifact_route::value::from_slice(&out.stdout).unwrap()
    } else {
        artifact_route::route("image", None, index.to_str().unwrap(), false).unwrap()
    };
    let expected =
        artifact_route::value::from_str(r#"["\ud800z","\udfffa","\ue000","\ufffd"]"#).unwrap();
    assert_eq!(result["observers"][0]["source"], expected);
}
