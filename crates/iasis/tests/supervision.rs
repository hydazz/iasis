use std::{
    io::{BufRead, BufReader, Write},
    process::Command,
    thread,
};

use iasis_api::{Reply, Request};
#[cfg(unix)]
use std::os::unix::net::UnixListener;
#[cfg(windows)]
use uds_windows::UnixListener;

#[test]
fn refused_import_and_export_never_prompt_for_a_password() {
    assert_stops_before_prompt(Reply::Error("Access denied".into()), "Access denied");
}

#[test]
fn approved_import_and_export_require_a_terminal() {
    assert_stops_before_prompt(Reply::Ok, "terminal");
}

fn assert_stops_before_prompt(reply: Reply, reason: &str) {
    let reply = serde_json::to_string(&reply).unwrap();
    for operation in ["import", "export"] {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("identity.p12");
        std::fs::write(&file, b"original").unwrap();
        let listener = UnixListener::bind(home.path().join("agent.sock")).unwrap();
        let reply = reply.clone();
        let agent = thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut input = BufReader::new(stream);
            let mut line = String::new();
            input.read_line(&mut line).unwrap();
            let request = serde_json::from_str::<Request>(&line).unwrap();
            assert_eq!(request, Request::CheckSupervisionAccess);
            writeln!(input.get_mut(), "{reply}").unwrap();
            assert_eq!(input.read_line(&mut line).unwrap(), 0);
        });
        let result = Command::new(env!("CARGO_BIN_EXE_iasis"))
            .env("IASIS_HOME", home.path())
            .args(["supervision", operation])
            .arg(&file)
            .output()
            .unwrap();
        assert_eq!(result.status.code(), Some(1), "{result:?}");
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(error.contains(reason), "{error}");
        assert!(!error.to_lowercase().contains("password"), "{error}");
        agent.join().unwrap();
        assert_eq!(std::fs::read(file).unwrap(), b"original");
    }
}
