//! Exercise the CLI against an agent that restarts or stays quiet after its final frame.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use iasis_api::{JobRecord, Outcome, Reply, Request, State, StepState};

fn watch(id: u64, json: bool, frames: &[&[u8]]) -> Output {
    let home = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(home.path().join("agent.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_iasis"));
    command
        .env("IASIS_HOME", home.path())
        .args(["jobs", &id.to_string(), "--watch"]);
    if json {
        command.arg("--json");
    }
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for (index, frame) in frames.iter().enumerate() {
        let deadline = Instant::now() + Duration::from_secs(5);
        let (mut stream, _) = loop {
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(Instant::now() < deadline, "missing watch for frame {index}");
                    thread::sleep(Duration::from_millis(10));
                }
                Err(error) => panic!("{error}"),
            }
        };
        stream.set_nonblocking(false).unwrap();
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
        stream.write_all(frame).unwrap();
        if index + 1 == frames.len() {
            assert_eq!(
                input.read_line(&mut line).unwrap(),
                0,
                "a watch accepts no further requests"
            );
        }
    }
    child.wait_with_output().unwrap()
}

fn frame(state: &State) -> Vec<u8> {
    let mut bytes = serde_json::to_vec(&Reply::State(Box::new(state.clone()))).unwrap();
    bytes.push(b'\n');
    bytes
}

#[test]
fn only_an_incomplete_reply_is_retried() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let id = state
        .jobs
        .iter()
        .find(|job| job.run.succeeded())
        .unwrap()
        .id;
    for json in [false, true] {
        let reply = frame(&state);
        assert!(watch(id, json, &[&reply[..180], &reply]).status.success());
        let malformed = watch(id, json, &[b"{\n"]);
        assert!(!malformed.status.success());
        assert!(String::from_utf8_lossy(&malformed.stderr).contains("reading the agent's reply"));
    }
}

#[test]
fn a_watch_reconnects_to_the_same_interrupted_job_without_repeating_the_operation() {
    let mut state: State =
        serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    state.jobs.retain(|job| job.outcome.is_none());
    let id = state.jobs[0].id;
    let active = state.clone();
    let job = &mut state.jobs[0];
    let reason =
        "The Iasis agent stopped during the restore. Check the device before restoring it again.";
    job.run.steps[0].state = StepState::Unconfirmed;
    job.run.steps[0].error = Some(reason.into());
    job.run.steps[0].estimated_completion_at = None;
    job.finished_at = Some(job.started_at);
    job.outcome = Some(Outcome::Unconfirmed);
    for json in [false, true] {
        let result = watch(id, json, &[&frame(&active), &frame(&state)]);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        if json {
            let jobs: Vec<JobRecord> =
                serde_json::from_str(output.lines().last().unwrap()).unwrap();
            assert_eq!(jobs[0].id, id);
            assert_eq!(jobs[0].outcome, Some(Outcome::Unconfirmed));
        }
        assert!(output.contains(reason), "{output}");
    }
}

#[test]
fn following_a_finished_job_exits_on_the_last_frame() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let done = state.jobs.iter().find(|job| job.run.succeeded()).unwrap();
    for json in [false, true] {
        let result = watch(done.id, json, &[&frame(&state)]);
        assert!(result.status.success(), "{result:?}");
        if json {
            let jobs: Vec<JobRecord> = serde_json::from_slice(&result.stdout).unwrap();
            assert_eq!(jobs, std::slice::from_ref(done));
        } else {
            assert!(String::from_utf8_lossy(&result.stdout).contains(&format!("Job {}", done.id)));
        }
    }
}
