//! Jobs: the list, one job's details, and following jobs until they finish.

use std::{
    collections::BTreeMap,
    io::{self, IsTerminal},
    thread,
    time::{Duration, Instant},
};

use anyhow::{Result, bail, ensure};
use iasis::{
    agent::Client,
    home::Home,
    text::{self, Details, words},
};
use iasis_api::{
    EraseVerdict, JobKind, JobRecord, OperationState, OperationStep, PortStatus, PortView, Reply,
    Request, State, StepKind, StepState,
};
use indicatif::{MultiProgress, ProgressBar, ProgressDrawTarget, ProgressStyle};

use crate::{
    cli::{self, JobsCommand},
    output::{self, Feed, Grid, Screen, Watch},
};

/// Returns whether every followed job succeeded. Listing and showing jobs always succeed.
pub fn run(client: &mut Client, command: Option<JobsCommand>, list: cli::View) -> Result<bool> {
    match command.unwrap_or(JobsCommand::List(list)) {
        JobsCommand::List(view) => {
            if !view.watch {
                let state = client.state()?;
                if view.json.json {
                    return output::json(&state.jobs).map(|()| true);
                }
                print!("{}", self::list(&state, &Screen::current()));
                return Ok(true);
            }
            let mut watch = Watch::new(view.json.json);
            watch.start()?;
            let mut feed = Feed::new(false);
            loop {
                let state = feed.next(client)?;
                watch.show(
                    &state.jobs,
                    |_| self::list(&state, &Screen::current()),
                    |_| events(&state),
                )?;
            }
        }
        JobsCommand::Cancel { id } => {
            client.request(&Request::CancelJob { id })?;
            println!("Cancelled job {id} before installation. The device may be in recovery.");
            Ok(true)
        }
        JobsCommand::Show { ids, json } => {
            let ids = unique(&ids.ids)?;
            let state = client.state()?;
            let jobs = selected(&state, ids)?;
            if json.json {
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
        JobsCommand::Follow { ids, json } => {
            let ids = unique(&ids.ids)?;
            if json {
                return follow_json(client, ids);
            }
            follow(client, ids)
        }
    }
}

fn unique(ids: &[u64]) -> Result<&[u64]> {
    for (index, id) in ids.iter().enumerate() {
        ensure!(!ids[..index].contains(id), "Job {id}: selected twice");
    }
    Ok(ids)
}

/// One line of JSON for each update, until every job finishes.
fn follow_json(client: &mut Client, ids: &[u64]) -> Result<bool> {
    let mut next = watch_jobs(client, ids);
    loop {
        let state = next()?;
        let jobs = selected(&state, ids)?;
        output::json_line(&jobs)?;
        if jobs.iter().all(|job| job.run.finished()) {
            return Ok(jobs.iter().all(|job| job.succeeded()));
        }
    }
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
                bail!(
                    "Lost contact with the Iasis agent. When it's available, run `iasis jobs show {}`.",
                    numbers(ids)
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
            _ => bail!("The agent sent no state."),
        }
    }
}

fn numbers(ids: &[u64]) -> String {
    ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",")
}

fn selected<'a>(state: &'a State, ids: &[u64]) -> Result<Vec<&'a JobRecord>> {
    ids.iter()
        .map(|id| {
            state
                .jobs
                .iter()
                .find(|job| job.id == *id)
                .ok_or_else(|| anyhow::anyhow!("Job {id}: not among the agent's recent jobs"))
        })
        .collect()
}

/// The hub a job ran on, by its title while the hub is connected.
fn hub<'a>(state: &'a State, job: &'a JobRecord) -> &'a str {
    let hub = state.hubs.iter().find(|hub| hub.serial == job.hub);
    hub.map_or(job.hub.as_str(), |hub| hub.title.as_str())
}

/// The port a job ran on, as a sentence names it.
pub fn place(state: &State, job: &JobRecord) -> String {
    format!("{} port {}", hub(state, job), job.port.number())
}

/// What the job is doing, or how it ended.
fn job_status(state: &State, job: &JobRecord, screen: Option<&Screen>) -> String {
    if job.run.finished() {
        return job
            .operations
            .iter()
            .map(|op| words::with_detail(words::headline(op), op))
            .collect::<Vec<_>>()
            .join("  ");
    }
    // The port knows more while it shows this job, such as a download it waits for.
    if let Some(port) = current_port(state, job)
        && port.status != PortStatus::Idle
    {
        return match screen {
            Some(screen) => text::status(screen.context(state), port),
            None => crate::status::event(port),
        };
    }
    match job
        .run
        .steps
        .iter()
        .find(|step| matches!(step.state, StepState::Pending | StepState::Active))
    {
        Some(step) if step.restarting() => "Restarting".into(),
        Some(step) => {
            let percent = step.progress.as_ref().map(|progress| progress.percent);
            match screen {
                Some(screen) => words::working(
                    step.kind.operation(),
                    percent,
                    step.estimated_completion_at,
                    screen.now,
                ),
                None => words::progress_event(step.kind.operation(), percent),
            }
        }
        None => "Starting".into(),
    }
}

pub fn list(state: &State, screen: &Screen) -> String {
    if state.jobs.is_empty() {
        return "No recent jobs.\n".into();
    }
    let mut grid = Grid::new(["JOB", "STARTED", "PORT", "DEVICE", "OPERATION", "STATUS"])
        .flexible([3])
        .wrap_last();
    for job in &state.jobs {
        // The column names the port, so the cell needs only the hub and number.
        let mut identity = [
            job.id.to_string(),
            screen.time(job.started_at),
            format!("{} {}", hub(state, job), job.port.number()),
            job.device.clone().unwrap_or_default(),
        ];
        for op in &job.operations {
            let mut status = op.status.clone();
            if op.state == OperationState::Running {
                if let Some(port) = current_port(state, job)
                    && port.status == PortStatus::WaitingForImage
                {
                    status = text::status(screen.context(state), port);
                } else if let Some(left) = job
                    .run
                    .active_restore()
                    .and_then(|s| s.estimated_completion_at)
                    .and_then(|t| words::remaining(t, screen.now))
                {
                    status.push_str(&format!(" — {left}"));
                }
            } else if job.run.finished() {
                status = words::with_detail(status, op);
            }
            grid.row(
                std::mem::take(&mut identity)
                    .into_iter()
                    .chain([words::job_kind(op.kind).into(), status]),
            );
        }
    }
    grid.render(0, &grid.widths(), screen.width)
}

fn events(state: &State) -> Vec<(String, String)> {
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
    let title = format!("Job {}", job.id);
    let mut details = Details::default();
    details.add_some("Device", job.device.clone());
    if job.can_cancel {
        details.add("Cancel", format!("iasis jobs cancel {}", job.id));
    }
    for op in &job.operations {
        details.add(words::job_kind(op.kind), op.status.clone());
    }
    if !job.run.finished()
        && let Some(port) = current_port(state, job)
        && !matches!(
            port.status,
            PortStatus::Working { .. } | PortStatus::Idle | PortStatus::Restarting
        )
    {
        details.add("Status", text::status(screen.context(state), port));
    }
    details.add("Port", place(state, job));
    details.add_some("Serial", job.serial.clone());
    details.add_some("ECID", job.run.ecid.as_deref().map(words::ecid));
    details.add("Started", screen.time(job.started_at));
    details.add_some("Finished", job.finished_at.map(|at| screen.time(at)));
    let mut steps = Details::default();
    for step in &job.run.steps {
        steps.add_all(step_title(step.kind), self::step(step, screen.now));
    }
    format!("{title}\n{}  Steps\n{}", details.render(2), steps.render(4))
}

fn step_title(kind: StepKind) -> &'static str {
    match kind {
        StepKind::Restore => "Restore",
        StepKind::Revive => "Revive",
        StepKind::CheckSetup => "Check setup",
        StepKind::SetRegion => "Set region",
        StepKind::Activate => "Activate",
        StepKind::RequestEnrollment => "Request enrollment",
    }
}

/// A step's state with its details.
fn step(step: &OperationStep, now: chrono::DateTime<chrono::Utc>) -> Vec<String> {
    let erase_failed = matches!(step.erase, Some(EraseVerdict::Failed { .. }));
    let mut parts = vec![match step.state {
        StepState::Pending => "Pending".into(),
        StepState::NotStarted => "Didn't start".into(),
        StepState::Active if step.restarting() => "Restarting".into(),
        StepState::Active => match &step.progress {
            Some(progress) if !progress.name.is_empty() => {
                let mut caption = format!("{} {}%", progress.name, progress.percent);
                if let Some(left) = step
                    .estimated_completion_at
                    .and_then(|at| words::remaining(at, now))
                {
                    caption.push_str(&format!(" — {left}"));
                }
                caption
            }
            _ => words::working(
                step.kind.operation(),
                step.progress.as_ref().map(|progress| progress.percent),
                step.estimated_completion_at,
                now,
            ),
        },
        StepState::Complete if erase_failed => "Installation complete".into(),
        StepState::Complete => "Complete".into(),
        StepState::Failed => "Failed".into(),
        StepState::Unconfirmed => "Unconfirmed".into(),
        StepState::OnDevice => "Incomplete".into(),
        StepState::Skipped => "Skipped".into(),
    }];
    if let Some(message) = step
        .prompt
        .map(|prompt| prompt.instruction(step.kind))
        .or(step.error.as_deref())
    {
        parts.push(message.to_owned());
    }
    if let Some(system) = &step.system {
        parts.push(words::system(system));
    }
    if let Some(language) = &step.language {
        parts.push(format!("{}, {}", language.language, language.locale));
    }
    if let Some(erase) = &step.erase
        && (erase_failed || step.state != StepState::Active)
    {
        parts.push(erase.to_string());
    }
    parts
}

/// Follow jobs until they finish. A terminal shows a bar for each job. Otherwise each job
/// gets a timestamped line when it moves on. Stopping early leaves the jobs running.
pub fn follow(client: &mut Client, ids: &[u64]) -> Result<bool> {
    let numbers = numbers(ids);
    let bars = MultiProgress::with_draw_target(ProgressDrawTarget::stderr());
    let interactive = io::stderr().is_terminal();
    {
        let bars = bars.clone();
        let numbers = numbers.clone();
        // Clearing the bars leaves the terminal tidy for the hint.
        ctrlc::set_handler(move || {
            let _ = bars.clear();
            eprintln!(
                "Stopped following. The jobs continue. Run `iasis jobs follow {numbers}` to follow them again."
            );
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
            if job.run.finished() {
                bar.finish();
            }
        }
        // A watch is a one-way stream. The final frame already has everything we need.
        if jobs.iter().all(|job| job.run.finished()) {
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

/// Count the targets reached by each operation, including skipped setup only when
/// the device was checked and already configured.
fn totals(jobs: &[&JobRecord]) -> String {
    let mut lines = Vec::new();
    for kind in [JobKind::Restore, JobKind::Revive, JobKind::AdvanceSetup] {
        let mut outcomes = Vec::new();
        for (state, label) in [
            (OperationState::Complete, "complete"),
            (OperationState::Failed, "failed"),
            (OperationState::Unconfirmed, "unconfirmed"),
            (OperationState::Intervention, "incomplete"),
        ] {
            let count = jobs
                .iter()
                .flat_map(|job| &job.operations)
                .filter(|op| op.kind == kind && op.state == state)
                .count();
            if count > 0 {
                outcomes.push(format!("{count} {label}"));
            }
        }
        if !outcomes.is_empty() {
            lines.push(format!(
                "{}: {}",
                words::job_kind(kind),
                outcomes.join(", ")
            ));
        }
    }
    lines.join("\n")
}

fn summarize<'a>(state: &State, jobs: impl IntoIterator<Item = &'a JobRecord>) -> bool {
    let jobs: Vec<_> = jobs.into_iter().collect();
    let mut attention = Vec::new();
    for job in &jobs {
        println!(
            "Job {}  {}  {}",
            job.id,
            place(state, job),
            job_status(state, job, None)
        );
        if !job.succeeded() {
            attention.push(job.id.to_string());
        }
    }
    if jobs.len() > 1 {
        println!("{}", totals(&jobs));
    }
    if !attention.is_empty() {
        println!("Run `iasis jobs show {}` for details.", attention.join(","));
    }
    attention.is_empty()
}
