use std::{env, path::PathBuf};

use anyhow::Result;

pub struct Home {
    /// Regenerable downloads and per-restore scratch files.
    pub cache: PathBuf,
    pub state: PathBuf,
    runtime: PathBuf,
}

impl Home {
    /// Use a private instance under `IASIS_HOME` when set.
    pub fn locate() -> Result<Self> {
        if let Some(root) = env::var_os("IASIS_HOME").map(PathBuf::from) {
            return Ok(Self {
                cache: root.join("cache"),
                state: root.clone(),
                runtime: root,
            });
        }
        Self::platform()
    }

    #[cfg(target_os = "linux")]
    fn platform() -> Result<Self> {
        Ok(Self {
            cache: "/var/cache/iasis".into(),
            state: "/var/lib/iasis".into(),
            runtime: "/run/iasis".into(),
        })
    }

    #[cfg(target_os = "macos")]
    fn platform() -> Result<Self> {
        use anyhow::Context;
        let library = env::home_dir()
            .context("no home directory")?
            .join("Library");
        let state = library.join("Application Support/tools.iasis");
        Ok(Self {
            cache: library.join("Caches/tools.iasis"),
            runtime: state.clone(),
            state,
        })
    }

    #[cfg(windows)]
    fn platform() -> Result<Self> {
        use anyhow::Context;
        let root = PathBuf::from(env::var_os("ProgramData").context("no ProgramData folder")?)
            .join("Iasis");
        let cache = root.join("cache");
        Ok(Self {
            runtime: cache.clone(),
            cache,
            state: root.join("state"),
        })
    }

    pub fn supervision(&self) -> PathBuf {
        self.state.join("supervision.pem")
    }

    pub fn socket(&self) -> PathBuf {
        self.runtime.join("agent.sock")
    }

    /// Serves elevated administrators, who may also export or replace the supervision identity.
    #[cfg(windows)]
    pub fn administrators_socket(&self) -> PathBuf {
        self.runtime.join("administrators.sock")
    }

    /// Runtime files for the private Windows usbmuxd.
    #[cfg(windows)]
    pub fn mux(&self) -> PathBuf {
        self.runtime.join("usb")
    }
}
