//! The agent's socket: one connection streams the state, and each request takes its own.

use std::{
    fs::File,
    io::{self, BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::unix::net::UnixStream,
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use gtk::gio;
use iasis_api::{Reply, Request, State, Timeline};
use zeroize::{Zeroize, Zeroizing};

fn socket() -> PathBuf {
    std::env::var_os("IASIS_HOME").map_or_else(
        || PathBuf::from("/run/iasis/agent.sock"),
        |home| PathBuf::from(home).join("agent.sock"),
    )
}

pub enum Event {
    State(Box<State>),
    /// Why the app has no state.
    Problem(String),
}

/// Why an action did not happen, as an alert shows it.
pub struct Failure {
    pub title: &'static str,
    pub message: String,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self {
            title: "Action Failed",
            message: message.into(),
        }
    }
}

/// Follow the agent's state on a thread of its own, looking for the agent again each second
/// while it is absent.
pub fn follow() -> async_channel::Receiver<Event> {
    // Let the watch socket apply backpressure while the UI is busy.
    let (sender, receiver) = async_channel::bounded(1);
    thread::Builder::new()
        .name("agent".into())
        .spawn(move || {
            loop {
                let problem = match watch(&sender) {
                    Ok(()) => return,
                    Err(problem) => problem,
                };
                if sender.send_blocking(Event::Problem(problem)).is_err() {
                    return;
                }
                thread::sleep(Duration::from_secs(1));
            }
        })
        .expect("starting the agent thread");
    receiver
}

/// Pass on states until the connection ends. Returns `Ok` once nobody listens.
fn watch(sender: &async_channel::Sender<Event>) -> Result<(), String> {
    let mut stream = connect()?;
    send(&mut stream, &Request::Watch).map_err(|error| error.to_string())?;
    for line in BufReader::new(stream).lines() {
        let line = line.map_err(|error| error.to_string())?;
        let event = match serde_json::from_str(&line) {
            Ok(Reply::State(state)) => Event::State(state),
            Ok(Reply::Error(message)) => return Err(message),
            Ok(_) => return Err("The agent sent an unexpected reply to a status request.".into()),
            Err(error) => return Err(format!("Iasis can't read the agent's state. {error}")),
        };
        if sender.send_blocking(event).is_err() {
            return Ok(());
        }
    }
    Err(CLOSED.into())
}

fn connect() -> Result<UnixStream, String> {
    let socket = socket();
    UnixStream::connect(&socket).map_err(|error| match error.kind() {
        io::ErrorKind::NotFound | io::ErrorKind::ConnectionRefused => format!(
            "No agent is listening at {}. Start it with systemctl start iasisd.",
            socket.display()
        ),
        io::ErrorKind::PermissionDenied => {
            "You don't have access to the agent. Add your user to the iasis group, then sign in again.".into()
        }
        _ => error.to_string(),
    })
}

fn send(stream: &mut UnixStream, request: &Request) -> io::Result<()> {
    // A supervision request carries a password.
    let mut line = Zeroizing::new(serde_json::to_vec(request).map_err(io::Error::other)?);
    line.push(b'\n');
    stream.write_all(&line)
}

const CLOSED: &str = "The agent closed the connection.";

/// The reply line, or `None` when the agent closed the connection without one.
fn read_reply(stream: &UnixStream) -> Result<Option<Reply>, String> {
    let mut line = String::new();
    BufReader::new(stream)
        .read_line(&mut line)
        .map_err(|error| error.to_string())?;
    if line.is_empty() {
        return Ok(None);
    }
    serde_json::from_str(&line)
        .map(Some)
        .map_err(|error| format!("Iasis can't read the agent's reply. {error}"))
}

fn reply(stream: &UnixStream) -> Result<Reply, String> {
    match read_reply(stream)? {
        None => Err(CLOSED.into()),
        Some(Reply::Error(message)) => Err(message),
        Some(reply) => Ok(reply),
    }
}

pub async fn plan(request: Request, instruction: impl Fn(&str)) -> Result<Reply, String> {
    stream(request, |reply| match reply {
        Reply::Preparing(message) => {
            instruction(&message);
            None
        }
        reply => Some(reply),
    })
    .await
}

pub async fn timeline(
    hub: &str,
    port: iasis_api::Port,
    samples: bool,
    mut update: impl FnMut(Timeline),
) -> String {
    let request = Request::Timeline {
        hub: hub.to_owned(),
        port,
        samples,
    };
    match stream(request, |reply| match reply {
        Reply::Timeline(batch) => {
            update(batch);
            None
        }
        reply => Some(reply),
    })
    .await
    {
        Err(message) => message,
        Ok(_) => "The agent sent an unexpected timeline.".into(),
    }
}

/// Dropping this future closes the request's connection.
async fn stream(
    request: Request,
    mut receive: impl FnMut(Reply) -> Option<Reply>,
) -> Result<Reply, String> {
    use gio::prelude::*;
    let address = gio::UnixSocketAddress::new(&socket());
    let stream = gio::SocketClient::new()
        .connect_future(&address)
        .await
        .map_err(|e| e.to_string())?;
    let mut line = serde_json::to_vec(&request).map_err(|e| e.to_string())?;
    line.push(b'\n');
    let (_, _, error) = stream
        .output_stream()
        .write_all_future(line, Default::default())
        .await
        .map_err(|(_, e)| e.to_string())?;
    if let Some(error) = error {
        return Err(error.to_string());
    }
    let input = gio::DataInputStream::new(&stream.input_stream());
    loop {
        let line = input
            .read_line_utf8_future(Default::default())
            .await
            .map_err(|e| e.to_string())?
            .ok_or(CLOSED)?;
        match serde_json::from_str(&line).map_err(|e| e.to_string())? {
            Reply::Error(message) => return Err(message),
            reply => {
                if let Some(value) = receive(reply) {
                    return Ok(value);
                }
            }
        }
    }
}

/// Ask once, off the main loop. An error reply is an `Err`.
pub async fn ask(mut request: Request) -> Result<Reply, String> {
    gio::spawn_blocking(move || {
        let replied = connect().and_then(|mut stream| {
            send(&mut stream, &request).map_err(|error| error.to_string())?;
            reply(&stream)
        });
        if let Request::ImportSupervision { password, .. }
        | Request::ExportSupervision { password } = &mut request
        {
            password.zeroize();
        }
        replied
    })
    .await
    .unwrap_or_else(|_| Err("The request failed.".into()))
}

pub async fn perform(request: Request) -> Result<(), Failure> {
    let restore = matches!(request, Request::Restore { .. });
    let update = matches!(request, Request::Update { .. });
    match ask(request).await.map_err(Failure::new)? {
        Reply::Submission(result) if restore => {
            if result.skipped.is_empty() {
                return Ok(());
            }
            Err(Failure {
                title: if result.jobs.is_empty() {
                    "Nothing to Restore"
                } else {
                    "Some Devices Skipped"
                },
                message: result.warnings(),
            })
        }
        Reply::FirmwareCurrent if update => Ok(()),
        Reply::Ok | Reply::Jobs(_) if !restore => Ok(()),
        _ => Err(Failure::new("The agent sent an unexpected command reply.")),
    }
}

/// Send an IPSW into the agent's store, reporting the bytes sent. The agent checks the
/// archive before it replies.
pub async fn import(path: PathBuf, progress: async_channel::Sender<u64>) -> Result<(), String> {
    gio::spawn_blocking(move || upload(&path, &progress))
        .await
        .unwrap_or_else(|_| Err("The import failed.".into()))
}

fn upload(path: &Path, progress: &async_channel::Sender<u64>) -> Result<(), String> {
    const REPORT: u64 = 32 << 20;
    let mut file = File::open(path).map_err(|error| error.to_string())?;
    let bytes = file.metadata().map_err(|error| error.to_string())?.len();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or("The file has no name.")?
        .to_owned();
    let mut stream = connect()?;
    send(&mut stream, &Request::Import { name, bytes }).map_err(|error| error.to_string())?;
    let mut buffer = vec![0; 1 << 20];
    let mut sent = 0;
    // The agent can reply with an error before it has read the whole upload.
    let transmission = loop {
        if sent == bytes {
            break Ok(());
        }
        let read = match file.read(&mut buffer[..(bytes - sent).min(1 << 20) as usize]) {
            Ok(0) => break Ok(()),
            Ok(read) => read,
            Err(error) => break Err(error.to_string()),
        };
        if let Err(error) = stream.write_all(&buffer[..read]) {
            break Err(error.to_string());
        }
        sent += read as u64;
        if sent % REPORT == 0 || sent == bytes {
            let _ = progress.send_blocking(sent);
        }
    };
    let _ = stream.shutdown(Shutdown::Write);
    match read_reply(&stream)? {
        Some(Reply::Error(message)) => Err(message),
        None => {
            transmission?;
            Err(CLOSED.into())
        }
        Some(_) => {
            transmission?;
            if sent == bytes {
                Ok(())
            } else {
                Err("The upload ended before the whole image reached the agent.".into())
            }
        }
    }
}
