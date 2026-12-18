//! Security, bounded-read, and regex-parity regressions for artifact-route.
mod support;

use artifact_route::{MAX_FILE_BYTES, prose, route};
use std::{
    fs,
    path::PathBuf,
    sync::atomic::{AtomicUsize, Ordering},
};

struct Fixture(PathBuf);
impl Fixture {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let time = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let path = support::fixture_root()
            .join("test-fixtures/hardening")
            .join(format!(
                "{}-{time}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn route_manifest(
        &self,
        manifest: &str,
    ) -> artifact_route::Result<artifact_route::value::Value> {
        fs::write(
            self.0.join("index.json"),
            r#"{"manifests":[{"path":"manifest.json"}]}"#,
        )
        .unwrap();
        fs::write(self.0.join("manifest.json"), manifest).unwrap();
        route(
            "image",
            None,
            self.0.join("index.json").to_str().unwrap(),
            false,
        )
    }
}
impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn resolve_rejects_parent_traversal_and_absolute_paths() {
    let fixture = Fixture::new();
    let drive_slash = format!("{}:/etc/hosts", 'X');
    let drive_backslash = format!("{}:\\etc\\hosts", 'X');
    let drive_relative = format!("{}:relative_drive.md", 'X');
    let mid_cur_drive = format!("./{}:outside-secret.md", 'X');
    let mid_sub_drive = format!("sub/{}:/outside-secret.md", 'X');
    let mid_parent_drive = format!("sub/../{}:outside-secret.md#anchor", 'X');
    let bad_paths = [
        "../secret.md",
        "sub/../../secret.md",
        r"sub\..\..\secret.md",
        "../secret.md:42#hand-offs",
        "sub/embedded\0nul.md",
        "/etc/passwd",
        r"\etc\hosts",
        drive_slash.as_str(),
        drive_backslash.as_str(),
        drive_relative.as_str(),
        mid_cur_drive.as_str(),
        mid_sub_drive.as_str(),
        mid_parent_drive.as_str(),
    ];
    for bad in bad_paths {
        let manifest = serde_json::json!({
            "repo": "r",
            "families": [{
                "id": "A",
                "kind": "assembler",
                "artifact_types": ["image"],
                "path": bad,
                "hand_offs": []
            }]
        })
        .to_string();
        let err = fixture.route_manifest(&manifest).unwrap_err();
        assert!(
            err.contains("escapes manifest root")
                || err.contains("must be relative")
                || err.contains("embedded NUL"),
            "path {bad:?} should be rejected, got: {err}"
        );
    }
}

#[test]
fn resolve_accepts_in_root_relative_paths_and_strips_line_and_fragment() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.0.join("sub")).unwrap();
    fs::write(
        fixture.0.join("sub/def.md"),
        "## 6. Hand-offs\n| Interim | Judged by | Passes when |\n|---|---|---|\n| draft | `r/O1` | ok |\n## 7. Next\n| ignored | `r/O2` | no |\n",
    )
    .unwrap();
    let manifest = serde_json::json!({
        "repo": "r",
        "families": [
            {
                "id": "A",
                "kind": "assembler",
                "artifact_types": ["image"],
                "path": "sub/nested/../def.md:42#section-6"
            },
            {
                "id": "O1",
                "kind": "observer",
                "path": "./sub/def.md:10"
            }
        ]
    })
    .to_string();
    let result = fixture.route_manifest(&manifest).unwrap();
    let path = result["assemblers"][0]["path"].as_str().unwrap();
    assert!(
        path.ends_with("/sub/def.md"),
        "unexpected resolved path: {path}"
    );
    let observers = result["assemblers"][0]["hand_offs"][0]["observers"]
        .as_array()
        .unwrap();
    assert_eq!(observers.len(), 1);
    assert_eq!(observers[0].as_str().unwrap(), "r/O1");
}

#[test]
fn load_and_read_prose_refuse_files_exceeding_16_mib() {
    let fixture = Fixture::new();
    let oversized_len = (MAX_FILE_BYTES + 1) as usize;

    // 1. Oversized index.json refused by load()
    let big_index = fixture.0.join("big-index.json");
    {
        use std::io::Write;
        let mut f = fs::File::create(&big_index).unwrap();
        let chunk = vec![b' '; 1024 * 1024];
        let mut written = 0usize;
        while written < oversized_len {
            let n = (oversized_len - written).min(chunk.len());
            f.write_all(&chunk[..n]).unwrap();
            written += n;
        }
    }
    let err = route("image", None, big_index.to_str().unwrap(), false).unwrap_err();
    assert!(err.contains("exceeds"), "expected size refusal, got: {err}");

    // 2. Oversized prose file refused by read_prose() during route()
    let big_prose = fixture.0.join("big.md");
    fs::rename(&big_index, &big_prose).unwrap();
    let manifest = serde_json::json!({
        "repo": "r",
        "families": [{
            "id": "A",
            "kind": "assembler",
            "artifact_types": ["image"],
            "path": "big.md"
        }]
    })
    .to_string();
    let err = fixture.route_manifest(&manifest).unwrap_err();
    assert!(
        err.contains("exceeds"),
        "expected prose size refusal, got: {err}"
    );
    // Public prose() wrapper returns None for refused oversized files without OOM.
    assert!(prose(&big_prose).is_none());
}

#[test]
fn hoisted_regexes_stop_at_next_markdown_heading() {
    let fixture = Fixture::new();
    let md = fixture.0.join("doc.md");
    fs::write(
        &md,
        "# Title\n### 6. Hand-offs (extra)\n| Interim | Judged by | Passes when |\n|---|---|---|\n| first | `r/F1` to `F2` | yes |\n### 7. After\n| second | `r/F9` | no |\n",
    )
    .unwrap();
    let rows = prose(&md).unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["interim"].as_str().unwrap(), "first");
    let obs: Vec<&str> = rows[0]["observers"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_str().unwrap())
        .collect();
    assert_eq!(obs, vec!["r/F1", "r/F2"]);
}
