//! Pair enrolled devices using the host's supervision identity.

use std::{
    fs, io,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use anyhow::{Context, Result, anyhow, bail, ensure};
use base64::Engine;
use restorekit::recovery::Supervisor;
use secrecy::{ExposeSecret, SecretString};
use zeroize::Zeroizing;

use crate::permissions;

pub fn check_password(password: &str) -> Result<()> {
    ensure!(!password.is_empty(), "A backup password is required");
    Ok(())
}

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
    /// Open the identity, if there is one. Tighten permissions before reading an existing key.
    pub fn open(file: &Path) -> Self {
        let held = (|| {
            permissions::private_directory(file.parent().context("missing state directory")?)?;
            let identity = load(file)?;
            if identity.is_some() {
                permissions::private_file(file)?;
            }
            Ok(identity)
        })();
        Self::holding(file, held)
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

    /// Generate an identity when there is none. Never replace one, even an unreadable one.
    pub fn create(&self) -> Result<()> {
        let mut held = self.identity.lock().unwrap();
        match &*held {
            Ok(None) => {}
            Ok(Some(_)) => bail!("The agent already has a supervision identity"),
            Err(problem) => bail!("{problem}"),
        }
        let identity = Supervisor::generate("Iasis")?;
        save(&self.file, &identity)?;
        *held = Ok(Some(Arc::new(identity)));
        log::info!("Supervision identity created");
        Ok(())
    }

    pub fn import(&self, pkcs12: &[u8], password: &SecretString) -> Result<()> {
        let password = password.expose_secret();
        check_password(password)?;
        let identity = Supervisor::from_pkcs12(pkcs12, password)?;
        save(&self.file, &identity)?;
        *self.identity.lock().unwrap() = Ok(Some(Arc::new(identity)));
        log::info!("Supervision identity imported");
        Ok(())
    }

    pub fn export(&self, password: &SecretString) -> Result<Vec<u8>> {
        let password = password.expose_secret();
        check_password(password)?;
        let identity = self
            .supervisor()?
            .context("The agent has no supervision identity")?;
        let archive = identity.to_pkcs12(password)?;
        log::info!("Supervision identity exported");
        Ok(archive)
    }

    pub fn state(&self) -> iasis_api::Supervision {
        match &*self.identity.lock().unwrap() {
            Ok(Some(identity)) => {
                let der = identity.certificate().ok();
                iasis_api::Supervision {
                    name: identity.name(),
                    certificate: der
                        .as_ref()
                        .map(|der| base64::engine::general_purpose::STANDARD.encode(der)),
                    fingerprint: der.as_deref().map(fingerprint),
                    problem: None,
                }
            }
            Ok(None) => iasis_api::Supervision::default(),
            Err(problem) => iasis_api::Supervision {
                problem: Some(problem.clone()),
                ..Default::default()
            },
        }
    }
}

/// SHA-256 in colon-separated hex, as Apple Configurator and Keychain Access show it.
fn fingerprint(der: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(der)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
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

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    fn mode(path: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    #[test]
    fn an_identity_is_made_only_when_asked_and_never_replaced() {
        let home = tempfile::tempdir().unwrap();
        let state = home.path().join("state");
        let file = state.join("supervision.pem");
        let held = Supervision::open(&file);
        assert_eq!(held.state(), Default::default());
        assert!(!file.exists());

        held.create().unwrap();
        let made = held.state();
        assert_eq!(made.name.as_deref(), Some("Iasis"));
        assert!(made.certificate.is_some() && made.problem.is_none());
        #[cfg(unix)]
        assert_eq!((mode(&file), mode(&state)), (0o600, 0o700));
        let pem = fs::read(&file).unwrap();
        assert!(held.create().is_err());
        assert_eq!(fs::read(&file).unwrap(), pem);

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
    }

    #[test]
    fn an_imported_identity_replaces_the_held_one_and_a_wrong_password_changes_nothing() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("state/supervision.pem");
        let elsewhere = Supervision::open(&home.path().join("elsewhere/supervision.pem"));
        elsewhere.create().unwrap();
        let password = SecretString::from("correct horse");
        let archive = elsewhere.export(&password).unwrap();
        let held = Supervision::open(&file);
        held.create().unwrap();
        assert_ne!(held.state(), elsewhere.state());
        held.import(&archive, &password).unwrap();
        assert_eq!(held.state(), elsewhere.state());
        assert_eq!(Supervision::open(&file).state(), elsewhere.state());
        assert!(held.import(&archive, &SecretString::from("wrong")).is_err());
        assert_eq!(held.state(), elsewhere.state());
    }

    #[test]
    fn an_empty_password_cannot_export_or_replace_the_identity() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("state/supervision.pem");
        let held = Supervision::open(&file);
        held.create().unwrap();
        let original = held.state();
        let empty = SecretString::from("");
        let archive = Supervisor::generate("Other")
            .unwrap()
            .to_pkcs12("")
            .unwrap();

        assert!(held.export(&empty).is_err());
        assert!(held.import(&archive, &empty).is_err());
        assert_eq!(held.state(), original);
        assert_eq!(Supervision::open(&file).state(), original);
    }

    #[test]
    fn an_unreadable_identity_is_reported_and_never_replaced() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("state/supervision.pem");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "not an identity").unwrap();
        let held = Supervision::open(&file);
        assert!(held.state().problem.is_some());
        assert!(held.supervisor().is_err());
        assert!(held.create().is_err());
        assert_eq!(fs::read(&file).unwrap(), b"not an identity");
    }
}
