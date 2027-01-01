use serde_json::Value;
use std::process::Command;

fn run_cli_expect_error(args: &[&str]) -> Value {
    let bin = env!("CARGO_BIN_EXE_mscfetch");
    let out = Command::new(bin)
        .args(args)
        .output()
        .expect("failed to execute mscfetch binary");
    assert_eq!(
        out.status.code(),
        Some(1),
        "expected exit code 1 for {:?}, got {:?} (stdout: {}, stderr: {})",
        args,
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    let stdout = String::from_utf8_lossy(&out.stdout);
    serde_json::from_str(stdout.trim()).unwrap_or_else(|e| {
        panic!(
            "invalid JSON on stdout for {:?}: {e}\nstdout: {stdout}",
            args
        )
    })
}

#[test]
fn returns_valid_json_with_schema_version_on_unknown_flags() {
    let parsed = run_cli_expect_error(&["--unknown-flag", "--json"]);
    assert_eq!(parsed["schemaVersion"], 2);
    assert_eq!(parsed["success"], false);
    assert_eq!(parsed["errorCode"], "INVALID_ARGS");
    assert!(parsed.get("event").is_none());

    let ndjson_err = run_cli_expect_error(&["--unknown-flag", "--ndjson"]);
    assert_eq!(ndjson_err["event"], "error");
    assert_eq!(ndjson_err["errorCode"], "INVALID_ARGS");
}

#[test]
fn rejects_conflicting_numbered_and_no_numbered() {
    let parsed = run_cli_expect_error(&["--numbered", "--no-numbered", "--json"]);
    assert_eq!(parsed["success"], false);
    assert_eq!(parsed["errorCode"], "INVALID_ARGS");
    assert!(parsed["error"]
        .as_str()
        .unwrap_or("")
        .contains("--numbered"));
}

#[test]
fn rejects_combining_json_and_ndjson() {
    let parsed = run_cli_expect_error(&["--json", "--ndjson"]);
    assert_eq!(parsed["success"], false);
    assert_eq!(parsed["errorCode"], "INVALID_ARGS");
}

#[test]
fn validates_timeout_concurrency_convert_quality_and_cookies() {
    assert_eq!(
        run_cli_expect_error(&["-q", "test", "--timeout", "-5", "--json"])["errorCode"],
        "INVALID_ARGS"
    );
    assert_eq!(
        run_cli_expect_error(&["-q", "test", "--concurrency", "0", "--json"])["errorCode"],
        "INVALID_ARGS"
    );
    assert_eq!(
        run_cli_expect_error(&["--convert", ".", "-Q", "invalid", "--json"])["errorCode"],
        "INVALID_ARGS"
    );
    assert_eq!(
        run_cli_expect_error(&[
            "-q",
            "test",
            "--cookies",
            "a.txt",
            "--cookies-from-browser",
            "firefox",
            "--json"
        ])["errorCode"],
        "INVALID_ARGS"
    );
    assert_eq!(
        run_cli_expect_error(&[
            "-q",
            "test",
            "--cookies",
            "missing-cookies-999.txt",
            "--search-only",
            "--json"
        ])["errorCode"],
        "INVALID_ARGS"
    );
}
