use assert_cmd::cargo::cargo_bin_cmd;
use predicates::prelude::PredicateBooleanExt;
use predicates::str::contains;
use tempfile::tempdir;

#[test]
fn watchlist_cli_json_output_snapshot_like() {
    let dir = tempdir().expect("temp dir");
    let db_path = dir.path().join("fexter.db");
    let db_str = db_path.to_string_lossy().to_string();

    cargo_bin_cmd!("fexter")
        .env("FEXTER_DB_PATH", &db_str)
        .arg("watchlist")
        .arg("create")
        .arg("core")
        .assert()
        .success()
        .stdout(contains("created watchlist core"));

    cargo_bin_cmd!("fexter")
        .env("FEXTER_DB_PATH", &db_str)
        .arg("watchlist")
        .arg("add")
        .arg("core")
        .arg("AAPL")
        .assert()
        .success()
        .stdout(contains("added AAPL to core"));

    cargo_bin_cmd!("fexter")
        .env("FEXTER_DB_PATH", &db_str)
        .arg("watchlist")
        .arg("list")
        .arg("--json")
        .assert()
        .success()
        .stdout(contains("\"name\": \"core\"").and(contains("\"AAPL\"")));
}
