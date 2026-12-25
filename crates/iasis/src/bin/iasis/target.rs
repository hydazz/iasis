//! Resolve what a command names into what the agent acts on.

use anyhow::{Context, Result, bail, ensure};
use iasis_api::{HubView, Image, Port, Selection, State, Target};

/// The hubs a read covers: the one named, or every hub.
pub fn hubs<'a>(state: &'a State, named: Option<&str>) -> Result<Vec<&'a HubView>> {
    ensure!(!state.hubs.is_empty(), "No hubs are connected.");
    Ok(match named {
        Some(named) => vec![hub(state, Some(named))?],
        None => state.hubs.iter().collect(),
    })
}

/// The hub a change applies to: the one named, or the only one connected.
pub fn hub<'a>(state: &'a State, named: Option<&str>) -> Result<&'a HubView> {
    ensure!(!state.hubs.is_empty(), "No hubs are connected.");
    let Some(named) = named else {
        return match state.hubs.as_slice() {
            [hub] => Ok(hub),
            hubs => bail!("Several hubs are connected. Name one:\n{}", choices(hubs)),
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
            "Several hubs are named {named:?}. Name one by its serial:\n{}",
            choices(matches.into_iter())
        ),
    }
}

/// The hub to update, with its view while IasisOS runs on it. A hub in the boot ROM has no
/// name and isn't listed. The agent checks the chip ID and management port before writing.
pub fn update<'a>(state: &'a State, named: Option<&str>) -> Result<(String, Option<&'a HubView>)> {
    if let Some(serial) = named.and_then(|name| iasis::parse_serial(name).ok()) {
        let serial = format!("{serial:016X}");
        let running = state.hubs.iter().find(|hub| hub.serial == serial);
        return Ok((serial, running));
    }
    let hub = hub(state, named)?;
    Ok((hub.serial.clone(), Some(hub)))
}

/// Hubs as `hub list` shows them, by title and then serial.
fn choices<'a>(hubs: impl IntoIterator<Item = &'a HubView>) -> String {
    let hubs: Vec<_> = hubs.into_iter().collect();
    let width = hubs
        .iter()
        .map(|hub| hub.title.chars().count())
        .max()
        .unwrap_or(0);
    hubs.iter()
        .map(|hub| format!("  {:width$}  {}", hub.title, hub.serial))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Bind each port to the attachment and device the agent last reported there, so the agent
/// can refuse the request if either changes.
pub fn selection(hub: &HubView, ports: &[Port]) -> Result<Selection> {
    let session = hub
        .session
        .with_context(|| format!("The agent isn't connected to {}.", hub.title))?;
    let mut targets: Vec<Target> = Vec::new();
    for &port in ports {
        let subject = format!("{} port {}", hub.title, port.number());
        ensure!(
            !targets.iter().any(|target| target.port == port),
            "{subject}: selected twice"
        );
        let row = hub
            .ports
            .get(port.index())
            .with_context(|| format!("{subject}: not available"))?;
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

    #[test]
    fn a_read_covers_every_hub_unless_one_is_named() {
        let state = state();
        assert_eq!(hubs(&state, None).unwrap().len(), 3);
        assert_eq!(hubs(&state, Some("Cart")).unwrap()[0].title, "Cart");
        assert!(hubs(&State::default(), None).is_err());
    }

    fn state() -> State {
        let hub = |serial: &str, name: &str| HubView {
            name: name.into(),
            title: name.into(),
            ..HubView::unreadable(serial.into(), String::new())
        };
        State {
            hubs: vec![
                hub("80000000A515000F", "Bench"),
                hub("A0000000A5150010", "bench"),
                hub("B0000000A5150011", "Cart"),
            ],
            ..State::default()
        }
    }

    #[test]
    fn a_hub_is_named_by_serial_or_unique_name() {
        let state = state();
        assert_eq!(
            hub(&state, Some("cart")).unwrap().serial,
            "B0000000A5150011"
        );
        assert_eq!(
            hub(&state, Some("a0000000a5150010")).unwrap().serial,
            "A0000000A5150010"
        );
        let shared = hub(&state, Some("Bench")).unwrap_err().to_string();
        assert!(shared.contains("Several hubs are named"), "{shared}");
        assert!(shared.contains("Bench  80000000A515000F") && shared.contains("A0000000A5150010"));
        let several = hub(&state, None).unwrap_err().to_string();
        assert!(
            several.contains("Several hubs are connected. Name one"),
            "{several}"
        );
        assert!(hub(&State::default(), None).is_err());
    }

    #[test]
    fn only_updates_can_target_a_boot_rom_by_serial() {
        let serial = "A0000000A5150010";
        let empty = State::default();
        let found = |state: &State, named| {
            let (serial, running) = update(state, Some(named)).unwrap();
            (serial, running.map(|hub| hub.session))
        };
        assert_eq!(found(&empty, "a0000000a5150010"), (serial.into(), None));
        assert!(hub(&empty, Some(serial)).is_err());
        assert!(update(&empty, None).is_err());
        assert!(update(&empty, Some("Bench")).is_err());
        assert!(update(&empty, Some("a0000000a515001g")).is_err());
        assert!(update(&empty, Some("+0000000a5150010")).is_err());

        let mut state = state();
        state.hubs[1].session = Some(42);
        assert_eq!(found(&state, serial), (serial.into(), Some(Some(42))));
        assert!(update(&state, Some("Bench")).is_err());
        state.hubs.remove(1);
        state.hubs[0].name = serial.into();
        assert_eq!(found(&state, serial), (serial.into(), None));
        assert_eq!(
            update(&state, Some("cart")).unwrap().0,
            state.hubs[1].serial
        );
    }

    #[test]
    fn an_image_id_must_be_unambiguous() {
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
            super::image(&images, "UniversalMac_27.1").unwrap().id,
            images[1].id
        );
        assert!(super::image(&images, "Universal").is_err());
    }
}
