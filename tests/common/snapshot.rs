// tests/common/snapshot.rs - The corpus and checked-in snapshots, shared by
// snapshot_tests.rs and property_tests.rs. Std only: tools/diff-vs-release.sh
// copies tests/common into old releases, where this must still compile.
#![allow(dead_code)] // release_diff.rs uses none of it

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

pub fn repo_path(relative: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join(relative)
}

pub fn corpus() -> Vec<String> {
    let path = repo_path("tests/corpus/expressions.txt");
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("cannot read {}: {e}", path.display()));
    raw.lines()
        .filter(|line| !line.trim().is_empty())
        .map(str::to_string)
        .collect()
}

/// Compare `actual` against the checked-in snapshot, or rewrite it when
/// `UPDATE_SNAPSHOTS=1` is set.
pub fn assert_snapshot(name: &str, actual: &str) {
    let path = repo_path(&format!("tests/snapshots/{name}"));

    if std::env::var("UPDATE_SNAPSHOTS").is_ok() {
        std::fs::write(&path, actual)
            .unwrap_or_else(|e| panic!("cannot write {}: {e}", path.display()));
        return;
    }

    let expected = std::fs::read_to_string(&path).unwrap_or_else(|e| {
        panic!(
            "cannot read snapshot {}: {e}\n\
             Create it with: UPDATE_SNAPSHOTS=1 cargo test --test snapshot_tests",
            path.display()
        )
    });

    if expected == actual {
        return;
    }

    let mut report = String::new();
    let mut shown = 0;
    for (line_no, (want, got)) in expected.lines().zip(actual.lines()).enumerate() {
        if want != got && shown < 10 {
            let _ = write!(
                report,
                "\n  line {}:\n    expected: {want}\n    actual:   {got}",
                line_no + 1
            );
            shown += 1;
        }
    }
    if expected.lines().count() != actual.lines().count() {
        let _ = write!(
            report,
            "\n  line count changed: {} -> {}",
            expected.lines().count(),
            actual.lines().count()
        );
    }

    panic!(
        "Snapshot `{name}` no longer matches — behavior visible to users changed.\n\
         If the change is intentional, regenerate and review the diff:\n\
         \x20   UPDATE_SNAPSHOTS=1 cargo test --test snapshot_tests\n{report}"
    );
}
