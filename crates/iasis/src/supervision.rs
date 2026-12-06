//! Pair enrolled devices using the host's supervision identity.

use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, anyhow};
use base64::Engine;
use restorekit::recovery::Supervisor;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

use crate::permissions;

/// The private key in supervision.pem is unencrypted. Restrict access to the agent.
pub struct Supervision {
    file: PathBuf,
    /// Distinguish a missing identity from an unreadable one.
    identity: Mutex<Result<Option<Arc<Supervisor>>, String>>,
}

impl Default for Supervision {
    fn default() -> Self {
        Self {
            file: PathBuf::new(),
            identity: Mutex::new(Ok(None)),
        }
    }
}

impl Supervision {
    /// Open the identity or generate it on first use. Tighten permissions before reading an
    /// existing key.
    pub fn open(file: &Path) -> Self {
        let held = (|| {
            permissions::private_directory(file.parent().context("missing state directory")?)?;
            match load(file)? {
                Some(identity) => {
                    permissions::private_file(file)?;
                    Ok(Some(identity))
                }
                None => create(file).map(Some),
            }
        })();
        Self::holding(file, held)
    }

    #[cfg(test)]
    fn read(file: &Path) -> Self {
        Self::holding(file, load(file))
    }

    fn holding(file: &Path, identity: Result<Option<Supervisor>>) -> Self {
        if let Err(error) = &identity {
            log::error!("Supervision identity unusable: {error:#}");
        }
        Self {
            file: file.to_owned(),
            identity: Mutex::new(
                identity
                    .map(|identity| identity.map(Arc::new))
                    .map_err(|error| format!("{error:#}")),
            ),
        }
    }

    pub fn supervisor(&self) -> Result<Option<Arc<Supervisor>>> {
        self.identity
            .lock()
            .unwrap()
            .clone()
            .map_err(|error| anyhow!(error))
    }

    pub fn import(&self, pkcs12: &[u8], password: &SecretString) -> Result<()> {
        let identity = Supervisor::from_pkcs12(pkcs12, password.expose_secret())?;
        save(&self.file, &identity)?;
        *self.identity.lock().unwrap() = Ok(Some(Arc::new(identity)));
        log::info!("Supervision identity imported");
        Ok(())
    }

    pub fn export(&self, password: &SecretString) -> Result<Vec<u8>> {
        let identity = self
            .supervisor()?
            .context("The agent has no supervision identity")?;
        let archive = identity.to_pkcs12(password.expose_secret())?;
        log::info!("Supervision identity exported");
        Ok(archive)
    }

    pub fn state(&self) -> iasis_api::Supervision {
        match &*self.identity.lock().unwrap() {
            Ok(Some(identity)) => iasis_api::Supervision {
                name: identity.name(),
                certificate: identity
                    .certificate()
                    .ok()
                    .map(|der| base64::engine::general_purpose::STANDARD.encode(der)),
                problem: None,
            },
            Ok(None) => iasis_api::Supervision::default(),
            Err(problem) => iasis_api::Supervision {
                problem: Some(problem.clone()),
                ..Default::default()
            },
        }
    }
}

fn load(file: &Path) -> Result<Option<Supervisor>> {
    let pem = match fs::read(file) {
        Ok(pem) => Zeroizing::new(pem),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error).with_context(|| format!("reading {}", file.display())),
    };
    Supervisor::from_pem(&pem)
        .map(Some)
        .map_err(|error| anyhow!("{}: {error}", file.display()))
}

fn create(file: &Path) -> Result<Supervisor> {
    let name = identity_name(host_name());
    let identity = Supervisor::generate(&name)?;
    save(file, &identity)?;
    log::info!("Created supervision identity {name}");
    Ok(identity)
}

/// Limit the X.509 common name to 64 characters.
fn identity_name(host: Option<String>) -> String {
    let name = match host {
        Some(host) => format!("Iasis on {}", host.trim_end_matches(".local")),
        None => "Iasis".into(),
    };
    name.chars().take(64).collect()
}

/// Flush and rename a private temporary file so readers see a complete identity.
fn save(file: &Path, identity: &Supervisor) -> Result<()> {
    let directory = file.parent().context("missing state directory")?;
    permissions::private_directory(directory)?;
    let mut pem = tempfile::NamedTempFile::new_in(directory)?;
    permissions::private_file(pem.path())?;
    pem.write_all(&identity.to_pem()?)?;
    pem.as_file().sync_all()?;
    pem.persist(file)
        .with_context(|| format!("saving {}", file.display()))?;
    Ok(())
}

fn host_name() -> Option<String> {
    #[cfg(unix)]
    return nix::unistd::gethostname().ok()?.into_string().ok();
    #[cfg(windows)]
    return std::env::var("COMPUTERNAME").ok();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn the_agent_makes_one_private_identity_and_keeps_it() {
        let home = tempfile::tempdir().unwrap();
        let state = home.path().join("state");
        let file = state.join("supervision.pem");
        assert_eq!(Supervision::read(&file).state(), Default::default());

        let made = Supervision::open(&file).state();
        assert!(
            made.name
                .as_deref()
                .is_some_and(|name| name.starts_with("Iasis"))
        );
        assert!(made.certificate.is_some() && made.problem.is_none());
        #[cfg(unix)]
        assert_eq!((mode(&file), mode(&state)), (0o600, 0o700));

        // Opening an existing identity tightens loose permissions and keeps the key.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&state, fs::Permissions::from_mode(0o755)).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();
        }
        assert_eq!(Supervision::open(&file).state(), made);
        #[cfg(unix)]
        assert_eq!((mode(&file), mode(&state)), (0o600, 0o700));
        assert_eq!(Supervision::read(&file).state(), made);
    }

    #[test]
    fn an_imported_identity_replaces_the_held_one_and_a_wrong_password_changes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("state/supervision.pem");
        let elsewhere = Supervision::open(&home.path().join("elsewhere/supervision.pem"));
        let password = SecretString::from("correct horse");
        let archive = elsewhere.export(&password).unwrap();
        let held = Supervision::open(&file);
        assert_ne!(held.state(), elsewhere.state());
        held.import(&archive, &password).unwrap();
        assert_eq!(held.state(), elsewhere.state());
        assert_eq!(Supervision::read(&file).state(), elsewhere.state());
        assert!(held.import(&archive, &SecretString::from("wrong")).is_err());
        assert_eq!(held.state(), elsewhere.state());
    }

    #[test]
    fn an_unreadable_identity_is_reported_and_never_replaced() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("state/supervision.pem");
        Supervision::open(&file);
        fs::write(&file, "not an identity").unwrap();
        let held = Supervision::open(&file);
        assert!(held.state().problem.is_some());
        assert!(held.supervisor().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"not an identity");
    }

    #[test]
    fn a_long_host_name_still_makes_an_identity() {
        let name = identity_name(Some(format!("{}.local", "h".repeat(63))));
        assert!(Supervisor::generate(&name).is_ok());
    }
}
