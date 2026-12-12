//! A hub's diagnostics and the diagnostic report.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

use anyhow::{Context, Result, bail};
use chrono::Local;
use iasis::agent::Client;
use iasis_api::{Diagnostics, HubView, Reply, Request};

use crate::{
    cli,
    output::{self, Watch},
    target,
};

pub fn run(client: &mut Client, args: cli::Diagnostics) -> Result<()> {
    let mut watch = args.watch.then(|| Watch::new(args.json));
    if let Some(watch) = &watch {
        watch.start()?;
    }
    loop {
        let state = client.state()?;
        let hub = target::hub(&state, args.hub.hub.as_deref())?;
        let diagnostics = match client.ask(&Request::Diagnostics {
            hub: hub.serial.clone(),
        })? {
            Reply::Diagnostics(diagnostics) => *diagnostics,
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent sent no diagnostics"),
        };
        let Some(watch) = &mut watch else {
            if args.json {
                return output::json(&diagnostics);
            }
            print!("{}", view(hub, &diagnostics));
            return Ok(());
        };
        let text = view(hub, &diagnostics);
        watch.show(
            &diagnostics,
            |_| text.clone(),
            |_| vec![(String::new(), text.clone())],
        )?;
        thread::sleep(Duration::from_secs(1));
    }
}

pub fn view(hub: &HubView, diagnostics: &Diagnostics) -> String {
    let mut text = format!(
        "{}  {}\n  IasisOS {}\n",
        hub.title, hub.serial, hub.firmware
    );
    iasis::describe::hub(&mut text, hub, diagnostics).expect("writing to a string");
    text
}

pub fn report(client: &mut Client, file: Option<PathBuf>) -> Result<()> {
    let report = match client.ask(&Request::Report)? {
        Reply::Report(report) => report,
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent sent no report"),
    };
    if file.as_deref() == Some(Path::new("-")) {
        return match io::stdout().write_all(report.as_bytes()) {
            // The reader, such as `head`, has what it wants.
            Err(error) if error.kind() == io::ErrorKind::BrokenPipe => Ok(()),
            written => Ok(written?),
        };
    }
    let file = file.unwrap_or_else(|| {
        let made = Local::now().format("%Y%m%d-%H%M%S");
        format!("iasis-report-{made}.log").into()
    });
    std::fs::write(&file, report).with_context(|| file.display().to_string())?;
    println!("Saved {}", file.display());
    Ok(())
}
