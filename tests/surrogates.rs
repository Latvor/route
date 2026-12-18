mod support;

use std::process::{Command, Output};
fn launch(case: &str, raw: &str, json: bool) -> Output {
    let root = support::fixture_root()
        .join("test-fixtures/surrogates")
        .join(case);
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(
        root.join("index.json"),
        r#"{"manifests":[{"path":"manifest.json"}]}"#,
    )
    .unwrap();
    std::fs::write(root.join("manifest.json"), raw).unwrap();
    let binary =
        std::env::var_os("ROUTE_TEST_BINARY").unwrap_or_else(|| env!("CARGO_BIN_EXE_route").into());
    let mut cmd = Command::new(binary);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x08000000);
    }
    cmd.args(["image", "--index"]).arg(root.join("index.json"));
    if json {
        cmd.arg("--json");
    }
    cmd.output().unwrap()
}

fn manifest(unused: &str, handoff: &str) -> String {
    format!(
        r#"{{"repo":"fixture","unused":{unused},"families":[{{"id":"assembler","kind":"assembler","artifact_types":["image"],"hand_offs":[{{"interim":{handoff},"judge":"suite"}}]}}]}}"#
    )
}
#[test]
fn unused_high_and_low_surrogates_preserve_assembler() {
    for (case, unit) in [("high", r#""\ud800""#), ("low", r#""\udfff""#)] {
        let out = launch(case, &manifest(unit, r#""draft""#), true);
        assert!(out.status.success());
        assert!(out.stderr.is_empty());
        let value: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["assemblers"].as_array().unwrap().len(), 1, "{case}");
        assert!(value["limits"].as_array().unwrap().is_empty());
    }
}
#[test]
fn emitted_surrogates_fail_strict_utf8_after_projection() {
    for (case, unit) in [("emit-high", r#""\ud800""#), ("emit-low", r#""\udfff""#)] {
        for json in [true, false] {
            let out = launch(&format!("{case}-{json}"), &manifest("null", unit), json);
            assert_eq!(out.status.code(), Some(1));
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8_lossy(&out.stderr).contains("UnicodeEncodeError"));
        }
    }
}
