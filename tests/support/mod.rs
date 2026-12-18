//! Resolve fixture output for the local verifier and standalone Cargo tests.
use std::path::PathBuf;

pub fn fixture_root() -> PathBuf {
    std::env::var_os("ROUTE_TEST_SCRATCH").map_or_else(
        || PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("target"),
        PathBuf::from,
    )
}
