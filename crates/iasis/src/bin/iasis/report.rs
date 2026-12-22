//! The diagnostic report, which the agent writes so the apps can save the same file.

use std::{
    io::{self, Write},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use chrono::Local;
use iasis::agent::Client;
use iasis_api::{Reply, Request};

pub fn save(client: &mut Client, file: Option<PathBuf>) -> Result<()> {
    let report = match client.ask(&Request::Report)? {
        Reply::Report(report) => report,
        Reply::Error(error) => bail!(error),
        _ => bail!("The agent sent no report."),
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
    println!("{}: saved", file.display());
    Ok(())
}
