//! Exercise the CLI against an agent that restarts or stays quiet after its final frame.
#![cfg(unix)]

use std::{
    io::{BufRead, BufReader, Write},
    os::unix::net::UnixListener,
    process::{Command, Output, Stdio},
    thread,
    time::{Duration, Instant},
};

use iasis_api::{JobRecord, OperationState, Reply, Request, State, StepState};

fn accept(listener: &UnixListener) -> std::os::unix::net::UnixStream {
    let deadline = Instant::now() + Duration::from_secs(5);
    let (stream, _) = loop {
        match listener.accept() {
            Ok(connection) => break connection,
            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                assert!(Instant::now() < deadline, "the CLI did not connect");
                thread::sleep(Duration::from_millis(10));
            }
            Err(error) => panic!("{error}"),
        }
    };
    stream.set_nonblocking(false).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
}

fn watch(id: u64, json: bool, frames: &[&[u8]]) -> Output {
    jobs(&id.to_string(), true, json, frames)
}

fn jobs(ids: &str, watch: bool, json: bool, frames: &[&[u8]]) -> Output {
    let home = tempfile::tempdir().unwrap();
    let listener = UnixListener::bind(home.path().join("agent.sock")).unwrap();
    listener.set_nonblocking(true).unwrap();
    let mut command = Command::new(env!("CARGO_BIN_EXE_iasis"));
    command.env("IASIS_HOME", home.path()).args(["jobs", ids]);
    if watch {
        command.arg("--watch");
    }
    if json {
        command.arg("--json");
    }
    let child = command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    for (index, frame) in frames.iter().enumerate() {
        let mut stream = accept(&listener);
        let mut input = BufReader::new(stream.try_clone().unwrap());
        let mut line = String::new();
        input.read_line(&mut line).unwrap();
        let request: Request = serde_json::from_str(&line).unwrap();
        assert!(matches!(
            (watch, request),
            (true, Request::Watch) | (false, Request::State)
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
fn inspecting_and_following_the_same_batch_have_different_exit_semantics() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    for watch in [false, true] {
        let result = jobs("6,11", watch, false, &[&frame(&state)]);
        assert_eq!(result.status.success(), !watch, "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        assert!(
            output.contains("Invalid Profile (MCProfileErrorDomain 1000)"),
            "{output}"
        );
        if watch {
            assert!(
                output.contains("Restore: 2 complete\nAdvance Setup: 1 complete, 1 failed"),
                "{output}"
            );
            assert!(output.contains("Details: iasis jobs 11"));
        }
    }
}

#[test]
fn only_an_incomplete_reply_is_retried() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let id = state.jobs.iter().find(|job| job.succeeded()).unwrap().id;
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
    state.jobs.retain(|job| !job.run.finished());
    let id = state.jobs[0].id;
    let active = state.clone();
    let job = &mut state.jobs[0];
    let reason =
        "The Iasis agent stopped during the restore. Check the device before restoring it again.";
    job.run.steps[0].state = StepState::Unconfirmed;
    job.run.steps[0].error = Some(reason.into());
    job.run.steps[0].estimated_completion_at = None;
    job.finished_at = Some(job.started_at);
    job.run.steps.truncate(1);
    job.operations = job.run.operations();
    for json in [false, true] {
        let result = watch(id, json, &[&frame(&active), &frame(&state)]);
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let output = String::from_utf8(result.stdout).unwrap();
        if json {
            let jobs: Vec<JobRecord> =
                serde_json::from_str(output.lines().last().unwrap()).unwrap();
            assert_eq!(jobs[0].id, id);
            assert_eq!(jobs[0].operations[0].state, OperationState::Unconfirmed);
        }
        assert!(output.contains(reason), "{output}");
    }
}

#[test]
fn following_a_finished_job_exits_on_the_last_frame() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let done = state.jobs.iter().find(|job| job.succeeded()).unwrap();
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

#[test]
fn a_partial_restore_reports_the_refusal_even_if_every_admitted_job_succeeds() {
    let state: State = serde_json::from_str(include_str!("../../api/fixtures/state.json")).unwrap();
    let done = state.jobs.iter().find(|job| job.succeeded()).unwrap();
    let replies: Vec<Reply> =
        serde_json::from_str(include_str!("../../api/fixtures/replies.json")).unwrap();
    let plan = replies
        .iter()
        .find(|r| matches!(r, Reply::Plan(_)))
        .unwrap();
    let instruction = "Pairing requested";
    let preparing = serde_json::to_string(&Reply::Preparing(instruction.into())).unwrap();
    let refused = "00100000a5150007";
    let reason = "The device is busy.";
    let submission = Reply::Submission(iasis_api::Submission {
        jobs: [("00020000a5150009".into(), done.id)].into(),
        skipped: [(refused.into(), reason.into())].into(),
    });
    for detach in [false, true] {
        let home = tempfile::tempdir().unwrap();
        let listener = UnixListener::bind(home.path().join("agent.sock")).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_iasis"));
        command.env("IASIS_HOME", home.path()).args([
            "restore",
            "2,3",
            "--hub",
            "80000000a515000f",
            "--yes",
        ]);
        if detach {
            command.args(["--detach", "--json"]);
        }
        let child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        listener.set_nonblocking(true).unwrap();
        let mut input = BufReader::new(accept(&listener));
        let state = Reply::State(Box::new(state.clone()));
        for (index, reply) in [&state, plan, &submission, &state].into_iter().enumerate() {
            let mut preparation;
            let input = if index == 1 {
                preparation = BufReader::new(accept(&listener));
                &mut preparation
            } else {
                &mut input
            };
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            let request: Request = serde_json::from_str(&line).unwrap();
            assert!(matches!(
                (index, request),
                (0, Request::State)
                    | (1, Request::Plan { .. })
                    | (2, Request::Restore { .. })
                    | (3, Request::Watch)
            ));
            if index == 1 {
                writeln!(input.get_mut(), "{preparing}").unwrap();
            }
            writeln!(input.get_mut(), "{}", serde_json::to_string(reply).unwrap()).unwrap();
            if detach && index == 2 {
                break;
            }
        }
        let result = child.wait_with_output().unwrap();
        assert!(!result.status.success(), "{result:?}");
        let errors = String::from_utf8_lossy(&result.stderr);
        assert!(errors.contains(instruction));
        assert!(
            errors
                .lines()
                .any(|line| line.contains(refused) && line.contains(reason))
        );
        if detach {
            assert_eq!(
                serde_json::from_slice::<Vec<u64>>(&result.stdout).unwrap(),
                [done.id]
            );
        }
    }
}
