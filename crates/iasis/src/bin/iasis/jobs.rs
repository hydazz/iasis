//! Jobs: the list, one job's details, and following jobs until they finish.

use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use iasis::{agent::Client, home::Home};
use iasis_api::{JobRecord, Outcome, PortStatus, PortView, Reply, Request, State, StepState};
use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};

use crate::{
    cli,
    output::{self, Details, Grid, Screen, Watch},
    status, words,
};

/// Returns whether every followed job succeeded. Inspecting jobs always succeeds.
pub fn run(client: &mut Client, args: cli::Jobs) -> Result<bool> {
    for (index, id) in args.ids.iter().enumerate() {
        ensure!(
            !args.ids[..index].contains(id),
            "Job {id} is selected twice"
        );
    }
    if args.watch && !args.json && !args.ids.is_empty() {
        return follow(client, &args.ids);
    }
    if args.watch {
        let mut watch = Watch::new(args.json);
        watch.start()?;
        let mut next = watch_jobs(client, &args.ids);
        loop {
            let state = next()?;
            if args.json && !args.ids.is_empty() {
                let jobs = selected(&state, &args.ids)?;
                output::json_line(&jobs)?;
                if jobs.iter().all(|job| job.outcome.is_some()) {
                    return Ok(jobs
                        .iter()
                        .all(|job| job.outcome == Some(Outcome::Succeeded)));
                }
            } else {
                watch.show(
                    &state.jobs,
                    |_| list(&state, &Screen::current()),
                    |_| rows(&state),
                )?;
            }
        }
    }
    let state = client.state()?;
    if args.ids.is_empty() {
        if args.json {
            output::json(&state.jobs)?;
        } else {
            print!("{}", list(&state, &Screen::current()));
        }
        return Ok(true);
    }
    let jobs = selected(&state, &args.ids)?;
    if args.json {
        output::json(&jobs)?;
    } else {
        let views: Vec<_> = jobs
            .iter()
            .map(|job| detail(&state, job, &Screen::current()))
            .collect();
        print!("{}", views.join("\n"));
    }
    Ok(true)
}

/// Job IDs survive a restart. Reopen only the watch, never the request that started the jobs.
fn watch_jobs<'a>(
    client: &'a mut Client,
    ids: &'a [u64],
) -> impl FnMut() -> Result<Box<State>> + 'a {
    let mut first = Some(client.ask(&Request::Watch));
    move || {
        let mut reply = first.take().unwrap_or_else(|| client.receive());
        let deadline = Instant::now() + Duration::from_secs(10);
        while let Err(error) = reply {
            if error.is::<serde_json::Error>() {
                return Err(error);
            }
            if Instant::now() >= deadline {
                let jobs = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
                let command = format!("iasis jobs {jobs}");
                bail!(
                    "Lost contact with the Iasis agent. When it's available, check the results with {}.",
                    command.trim_end()
                );
            }
            thread::sleep(Duration::from_millis(250));
            reply = Client::connect(&Home::locate()?).and_then(|new| {
                *client = new;
                client.ask(&Request::Watch)
            });
        }
        match reply? {
            Reply::State(state) => Ok(state),
            Reply::Error(error) => bail!(error),
            _ => bail!("The agent sent no state"),
        }
    }
}

fn selected<'a>(state: &'a State, ids: &[u64]) -> Result<Vec<&'a JobRecord>> {
    ids.iter()
        .map(|id| {
            state
                .jobs
                .iter()
                .find(|job| job.id == *id)
                .ok_or_else(|| anyhow::anyhow!("Job {id} isn't in the agent's recent jobs."))
        })
        .collect()
}

/// The port a job ran on, named by its hub's title while the hub is connected.
pub fn place(state: &State, job: &JobRecord) -> String {
    let hub = state.hubs.iter().find(|hub| hub.serial == job.hub);
    let hub = hub.map_or(job.hub.as_str(), |hub| hub.title.as_str());
    format!("{hub} {}", job.port.number())
}

/// What the job is doing, or how it ended.
fn job_status(state: &State, job: &JobRecord, screen: Option<&Screen>) -> String {
    if let Some(outcome) = job.outcome {
        let mut text = words::outcome(job.kind, outcome, Some(&job.run));
        if outcome != Outcome::Succeeded
            && let Some(reason) = words::reason(&job.run)
        {
            text.push_str(&format!(": {reason}"));
        }
        return text;
    }
    // The port knows more while it shows this job, such as a download it waits for.
    if let Some(port) = current_port(state, job)
        && port.status != PortStatus::Idle
    {
        return match screen {
            Some(screen) => status::status(state, port, screen),
            None => status::event(port),
        };
    }
    if let Some(prompt) = job.run.prompt() {
        return words::waiting(prompt).into();
    }
    match job
        .run
        .steps
        .iter()
        .find(|step| matches!(step.state, StepState::Pending | StepState::Active))
    {
        Some(step) => {
            let percent = step.progress.as_ref().map(|progress| progress.percent);
            match screen {
                Some(screen) => {
                    words::working(step.kind, percent, step.estimated_completion_at, screen.now)
                }
                None => words::progress_event(step.kind, percent),
            }
        }
        None => "Starting".into(),
    }
}

pub fn list(state: &State, screen: &Screen) -> String {
    if state.jobs.is_empty() {
        return "No recent jobs.\n".into();
    }
    let mut grid =
        Grid::new(["JOB", "STARTED", "PORT", "DEVICE", "OPERATION", "STATUS"]).flexible(3);
    for job in &state.jobs {
        grid.row([
            job.id.to_string(),
            screen.time(job.started_at),
            place(state, job),
            job.device.clone().unwrap_or_default(),
            words::job_kind(job.kind).into(),
            job_status(state, job, Some(screen)),
        ]);
    }
    grid.render(0, &grid.widths(), screen.width)
}

fn rows(state: &State) -> Vec<(String, String)> {
    state
        .jobs
        .iter()
        .map(|job| {
            let line = format!(
                "Job {}  {}  {}  {}",
                job.id,
                place(state, job),
                job.device.as_deref().unwrap_or("Unknown device"),
                job_status(state, job, None)
            );
            (job.id.to_string(), line)
        })
        .collect()
}

pub fn detail(state: &State, job: &JobRecord, screen: &Screen) -> String {
    let title = format!("Job {}  {}", job.id, words::job_kind(job.kind));
    let mut details = Details::default();
    details.add_some("Device", job.device.as_deref());
    // Each step below already carries its reason.
    let summary = match job.outcome {
        Some(outcome) => words::outcome(job.kind, outcome, Some(&job.run)),
        None => job_status(state, job, Some(screen)),
    };
    details.add("Status", summary);
    if job.run.no_changes() {
        details.add("Setup", "No changes were needed.");
    }
    let hub = state.hubs.iter().find(|hub| hub.serial == job.hub);
    let hub = hub.map_or(job.hub.as_str(), |hub| hub.title.as_str());
    details.add("Port", format!("{hub} · Port {}", job.port.number()));
    details.add_some("Serial", job.serial.clone());
    details.add_some("ECID", job.run.ecid.clone());
    details.add("Started", screen.time(job.started_at));
    details.add_some("Finished", job.finished_at.map(|at| screen.time(at)));
    let mut steps = Details::default();
    for step in &job.run.steps {
        for (i, line) in words::step(step, screen.now).into_iter().enumerate() {
            steps.add(
                if i == 0 {
                    words::step_title(step.kind)
                } else {
                    ""
                },
                line,
            );
        }
    }
    format!("{title}\n{}  Steps\n{}", details.render(2), steps.render(4))
}

/// Follow jobs until they finish. A terminal shows a bar for each job. Otherwise each job
/// gets a timestamped line when it moves on. Stopping early leaves the jobs running.
pub fn follow(client: &mut Client, ids: &[u64]) -> Result<bool> {
    let numbers = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
    let bars = MultiProgress::with_draw_target(ProgressDrawTarget::stderr());
    let interactive = io::stderr().is_terminal();
    {
        let bars = bars.clone();
        let numbers = numbers.clone();
        // Clearing the bars leaves the terminal tidy for the hint.
        ctrlc::set_handler(move || {
            let _ = bars.clear();
            eprintln!("Stopped following. The jobs continue: iasis jobs {numbers} --watch");
            std::process::exit(130);
        })?;
    }
    let style = ProgressStyle::with_template("{prefix}  {bar:24}  {msg}")
        .expect("a valid template")
        .progress_chars("━╸─");
    let plain = ProgressStyle::with_template("{prefix}  {msg}").expect("a valid template");
    let mut shown: BTreeMap<u64, (ProgressBar, String)> = BTreeMap::new();
    let mut next = watch_jobs(client, ids);
    loop {
        let state = next()?;
        let screen = Screen::current();
        let jobs = selected(&state, ids)?;
        for &job in &jobs {
            if shown.get(&job.id).is_some_and(|(bar, _)| bar.is_finished()) {
                continue;
            }
            let (bar, last) = shown.entry(job.id).or_insert_with(|| {
                let bar = bars.add(ProgressBar::new(100).with_style(style.clone()));
                bar.set_prefix(format!(
                    "{}  {}",
                    place(&state, job),
                    job.device.as_deref().unwrap_or("Unknown device")
                ));
                bar.enable_steady_tick(Duration::from_millis(250));
                (bar, String::new())
            });
            if interactive {
                if let Some(PortStatus::Working {
                    percent: Some(percent),
                    ..
                }) = current_port(&state, job).map(|port| port.status)
                {
                    bar.set_style(style.clone());
                    bar.set_position(percent.into());
                } else {
                    bar.set_style(plain.clone());
                }
                bar.set_message(job_status(&state, job, Some(&screen)));
            } else {
                let brief = job_status(&state, job, None);
                if *last != brief {
                    eprintln!(
                        "{}  Job {}  {}  {brief}",
                        chrono::Local::now().format("%H:%M:%S"),
                        job.id,
                        place(&state, job)
                    );
                    last.clone_from(&brief);
                }
            }
            if job.outcome.is_some() {
                bar.finish();
            }
        }
        // A watch is a one-way stream. The final frame already has everything we need.
        if jobs.iter().all(|job| job.outcome.is_some()) {
            bars.clear()?;
            return Ok(summarize(&state, jobs));
        }
    }
}

fn current_port<'a>(state: &'a State, job: &JobRecord) -> Option<&'a PortView> {
    let hub = state.hubs.iter().find(|hub| hub.serial == job.hub)?;
    let port = hub.ports.get(job.port.index())?;
    (port.job == Some(job.id)).then_some(port)
}

/// Print each job's result and a summary. Returns whether they all succeeded.
fn summarize<'a>(state: &State, jobs: impl IntoIterator<Item = &'a JobRecord>) -> bool {
    let screen = Screen::current();
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    let mut attention = Vec::new();
    for job in jobs {
        let line = format!(
            "{}  Job {}  {}",
            place(state, job),
            job.id,
            job_status(state, job, Some(&screen))
        );
        println!("{line}");
        if job.run.no_changes() {
            println!("  No changes were needed.");
        }
        let outcome = job.outcome.unwrap_or(Outcome::Unconfirmed);
        *counts
            .entry(match outcome {
                Outcome::Succeeded => "succeeded",
                Outcome::Partial => "partly completed",
                Outcome::Failed => "failed",
                Outcome::Unconfirmed => "unconfirmed",
            })
            .or_default() += 1;
        if outcome != Outcome::Succeeded {
            attention.push(job.id.to_string());
        }
    }
    let total: usize = counts.values().sum();
    if total > 1 || !attention.is_empty() {
        let counts: Vec<_> = counts
            .iter()
            .map(|(word, count)| format!("{count} {word}"))
            .collect();
        let mut summary = counts.join(", ");
        if !attention.is_empty() {
            summary.push_str(&format!(". Details: iasis jobs {}", attention.join(",")));
        }
        println!("{summary}");
    }
    attention.is_empty()
}
