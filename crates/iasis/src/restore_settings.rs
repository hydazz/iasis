//! Host defaults for restore and setup.

use std::{fs, io, path::PathBuf, sync::Mutex};

use anyhow::{Context, Result, ensure};
use iasis_api::{RestoreOptions, RestoreSettings, SetupChoices, SetupLanguage, SetupOptions};

use crate::{job::AfterErase, post_restore};

pub(crate) struct Settings {
    file: PathBuf,
    current: Mutex<RestoreSettings>,
}

impl Settings {
    pub fn open(file: PathBuf) -> Self {
        let read = match fs::read(&file) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(defaults()),
            Err(error) => Err(error),
        };
        let current = read.unwrap_or_else(|error| {
            log::error!(
                "Using default restore settings: could not read {}: {error}",
                file.display()
            );
            defaults()
        });
        Self {
            file,
            current: Mutex::new(current),
        }
    }

    pub fn get(&self) -> RestoreSettings {
        self.current.lock().unwrap().clone()
    }

    pub fn change(&self, options: &RestoreOptions) -> Result<()> {
        let mut current = self.current.lock().unwrap();
        let changed = apply(&current, options);
        post_restore::validate(&changed.setup)?;
        if changed == *current {
            return Ok(());
        }
        let parent = self.file.parent().context("missing settings directory")?;
        fs::create_dir_all(parent)?;
        let mut tmp = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(&mut tmp, &changed)?;
        tmp.persist(&self.file)?;
        *current = changed;
        Ok(())
    }

    /// Resolve the settings once when the job is accepted.
    pub fn after_erase(&self, options: &RestoreOptions) -> Result<AfterErase> {
        let settings = apply(&self.get(), options);
        ensure!(
            settings.advance_setup || options.setup.is_empty(),
            "The language, region and enrollment choices apply only when setup is advanced after \
             the erase"
        );
        let setup = settings.advance_setup.then_some(settings.setup);
        if let Some(setup) = &setup {
            post_restore::validate(setup)?;
        }
        Ok(AfterErase {
            shutdown_macs: settings.shutdown_macs,
            setup,
        })
    }

    pub fn setup(&self, choices: &SetupChoices) -> Result<SetupOptions> {
        let setup = apply_setup(&self.get().setup, choices);
        post_restore::validate(&setup)?;
        Ok(setup)
    }
}

fn apply(settings: &RestoreSettings, options: &RestoreOptions) -> RestoreSettings {
    RestoreSettings {
        shutdown_macs: options.shutdown_macs.unwrap_or(settings.shutdown_macs),
        advance_setup: options.advance_setup.unwrap_or(settings.advance_setup),
        setup: apply_setup(&settings.setup, &options.setup),
    }
}

fn apply_setup(setup: &SetupOptions, choices: &SetupChoices) -> SetupOptions {
    let region = &setup.region;
    SetupOptions {
        region: SetupLanguage {
            language: choices
                .language
                .clone()
                .unwrap_or_else(|| region.language.clone()),
            locale: choices
                .locale
                .clone()
                .unwrap_or_else(|| region.locale.clone()),
        },
        enroll: choices.enroll.unwrap_or(setup.enroll),
    }
}

fn defaults() -> RestoreSettings {
    RestoreSettings {
        setup: SetupOptions {
            region: host_locales()
                .iter()
                .find_map(|tag| region_of(tag))
                .unwrap_or_default(),
            enroll: false,
        },
        ..RestoreSettings::default()
    }
}

#[cfg(target_os = "macos")]
fn host_locales() -> Vec<String> {
    sys_locale::get_locale().into_iter().collect()
}

/// A system service may start without a locale or with the C locale, so the system's
/// configured language follows the environment's.
#[cfg(target_os = "linux")]
fn host_locales() -> Vec<String> {
    let mut tags: Vec<_> = ["LC_ALL", "LANG"]
        .into_iter()
        .filter_map(|name| std::env::var(name).ok())
        .collect();
    for file in ["/etc/locale.conf", "/etc/default/locale"] {
        if let Ok(text) = fs::read_to_string(file) {
            tags.extend(text.lines().filter_map(|line| {
                Some(
                    line.trim()
                        .strip_prefix("LANG=")?
                        .trim_matches('"')
                        .to_owned(),
                )
            }));
        }
    }
    tags
}

/// The service account's own locale comes from a default profile, so use the system's.
#[cfg(windows)]
fn host_locales() -> Vec<String> {
    use windows_sys::Win32::{
        Globalization::GetSystemDefaultLocaleName, System::SystemServices::LOCALE_NAME_MAX_LENGTH,
    };
    let mut name = [0u16; LOCALE_NAME_MAX_LENGTH as usize];
    // SAFETY: the buffer holds `LOCALE_NAME_MAX_LENGTH` characters, as the call is told.
    let length = unsafe { GetSystemDefaultLocaleName(name.as_mut_ptr(), name.len() as i32) };
    // The length includes the terminating null.
    (length > 1)
        .then(|| String::from_utf16_lossy(&name[..length as usize - 1]))
        .into_iter()
        .collect()
}

/// The language and regional format a locale names, such as `en-AU`, `en_AU.UTF-8` or
/// `zh-Hans-CN`. `None` for one without a region, such as `C`, `POSIX` or `en`.
fn region_of(tag: &str) -> Option<SetupLanguage> {
    let name = tag.split(['.', '@']).next()?;
    let subtags: Vec<_> = name.split(['-', '_']).collect();
    let (region, rest) = subtags.split_last()?;
    let language = rest.first()?;
    let is_language =
        (2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_lowercase());
    let is_region = (region.len() == 2 && region.bytes().all(|b| b.is_ascii_uppercase()))
        || (region.len() == 3 && region.bytes().all(|b| b.is_ascii_digit()));
    (is_language && is_region).then(|| SetupLanguage {
        language: subtags.join("-"),
        locale: format!("{language}_{region}"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choices(language: &str) -> SetupChoices {
        SetupChoices {
            language: Some(language.into()),
            ..SetupChoices::default()
        }
    }

    #[test]
    fn locales_without_a_region_give_no_default() {
        let region = |tag| region_of(tag).map(|r| (r.language, r.locale));
        let named = |language: &str, locale: &str| Some((language.into(), locale.into()));
        assert_eq!(region("en_AU.UTF-8"), named("en-AU", "en_AU"));
        assert_eq!(region("en-AU"), named("en-AU", "en_AU"));
        assert_eq!(region("de_CH@euro"), named("de-CH", "de_CH"));
        assert_eq!(region("zh-Hans-CN"), named("zh-Hans-CN", "zh_CN"));
        assert_eq!(region("es-419"), named("es-419", "es_419"));
        for tag in ["C", "C.UTF-8", "POSIX", "en", "", "en_au"] {
            assert_eq!(region(tag), None, "{tag}");
        }
        assert_eq!(SetupLanguage::default().locale, "en_US");
    }

    #[test]
    fn changes_keep_unnamed_settings_and_survive_a_restart() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("restore-settings.json");
        let settings = Settings::open(file.clone());
        let first = settings.get();
        settings
            .change(&RestoreOptions {
                shutdown_macs: Some(true),
                setup: choices("fr-CA"),
                ..RestoreOptions::default()
            })
            .unwrap();
        let changed = Settings::open(file).get();
        assert!(changed.shutdown_macs && !changed.advance_setup);
        assert_eq!(changed.setup.region.language, "fr-CA");
        assert_eq!(changed.setup.region.locale, first.setup.region.locale);
        assert!(
            settings
                .change(&RestoreOptions {
                    setup: choices("C"),
                    ..RestoreOptions::default()
                })
                .is_err()
        );
        assert_eq!(settings.get(), changed);
    }

    #[test]
    fn overrides_apply_to_one_request() {
        let dir = tempfile::tempdir().unwrap();
        let settings = Settings::open(dir.path().join("restore-settings.json"));
        let before = settings.get();
        let erase_only = settings.after_erase(&RestoreOptions::default()).unwrap();
        assert!(!erase_only.shutdown_macs && erase_only.setup.is_none());
        // Setup choices don't turn on setup after the erase.
        let language = RestoreOptions {
            setup: choices("fr-CA"),
            ..RestoreOptions::default()
        };
        assert!(settings.after_erase(&language).is_err());
        let after = settings
            .after_erase(&RestoreOptions {
                advance_setup: Some(true),
                ..language
            })
            .unwrap();
        assert_eq!(after.setup.unwrap().region.language, "fr-CA");
        let setup = settings
            .setup(&SetupChoices {
                enroll: Some(true),
                ..SetupChoices::default()
            })
            .unwrap();
        assert!(setup.enroll);
        assert_eq!(settings.get(), before);
    }
}
