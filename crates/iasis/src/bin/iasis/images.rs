//! Stored restore images, downloads and Apple's signed releases.

use std::{fs::File, path::Path};

use anyhow::{Context, Result, bail};
use iasis::{
    agent::Client,
    text::{Details, words},
};
use iasis_api::{Image, Images, Release, Reply, Request};

use crate::{
    cli::{self, ImagesCommand},
    output::{self, Feed, Grid, Screen, Watch},
    progress, target,
};

fn check_store(images: &Images) -> Result<()> {
    if let Some(error) = &images.error {
        bail!("{error}");
    }
    Ok(())
}

fn available(client: &mut Client) -> Result<Images> {
    let images = client.state()?.images;
    check_store(&images)?;
    Ok(images)
}

pub fn run(client: &mut Client, command: Option<ImagesCommand>, list: cli::View) -> Result<()> {
    match command.unwrap_or(ImagesCommand::List(list)) {
        ImagesCommand::List(view) if view.watch => {
            let mut watch = Watch::new(view.json.json);
            watch.start()?;
            let mut feed = Feed::new(false);
            loop {
                let images = feed.next(client)?.images;
                if !view.json.json {
                    check_store(&images)?;
                }
                watch.show(
                    &images,
                    |images| self::list(images, &Screen::current()),
                    events,
                )?;
            }
        }
        ImagesCommand::List(view) => {
            if view.json.json {
                return output::json(&client.state()?.images);
            }
            print!("{}", self::list(&available(client)?, &Screen::current()));
        }
        ImagesCommand::Show { id, json } => {
            let images = available(client)?;
            let image = target::image(&images.images, &id)?;
            if json.json {
                return output::json(image);
            }
            print!("{}", show(&images, image, &Screen::current()));
        }
        ImagesCommand::Releases { model, json } => {
            let releases = match client.ask(&Request::Releases { model })? {
                Reply::Releases(releases) => releases,
                Reply::Error(error) => bail!(error),
                _ => bail!("The agent sent no releases."),
            };
            if json.json {
                return output::json(&releases);
            }
            let images = available(client)?;
            print!("{}", releases_view(&releases, &images, &Screen::current()));
        }
        ImagesCommand::Download { model, build } => {
            client.request(&Request::Download {
                model: model.clone(),
                build,
            })?;
            println!("Downloading for {model}. Run `iasis images` to see its progress.");
        }
        ImagesCommand::Import { file } => import(client, &file)?,
        ImagesCommand::Cancel { id } => {
            let image = image_id(client, &id)?;
            client.request(&Request::CancelDownload { image })?;
            println!("{id}: download cancelled");
        }
        ImagesCommand::Retry { id } => {
            let image = image_id(client, &id)?;
            client.request(&Request::RetryDownload { image })?;
            println!("{id}: download queued");
        }
        ImagesCommand::Remove { id } => {
            let image = image_id(client, &id)?;
            client.request(&Request::Remove { image })?;
            println!("{id}: removed");
        }
    }
    Ok(())
}

fn image_id(client: &mut Client, id: &str) -> Result<String> {
    Ok(target::image(&available(client)?.images, id)?.id.clone())
}

fn state(images: &Images, image: &Image) -> String {
    if let Some(fetch) = images.fetch.as_ref().filter(|fetch| fetch.id == image.id) {
        return format!("Downloading {}%", fetch.done * 100 / fetch.bytes.max(1));
    }
    match (&image.error, image.ready, image.in_use) {
        (Some(error), ..) => format!("Failed: {error}"),
        (None, true, true) => "In use".into(),
        (None, true, false) => "Ready".into(),
        (None, false, _) => "Waiting to download".into(),
    }
}

/// Each image's status as a pipe shows it, so a download reports as it moves on.
fn events(images: &Images) -> Vec<(String, String)> {
    images
        .images
        .iter()
        .map(|image| {
            let mut status = state(images, image);
            if let Some(fetch) = images.fetch.as_ref().filter(|fetch| fetch.id == image.id) {
                let percent = fetch.done * 100 / fetch.bytes.max(1);
                status = format!("Downloading {}%", percent / 10 * 10);
            }
            (
                image.id.clone(),
                format!("{} {} ({})  {status}", image.os, image.version, image.build),
            )
        })
        .collect()
}

pub fn list(images: &Images, screen: &Screen) -> String {
    if images.images.is_empty() {
        return "No stored images. Restores download what they need.\n".into();
    }
    let mut grid = Grid::new(["ID", "SYSTEM", "SIZE", "DEVICES", "STATUS"]);
    for (image, id) in images.images.iter().zip(target::short_ids(&images.images)) {
        grid.row([
            id,
            format!("{} {} ({})", image.os, image.version, image.build),
            words::size(image.bytes),
            image.summary.clone().unwrap_or_default(),
            state(images, image),
        ]);
    }
    grid.render(0, &grid.widths(), screen.width)
}

pub fn show(images: &Images, image: &Image, screen: &Screen) -> String {
    let mut details = Details::default();
    details.add(
        "System",
        format!("{} {} ({})", image.os, image.version, image.build),
    );
    details.add("Size", words::size(image.bytes));
    details.add("Status", state(images, image));
    if let Some(fetch) = images.fetch.as_ref().filter(|fetch| fetch.id == image.id) {
        details.add(
            "Downloaded",
            format!(
                "{} of {}",
                words::size(fetch.done),
                words::size(fetch.bytes)
            ),
        );
        details.add_some(
            "Remaining",
            fetch
                .estimated_completion_at
                .and_then(|at| words::remaining(at, screen.now)),
        );
    }
    details.add_some("Path", image.path.clone());
    for (index, model) in image.models.iter().enumerate() {
        let name = if model.name == model.identifier {
            model.name.clone()
        } else {
            format!("{} — {}", model.name, model.identifier)
        };
        details.add(if index == 0 { "Devices" } else { "" }, name);
    }
    format!("{}\n{}", image.id, details.render(2))
}

pub fn releases_view(releases: &[Release], images: &Images, screen: &Screen) -> String {
    if releases.is_empty() {
        return "No downloads available.\n".into();
    }
    let mut grid = Grid::new(["SYSTEM", "BUILD", "SIZE", "STORED"]);
    for release in releases {
        let stored = images
            .images
            .iter()
            .find(|image| Some(&image.id) == release.image.as_ref());
        grid.row([
            format!("{} {}", release.os, release.version),
            release.build.clone(),
            words::size(release.bytes),
            stored.map_or_else(String::new, |image| state(images, image)),
        ]);
    }
    grid.render(0, &grid.widths(), screen.width)
}

fn import(client: &mut Client, path: &Path) -> Result<()> {
    let mut file = File::open(path).with_context(|| path.display().to_string())?;
    let bytes = file.metadata()?.len();
    let name = path
        .file_name()
        .and_then(|name| name.to_str())
        .context("The file has no name.")?;
    let transfer = progress::transfer(bytes, format!("Sending {name}"), "Checking the IPSW".into());
    let sent = client.upload(
        &Request::Import {
            name: name.into(),
            bytes,
        },
        &mut transfer.read(&mut file),
    );
    transfer.bar.finish_and_clear();
    sent?;
    println!("{name}: imported");
    Ok(())
}
