//! Exercise the CLI against a watch that stays quiet after its final frame.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    process::{Command, Stdio},
    time::Duration,
};

use iasis_api::{Reply, Request, State};

#[test]
fn following_a_finished_job_exits_on_the_last_frame() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let done = state.jobs.iter().find(|job| job.run.succeeded()).unwrap();
    let home = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(home.path().join("agent.sock")).unwrap();
    for json in [false, true] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_iasis"));
        command
            .env("IASIS_HOME", home.path())
            .args(["jobs", &done.id.to_string(), "--watch"]);
        if json {
            command.arg("--json");
        }
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(5)))
            .unwrap();
        let mut input = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        input.read_line(&mut line).unwrap();
        assert!(matches!(
            serde_json::from_str(&line).unwrap(),
            Request::Watch
        ));
        writeln!(
            stream,
            "{}",
            serde_json::to_string(&Reply::State(Box::new(state.clone()))).unwrap()
        )
        .unwrap();
        assert_eq!(
            input.read_line(&mut line).unwrap(),
            0,
            "a watch accepts no further requests"
        );
        let result = child.wait_with_output().unwrap();
        assert!(result.status.success(), "{result:?}");
        if json {
            let jobs: Vec<iasis_api::JobRecord> = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(jobs, std::slice::from_ref(done));
        } else {
            assert!(String::from_utf8_lossy(&result.stdout).contains(&format!("Job {}", done.id)));
        }
    }
}
