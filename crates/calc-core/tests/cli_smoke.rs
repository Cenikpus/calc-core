use std::io::Write;
use std::process::{Command, Stdio};

#[test]
fn smoke_evaluates_lines() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_calc-smoke"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn calc-smoke");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"2 + 3 * 4\n1/3 + 1/6\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    assert_eq!(String::from_utf8(output.stdout).unwrap(), "14\n1/2\n");
}

#[test]
fn smoke_reports_errors_to_stderr_and_continues() {
    let mut child = Command::new(env!("CARGO_BIN_EXE_calc-smoke"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn calc-smoke");
    child
        .stdin
        .take()
        .unwrap()
        .write_all(b"2 + 3 * 4\n1/0\n1/3 + 1/6\n")
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let stdout = String::from_utf8(output.stdout).unwrap();
    assert!(
        stdout.contains("14\n"),
        "stdout missing first result: {stdout:?}"
    );
    assert!(
        stdout.contains("1/2\n"),
        "stdout missing second result: {stdout:?}"
    );
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("Error:"),
        "stderr missing Error: for bad line: {stderr:?}"
    );
}
