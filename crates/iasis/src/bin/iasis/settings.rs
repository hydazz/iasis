//! This computer's settings, and its supervision identity.

use std::{
    io::{self, IsTerminal, Write},
    path::Path,
};

use anyhow::{Context, Result, bail};
use base64::{Engine, engine::general_purpose::STANDARD};
use console::Term;
use iasis::{agent::Client, supervision, text::Details};
use iasis_api::{Hazard, Reply, Request, RestoreOptions, State, Supervision};
use serde::Serialize;
use zeroize::{Zeroize, Zeroizing};

use crate::{
    cli::{self, SupervisionCommand},
    output,
};

/// The settings `iasis settings --json` prints.
#[derive(Serialize)]
struct Shown<'a> {
    sharing: Option<&'a iasis_api::Sharing>,
    restore_settings: &'a iasis_api::RestoreSettings,
    confirmations: &'a iasis_api::Confirmations,
}

pub fn run(client: &mut Client, args: cli::Settings) -> Result<()> {
    if let Some(sharing) = args.sharing {
        client.request(&Request::Sharing {
            enabled: sharing.on(),
        })?;
    }
    let asks = [
        (Hazard::PowerSupply, args.confirm_supply),
        (Hazard::BootPreset, args.confirm_boot_preset),
    ];
    for (hazard, ask) in asks {
        if let Some(ask) = ask {
            client.request(&Request::SetConfirmation {
                hazard,
                ask: ask.on(),
            })?;
        }
    }
    let restore = RestoreOptions::from(args.restore);
    if !restore.is_empty() {
        client.request(&Request::RestoreSettings(restore))?;
    }
    let state = client.state()?;
    if args.json.json {
        return output::json(&Shown {
            sharing: state.sharing.as_ref(),
            restore_settings: &state.restore_settings,
            confirmations: &state.confirmations,
        });
    }
    print!("{}", view(&state));
    Ok(())
}

/// A setting as the option that changes it takes it.
fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// Each line is named for the option that changes it, like `git config --list`.
pub fn view(state: &State) -> String {
    let mut details = Details::default();
    if let Some(sharing) = &state.sharing {
        let value = match (&sharing.problem, sharing.enabled, sharing.ready) {
            (_, false, _) => "off".to_owned(),
            (Some(problem), true, _) => format!("on, not working: {problem}"),
            (None, true, true) => "on".into(),
            (None, true, false) => "on, starting".into(),
        };
        details.add("sharing", value);
    }
    let settings = &state.restore_settings;
    details.add("shutdown-macs", switch(settings.shutdown_macs));
    details.add("advance-setup", switch(settings.advance_setup));
    details.add("language", settings.setup.region.language.clone());
    details.add("locale", settings.setup.region.locale.clone());
    details.add("enroll", switch(settings.setup.enroll));
    for (name, ask) in crate::presets::confirmations(state) {
        details.add(name, switch(ask));
    }
    details.render(0)
}

pub fn supervision(client: &mut Client, command: Option<SupervisionCommand>) -> Result<()> {
    match &command {
        Some(SupervisionCommand::Create) => client.request(&Request::CreateSupervision)?,
        Some(SupervisionCommand::Import { file }) => {
            let archive = std::fs::read(file).with_context(|| file.display().to_string())?;
            client.request(&Request::CheckSupervisionAccess)?;
            let mut request = Request::ImportSupervision {
                pkcs12: STANDARD.encode(archive),
                password: read_password("Backup password: ")?.to_string(),
            };
            let imported = client.request(&request);
            if let Request::ImportSupervision { password, .. } = &mut request {
                password.zeroize();
            }
            imported?;
        }
        Some(SupervisionCommand::Export { file }) => {
            client.request(&Request::CheckSupervisionAccess)?;
            let password = read_password("New backup password: ")?;
            if *password != *read_password("Confirm backup password: ")? {
                bail!("The passwords don't match.");
            }
            let mut request = Request::ExportSupervision {
                password: password.to_string(),
            };
            let reply = client.ask(&request);
            if let Request::ExportSupervision { password } = &mut request {
                password.zeroize();
            }
            let archive = match reply? {
                Reply::Supervision(archive) => Zeroizing::new(STANDARD.decode(archive)?),
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent sent no identity."),
            };
            save(file, &archive)?;
        }
        Some(SupervisionCommand::Certificate { .. }) | None => {}
    }
    let supervision = client.state()?.supervision;
    if let Some(problem) = &supervision.problem {
        bail!("{problem}");
    }
    let certificate = supervision.certificate.as_deref().context(
        "This computer has no supervision identity. Create one with `iasis supervision create`, \
         or import one.",
    )?;
    if let Some(SupervisionCommand::Certificate { file }) = &command {
        std::fs::write(file, STANDARD.decode(certificate)?)
            .with_context(|| file.display().to_string())?;
    }
    print!("{}", view_supervision(&supervision));
    Ok(())
}

pub fn view_supervision(supervision: &Supervision) -> String {
    let mut details = Details::default();
    details.add("Name", supervision.name.as_deref().unwrap_or("Unnamed"));
    details.add_some("SHA-256", supervision.fingerprint.clone());
    details.render(0)
}

fn read_password(prompt: &str) -> Result<Zeroizing<String>> {
    let term = Term::stderr();
    if !term.is_term() || !io::stdin().is_terminal() {
        bail!("Run this command in an interactive terminal.");
    }
    term.write_str(prompt)?;
    let password = Zeroizing::new(term.read_secure_line()?);
    supervision::check_password(&password)?;
    Ok(password)
}

/// A new temporary file is readable only by its owner, so the key never sits in a file others
/// can read.
fn save(file: &Path, bytes: &[u8]) -> Result<()> {
    let folder = file
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut saved = tempfile::NamedTempFile::new_in(folder)?;
    saved.write_all(bytes)?;
    saved
        .persist(file)
        .with_context(|| file.display().to_string())?;
    Ok(())
}
