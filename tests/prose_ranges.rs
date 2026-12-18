//! Prose range identity, row-budget and discovery-diagnostic regressions.
//! Authored fixture files remain under target for failure diagnosis.
mod support;

use artifact_route::{prose, route, value::Value as V};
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
            .join("test-fixtures/prose_ranges")
            .join(format!(
                "{}-{time}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn write_table(&self, body: &str) -> PathBuf {
        let path = self.0.join("definition.md");
        fs::write(&path, format!("## 6. Hand-offs\n| Interim artifact | Judged by | Passes when |\n|---|---|---|\n{body}\n")).unwrap();
        path
    }
    fn route(&self, manifest: &str) -> artifact_route::Result<V> {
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
fn row(judged: &str) -> V {
    let fixture = Fixture::new();
    let rows = prose(&fixture.write_table(&format!("| draft | {judged} | ready |"))).unwrap();
    assert_eq!(rows.len(), 1);
    rows[0].clone()
}
fn strings(value: &V) -> Vec<String> {
    value
        .as_array()
        .map(|a| a.iter().map(|v| v.as_str().unwrap().to_owned()).collect())
        .unwrap_or_default()
}
fn ids(row: &V) -> Vec<String> {
    strings(&row["observers"])
}
fn notes(row: &V) -> Vec<String> {
    strings(&row["range_limits"])
}
fn note(range: &str, why: &str) -> String {
    format!("{range}: {why}; range not expanded, endpoints retained")
}

#[test]
fn ascending_neighbors_and_separator_spellings() {
    for separator in ["to", "through", "-", "–"] {
        let result = row(&format!("`r/F1` {separator} `F3`"));
        assert_eq!(ids(&result), ["r/F1", "r/F2", "r/F3"]);
        assert!(notes(&result).is_empty());
    }
}
#[test]
fn descending_direction_and_zero_boundary() {
    assert_eq!(ids(&row("`r/F3` to `F1`")), ["r/F3", "r/F2", "r/F1"]);
    assert_eq!(ids(&row("`r/F2` to `F0`")), ["r/F2", "r/F1", "r/F0"]);
    assert_eq!(ids(&row("`r/F100` to `F98`")), ["r/F100", "r/F99", "r/F98"]);
}
#[test]
fn numeric_width_and_equal_endpoint_survive() {
    assert_eq!(
        ids(&row("`r/F001` to `F003`")),
        ["r/F001", "r/F002", "r/F003"]
    );
    assert_eq!(
        ids(&row("`r/F003` to `F001`")),
        ["r/F003", "r/F002", "r/F001"]
    );
    assert_eq!(ids(&row("`r/F004` to `F004`")), ["r/F004"]);
    assert_eq!(ids(&row("`r/F000` to `F000`")), ["r/F000"]);
}
#[test]
fn endpoint_repository_identity_and_diagnostic_priority() {
    let result = row("`r/F1` to `other/F3`");
    assert_eq!(ids(&result), ["r/F1", "other/F3"]);
    assert_eq!(
        notes(&result),
        [note(
            "`r/F1` to `other/F3`",
            "endpoints name different repositories"
        )]
    );
    let result = row("`r/F01` to `other/F1001`");
    assert_eq!(ids(&result), ["r/F01", "other/F1001"]);
    assert_eq!(
        notes(&result),
        [note(
            "`r/F01` to `other/F1001`",
            "endpoints name different repositories"
        )]
    );
    assert_eq!(ids(&row("`r/F1` to `r/F3`")), ["r/F1", "r/F2", "r/F3"]);
}
#[test]
fn ambiguous_width_keeps_the_original_endpoint_spelling() {
    let result = row("`r/F01` to `F3`");
    assert_eq!(ids(&result), ["r/F01", "r/F3"]);
    assert_eq!(
        notes(&result),
        [note(
            "`r/F01` to `F3`",
            "endpoints use different numeric ID widths"
        )]
    );
}
#[test]
fn exactly_one_thousand_expands_and_one_more_retains_endpoints() {
    let result = row("`r/F1` to `F1000`");
    assert_eq!(
        ids(&result),
        (1..=1000).map(|n| format!("r/F{n}")).collect::<Vec<_>>()
    );
    assert!(notes(&result).is_empty());
    let result = row("`r/F1` to `F1001`");
    assert_eq!(ids(&result), ["r/F1", "r/F1001"]);
    assert_eq!(
        notes(&result),
        [note(
            "`r/F1` to `F1001`",
            "1001 IDs exceed the remaining expansion budget of 1000"
        )]
    );
}
#[test]
fn per_row_budget_is_spent_before_deduplication() {
    let result = row("`r/F1` to `F600` + `r/G1` to `G401`");
    let mut expected = (1..=600).map(|n| format!("r/F{n}")).collect::<Vec<_>>();
    expected.extend(["r/G1".into(), "r/G401".into()]);
    assert_eq!(ids(&result), expected);
    assert_eq!(
        notes(&result),
        [note(
            "`r/G1` to `G401`",
            "401 IDs exceed the remaining expansion budget of 400"
        )]
    );
    let result = row("`r/F1` to `F600` + `r/F1` to `F600`");
    assert_eq!(
        ids(&result),
        (1..=600).map(|n| format!("r/F{n}")).collect::<Vec<_>>()
    );
    assert_eq!(
        notes(&result),
        [note(
            "`r/F1` to `F600`",
            "600 IDs exceed the remaining expansion budget of 400"
        )]
    );
}
#[test]
fn refused_ranges_do_not_spend_the_expansion_budget() {
    let result = row("`r/F1` to `F1001` + `r/G1` to `G1000`");
    let mut expected = vec!["r/F1".to_owned(), "r/F1001".to_owned()];
    expected.extend((1..=1000).map(|n| format!("r/G{n}")));
    assert_eq!(ids(&result), expected);
    assert_eq!(notes(&result).len(), 1);
}
#[test]
fn expansion_budget_resets_for_each_row() {
    let fixture = Fixture::new();
    let path = fixture.write_table(
        "| first | `r/F1` to `F1000` | ready |\n| second | `r/G1` to `G1000` | ready |",
    );
    let rows = prose(&path).unwrap();
    assert_eq!(rows.len(), 2);
    for (result, (interim, prefix)) in rows.into_iter().zip([("first", "F"), ("second", "G")]) {
        assert_eq!(
            result
                .get("interim")
                .and_then(V::as_str)
                .expect("row interim must be a string"),
            interim
        );
        let actual = result
            .get("observers")
            .expect("row must contain observers")
            .as_array()
            .expect("row observers must be an array")
            .iter()
            .map(|id| {
                id.as_str()
                    .expect("observer ID must be a string")
                    .to_owned()
            })
            .collect::<Vec<_>>();
        let expected = (1..=1000)
            .map(|n| format!("r/{prefix}{n}"))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        assert_eq!(ids(&result).len(), 1000);
        assert!(notes(&result).is_empty());
        assert!(result.get("range_limits").is_none());
    }
}
#[test]
fn unicode_identifier_categories_use_the_shared_python_regex_contract() {
    assert_eq!(ids(&row("`répo/F1`")), ["répo/F1"]);
    assert_eq!(ids(&row("`r²/F1`")), ["r²/F1"]);
    assert!(ids(&row("`r\u{301}/F1`")).is_empty());
    assert!(ids(&row("`a/b/c` `<r/F1>`")).is_empty());
}
#[test]
fn unicode_decimal_endpoints_expand_without_silent_refusal() {
    for range in [
        "`r/F١` to `F٣`",
        "`r/F१` to `F३`",
        "`r/F１` to `F３`",
        "`r/F𝟙` to `F𝟛`",
        "`r/F٠١` to `F٠٣`",
    ] {
        assert_eq!(ids(&row(range)), ["r/F1", "r/F2", "r/F3"], "{range}");
    }
    assert_eq!(ids(&row("`r/F0١` to `F0٣`")), ["r/F01", "r/F02", "r/F03"]);
}
#[test]
fn arbitrarily_large_endpoints_have_bounded_expansion_and_exact_counts() {
    let a = "18446744073709551616";
    let b = "18446744073709551618";
    for (range, expected) in [
        (
            format!("`r/F{a}` to `F{b}`"),
            [
                "r/F18446744073709551616",
                "r/F18446744073709551617",
                "r/F18446744073709551618",
            ],
        ),
        (
            format!("`r/F{b}` to `F{a}`"),
            [
                "r/F18446744073709551618",
                "r/F18446744073709551617",
                "r/F18446744073709551616",
            ],
        ),
    ] {
        let result = row(&range);
        let actual = result
            .get("observers")
            .expect("short range must contain observers")
            .as_array()
            .expect("short range observers must be an array")
            .iter()
            .map(|id| id.as_str().expect("observer ID must be a string"))
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        assert!(result.get("range_limits").is_none());
    }
    let range = format!("`r/F0` to `F{a}`");
    let result = row(&range);
    assert_eq!(ids(&result), ["r/F0".to_owned(), format!("r/F{a}")]);
    assert_eq!(
        notes(&result),
        [note(
            &range,
            "18446744073709551617 IDs exceed the remaining expansion budget of 1000"
        )]
    );
}
#[test]
fn range_order_deduplication_and_bearing_selection_are_preserved() {
    let result = row("bear on `r/Z` + `r/F1` through `F2` + `r/Z`");
    assert_eq!(ids(&result), ["r/F1", "r/F2", "r/Z"]);
    assert_eq!(result["select"], "bearing");
    assert_eq!(result["source"], "prose table");
}
#[test]
fn wrong_prefix_and_no_observer_neighbors_keep_their_meaning() {
    assert_eq!(ids(&row("`r/F1` to `r/G3`")), ["r/F1", "r/G3"]);
    let result = row("not an identifier");
    assert!(ids(&result).is_empty());
    assert_eq!(result["judge"], V::Null);
    assert_eq!(result["judged_by_text"], "not an identifier");
}
#[test]
fn prose_range_limits_are_retained_in_rows_and_aggregated_once() {
    let fixture = Fixture::new();
    fixture.write_table("| draft | `r/F1` to `F1001` | ready |");
    let result = fixture.route(r#"{"repo":"r","families":[{"id":"A","kind":"assembler","artifact_types":["image"],"path":"definition.md"},{"id":"F1"},{"id":"F1001"}]}"#).unwrap();
    let expected = note(
        "`r/F1` to `F1001`",
        "1001 IDs exceed the remaining expansion budget of 1000",
    );
    assert_eq!(
        notes(&result["assemblers"][0]["hand_offs"][0]),
        std::slice::from_ref(&expected)
    );
    assert_eq!(
        strings(&result["limits"]),
        [format!("r/A: hand-off 'draft': {expected}")]
    );
    assert_eq!(
        ids(&result["assemblers"][0]["hand_offs"][0]),
        ["r/F1", "r/F1001"]
    );
}
#[test]
fn declared_extension_limits_are_not_promoted_and_handoff_errors_survive() {
    let fixture = Fixture::new();
    let result = fixture.route(r#"{"repo":"r","families":[{"id":"A","kind":"assembler","artifact_types":["image"],"hand_offs":[{"interim":"draft","judge":"suite","range_limits":["extension only"],"extension":{"z":18446744073709551617,"a":2}}]}]}"#).unwrap();
    assert!(strings(&result["limits"]).is_empty());
    let handoff = &result["assemblers"][0]["hand_offs"][0];
    assert_eq!(notes(handoff), ["extension only"]);
    assert_eq!(
        handoff["extension"].encode(),
        r#"{"z":18446744073709551617,"a":2}"#
    );
    assert_eq!(fixture.route(r#"{"repo":"r","families":[{"id":"A","kind":"assembler","artifact_types":["image"],"hand_offs":[17]}]}"#).unwrap_err(), "hand-off must be object");
    let result = fixture.route(r#"{"repo":"r","families":[{"id":"A","kind":"assembler","artifact_types":["image"],"hand_offs":[null,{}]}]}"#).unwrap();
    assert_eq!(
        result["assemblers"][0]["hand_offs"][0],
        result["assemblers"][0]["hand_offs"][1]
    );
}
#[test]
fn missing_heading_and_unreadable_definition_remain_none() {
    let fixture = Fixture::new();
    let path = fixture.0.join("without-heading.md");
    fs::write(&path, "ordinary text").unwrap();
    assert!(prose(&path).is_none());
    assert!(prose(&fixture.0.join("missing.md")).is_none());
}
