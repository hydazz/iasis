//! Resolve what a command names into what the agent acts on.

use anyhow::{Context, Result, bail, ensure};
use iasis_api::{HubView, Image, Port, Selection, State, Target};

/// The selected hub, or the only one connected.
pub fn hub<'a>(state: &'a State, named: Option<&str>) -> Result<&'a HubView> {
    ensure!(!state.hubs.is_empty(), "No Iasis hubs are connected");
    let Some(named) = named else {
        return match state.hubs.as_slice() {
            [hub] => Ok(hub),
            hubs => bail!(
                "Several hubs are connected. Choose one by name or serial:\n{}",
                choices(hubs)
            ),
        };
    };
    if let Some(hub) = state
        .hubs
        .iter()
        .find(|hub| hub.serial.eq_ignore_ascii_case(named))
    {
        return Ok(hub);
    }
    let matches: Vec<_> = state
        .hubs
        .iter()
        .filter(|hub| !hub.name.is_empty() && hub.name.to_lowercase() == named.to_lowercase())
        .collect();
    match matches.as_slice() {
        [hub] => Ok(hub),
        [] => bail!(
            "No connected hub is named {named:?}. Connected hubs:\n{}",
            choices(&state.hubs)
        ),
        _ => bail!(
            "Several hubs are named {named:?}. Choose one by its serial:\n{}",
            choices(matches.into_iter())
        ),
    }
}

/// A hub in the boot ROM has no live session or name. The agent checks the chip ID and
/// management port before writing, even when the hub isn't in the current list.
pub fn update(state: &State, named: Option<&str>) -> Result<(String, Option<u32>)> {
    if let Some(serial) = named.and_then(|name| iasis::parse_serial(name).ok()) {
        let serial = format!("{serial:016x}");
        let session = state
            .hubs
            .iter()
            .find(|hub| hub.serial == serial)
            .and_then(|hub| hub.session);
        return Ok((serial, session));
    }
    let hub = hub(state, named)?;
    Ok((hub.serial.clone(), hub.session))
}

/// Prefer a readable target in commands people can paste. Fall back to the serial if the
/// name isn't unique or can't be quoted the same way in common shells.
pub fn argument(view: &HubView) -> String {
    let name = &view.name;
    // The agent disambiguates titles before a command filters the list of hubs.
    if name == &view.title
        && !name.is_empty()
        && iasis::parse_serial(name).is_err()
        && !name.starts_with('-')
        && name
            .chars()
            .all(|ch| ch.is_alphanumeric() || " ._-".contains(ch))
    {
        if name.contains(' ') {
            format!("\"{name}\"")
        } else {
            name.clone()
        }
    } else {
        view.serial.clone()
    }
}

fn choices<'a>(hubs: impl IntoIterator<Item = &'a HubView>) -> String {
    hubs.into_iter()
        .map(|hub| format!("  {}  {}", hub.serial, hub.title))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Bind each port to the attachment and device the agent last reported there, so the agent
/// can refuse the request if either changes.
pub fn selection(hub: &HubView, ports: &[Port]) -> Result<Selection> {
    let session = hub
        .session
        .with_context(|| format!("The agent isn't connected to {}", hub.title))?;
    let mut targets: Vec<Target> = Vec::new();
    for &port in ports {
        ensure!(
            !targets.iter().any(|target| target.port == port),
            "Port {} is selected twice",
            port.number()
        );
        let row = hub
            .ports
            .get(port.index())
            .with_context(|| format!("{} has no port {}", hub.title, port.number()))?;
        targets.push(Target {
            port,
            generation: row.generation,
            ecid: row
                .ecid
                .as_deref()
                .and_then(|ecid| u64::from_str_radix(ecid, 16).ok()),
        });
    }
    Ok(Selection {
        hub: hub.serial.clone(),
        session,
        targets,
    })
}

/// The image whose ID is `id` or starts with it.
pub fn image<'a>(images: &'a [Image], id: &str) -> Result<&'a Image> {
    if let Some(image) = images.iter().find(|image| image.id == id) {
        return Ok(image);
    }
    let matches: Vec<_> = images
        .iter()
        .filter(|image| image.id.starts_with(id))
        .collect();
    match matches.as_slice() {
        [image] => Ok(image),
        [] => bail!("No stored image has the ID {id:?}. Run `iasis images` to list them."),
        _ => bail!("Several images start with {id:?}. Give more of the ID."),
    }
}

/// The shortest start of each ID, from 12 characters, that no other ID shares.
pub fn short_ids(images: &[Image]) -> Vec<String> {
    images
        .iter()
        .map(|image| {
            let id = &image.id;
            let unique = |length: usize| {
                let prefix = &id[..length];
                images
                    .iter()
                    .filter(|other| other.id.starts_with(prefix))
                    .count()
                    == 1
            };
            let length = (12.min(id.len())..id.len())
                .filter(|length| id.is_char_boundary(*length))
                .find(|length| unique(*length))
                .unwrap_or(id.len());
            id[..length].to_owned()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> State {
        let hub = |serial: &str, name: &str| HubView {
            name: name.into(),
            title: name.into(),
            ..HubView::unreadable(serial.into(), String::new())
        };
        State {
            hubs: vec![
                hub("80000000a515000f", "Bench"),
                hub("a0000000a5150010", "bench"),
                hub("b0000000a5150011", "Cart"),
            ],
            ..State::default()
        }
    }

    #[test]
    fn a_hub_is_named_by_serial_or_unique_name() {
        let state = state();
        assert_eq!(
            hub(&state, Some("cart")).unwrap().serial,
            "b0000000a5150011"
        );
        assert_eq!(
            hub(&state, Some("A0000000A5150010")).unwrap().serial,
            "a0000000a5150010"
        );
        let shared = hub(&state, Some("Bench")).unwrap_err().to_string();
        assert!(shared.contains("Several hubs are named"), "{shared}");
        assert!(shared.contains("80000000a515000f") && shared.contains("a0000000a5150010"));
        let several = hub(&state, None).unwrap_err().to_string();
        assert!(
            several.contains("Choose one by name or serial"),
            "{several}"
        );
        assert!(hub(&State::default(), None).is_err());
    }

    #[test]
    fn only_updates_can_target_a_boot_rom_by_serial() {
        let serial = "a0000000a5150010";
        let empty = State::default();
        assert_eq!(
            update(&empty, Some("A0000000A5150010")).unwrap(),
            (serial.into(), None)
        );
        assert!(hub(&empty, Some(serial)).is_err());
        assert!(update(&empty, None).is_err());
        assert!(update(&empty, Some("Bench")).is_err());
        assert!(update(&empty, Some("a0000000a515001g")).is_err());
        assert!(update(&empty, Some("+0000000a5150010")).is_err());

        let mut state = state();
        state.hubs[1].session = Some(42);
        assert_eq!(
            update(&state, Some(serial)).unwrap(),
            (serial.into(), Some(42))
        );
        assert!(update(&state, Some("Bench")).is_err());
        state.hubs.remove(1);
        state.hubs[0].name = serial.into();
        assert_eq!(update(&state, Some(serial)).unwrap(), (serial.into(), None));
        assert_eq!(
            update(&state, Some("cart")).unwrap().0,
            state.hubs[1].serial
        );
    }

    #[test]
    fn a_suggested_command_can_target_a_hub_even_in_a_filtered_view() {
        let mut view = state().hubs.remove(0);
        for (name, title) in [
            ("Bench", "Bench · 000f"),
            ("", "Iasis"),
            ("a0000000a5150010", "a0000000a5150010"),
            ("$HOME", "$HOME"),
        ] {
            view.name = name.into();
            view.title = title.into();
            assert_eq!(argument(&view), view.serial);
        }
        view.name = "Screenless Hub".into();
        view.title.clone_from(&view.name);
        assert_eq!(argument(&view), r#""Screenless Hub""#);
    }

    #[test]
    fn short_ids_grow_until_they_are_unique() {
        let image = |id: &str| Image {
            id: id.into(),
            os: String::new(),
            version: String::new(),
            build: String::new(),
            bytes: 0,
            summary: None,
            models: Vec::new(),
            ready: true,
            error: None,
            path: None,
            in_use: false,
        };
        let images = [
            image("UniversalMac_27.2.1_26B131_Restore.ipsw"),
            image("UniversalMac_27.1_26A100_Restore.ipsw"),
            image("3f2a9c005be1.ipsw"),
        ];
        assert_eq!(
            short_ids(&images),
            ["UniversalMac_27.2", "UniversalMac_27.1", "3f2a9c005be1"]
        );
        assert_eq!(
            super::image(&images, "UniversalMac_27.1").unwrap().id,
            images[1].id
        );
        assert!(super::image(&images, "Universal").is_err());
    }
}
