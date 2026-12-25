//! How views reach the terminal: tables, detail blocks, JSON and watching.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{self, IsTerminal, Write},
    thread,
    time::Duration,
};

use anyhow::{Result, bail, ensure};
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use comfy_table::{ColumnConstraint, ContentArrangement, Row, Table, Width, presets::NOTHING};
use console::{Term, style};
use iasis::{agent::Client, text::Context};
use iasis_api::{Hazard, Reply, Request, State};
use serde::Serialize;

/// What a view needs from the world, so tests can fix it.
#[derive(Clone, Copy)]
pub struct Screen {
    pub now: DateTime<Utc>,
    pub local: fn(DateTime<Utc>) -> NaiveDateTime,
    /// Columns available to a table.
    pub width: u16,
}

impl Screen {
    pub fn current() -> Self {
        Self {
            now: Utc::now(),
            local: |at| at.with_timezone(&Local).naive_local(),
            width: Term::stdout()
                .size_checked()
                .map_or(120, |(_, columns)| columns),
        }
    }

    pub fn context<'a>(&self, state: &'a State) -> Context<'a> {
        Context {
            state,
            now: self.now,
        }
    }

    /// A time of day for today, with the date for anything older.
    pub fn time(&self, at: DateTime<Utc>) -> String {
        let (at, now) = ((self.local)(at), (self.local)(self.now));
        if at.date() == now.date() {
            at.format("%H:%M").to_string()
        } else {
            at.format("%-d %b %H:%M").to_string()
        }
    }
}

/// An indented, borderless table. When the terminal is too narrow, the flexible columns give
/// way in turn, then the optional column, then the last. Cells that don't fit end in an
/// ellipsis.
#[derive(Clone)]
pub struct Grid {
    header: Vec<&'static str>,
    rows: Vec<Vec<String>>,
    flexible: Vec<usize>,
    optional: Option<usize>,
    wrap_last: bool,
}

/// The narrowest a flexible column gets before the last column gives way too.
const NARROWEST: usize = 8;
/// The room the last column keeps, by shrinking the flexible column, before it's cut short.
const LAST: usize = 24;
const GAP: usize = 2;

impl Grid {
    pub fn new(header: impl IntoIterator<Item = &'static str>) -> Self {
        Self {
            header: header.into_iter().collect(),
            rows: Vec::new(),
            flexible: Vec::new(),
            optional: None,
            wrap_last: false,
        }
    }

    /// Let these columns, such as a device name, shrink before the others.
    pub fn flexible(mut self, columns: impl IntoIterator<Item = usize>) -> Self {
        self.flexible = columns.into_iter().collect();
        self
    }

    /// Leave this column out rather than cut the last short.
    pub fn optional(mut self, column: Option<usize>) -> Self {
        self.optional = column;
        self
    }

    /// Keep long results readable without wrapping device names or other columns.
    pub fn wrap_last(mut self) -> Self {
        self.wrap_last = true;
        self
    }

    pub fn row(&mut self, cells: impl IntoIterator<Item = String>) {
        self.rows.push(cells.into_iter().collect());
    }

    /// The widest content of each column, for lining up tables that belong together.
    pub fn widths(&self) -> Vec<usize> {
        (0..self.header.len())
            .map(|column| {
                self.rows
                    .iter()
                    .map(|row| console::measure_text_width(&row[column]))
                    .chain([self.header[column].len()])
                    .max()
                    .unwrap_or_default()
            })
            .collect()
    }

    /// Render with `indent` spaces before each line and columns `widths` wide, within `width`
    /// columns. Tables given the same widths line up.
    pub fn render(&self, indent: usize, widths: &[usize], width: u16) -> String {
        let available = usize::from(width).saturating_sub(indent);
        let full = widths;
        let mut widths = widths.to_vec();
        let (&last, before) = widths.split_last().expect("a column");
        let total = before.iter().sum::<usize>() + GAP * before.len() + LAST.min(last);
        let mut over = total.saturating_sub(available);
        for &column in &self.flexible {
            let width = widths[column];
            widths[column] = width.saturating_sub(over).max(NARROWEST.min(width));
            over -= width - widths[column];
        }
        if let Some(column) = self.optional
            && over > 0
        {
            let mut full = full.to_vec();
            full.remove(column);
            return self.without(column).render(indent, &full, width);
        }
        let mut table = Table::new();
        table
            .load_style(NOTHING)
            .set_content_arrangement(ContentArrangement::Dynamic)
            .set_width(available as u16)
            .set_header(self.header.clone());
        for cells in &self.rows {
            if self.wrap_last {
                let mut cells = cells.clone();
                for (cell, width) in cells.iter_mut().zip(&widths[..widths.len() - 1]) {
                    *cell = console::truncate_str(cell, *width, "…").into_owned();
                }
                table.add_row(cells);
            } else {
                let mut row = Row::from(cells.clone());
                row.max_height(1);
                table.add_row(row);
            }
        }
        let last = self.header.len() - 1;
        for (index, column) in table.column_iter_mut().enumerate() {
            if index == last {
                column.set_padding((0, 0));
            } else {
                column.set_padding((0, GAP as u16));
                let width = (widths[index] + GAP) as u16;
                column.set_constraint(ColumnConstraint::Absolute(Width::Fixed(width)));
            }
        }
        let mut text = String::new();
        for line in table.lines() {
            writeln!(text, "{:indent$}{}", "", line.trim_end()).unwrap();
        }
        text
    }
}

impl Grid {
    fn without(&self, column: usize) -> Self {
        let mut grid = self.clone();
        grid.header.remove(column);
        for row in &mut grid.rows {
            row.remove(column);
        }
        grid.flexible.retain(|&flexible| flexible != column);
        for flexible in &mut grid.flexible {
            *flexible -= usize::from(*flexible > column);
        }
        grid.optional = None;
        grid
    }
}

pub fn json(value: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer_pretty(&mut out, value)?;
    writeln!(out)?;
    Ok(())
}

pub fn json_line(value: &impl Serialize) -> Result<()> {
    let mut out = io::stdout().lock();
    serde_json::to_writer(&mut out, value)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

pub fn warning(message: &str) {
    eprintln!(
        "{} {message}",
        style("warning:").yellow().bold().for_stderr()
    );
}

/// Ask a yes-or-no question on the terminal. Anything but yes is no.
pub fn confirm(question: &str) -> Result<bool> {
    let term = Term::stderr();
    term.write_str(&format!("{question} [y/N] "))?;
    let answer = term.read_line()?;
    Ok(matches!(
        answer.trim().to_ascii_lowercase().as_str(),
        "y" | "yes"
    ))
}

/// Ask before a hazard unless `yes` or an earlier `always` answers it. `always` stops the CLI
/// and the apps asking again.
pub fn confirm_hazard(
    client: &mut Client,
    state: &State,
    hazard: Hazard,
    question: &str,
    yes: bool,
) -> Result<bool> {
    let confirmation = state.confirmations.of(hazard);
    if yes || !confirmation.ask {
        return Ok(true);
    }
    let message = &confirmation.message;
    ensure!(
        io::stdin().is_terminal() && io::stderr().is_terminal(),
        "{message} Confirm at a terminal, or use --yes."
    );
    let term = Term::stderr();
    term.write_line(message)?;
    term.write_str(&format!("{question} [y/N/always] "))?;
    match term.read_line()?.trim().to_ascii_lowercase().as_str() {
        "y" | "yes" => Ok(true),
        "a" | "always" => {
            client.request(&Request::SetConfirmation { hazard, ask: false })?;
            Ok(true)
        }
        _ => Ok(false),
    }
}

/// Show a view that keeps changing. A terminal redraws it in place. A pipe gets a timestamped
/// line for each row whose meaning changed, and JSON gets one compact value per update.
pub struct Watch {
    mode: Mode,
    lines: BTreeMap<String, String>,
}

enum Mode {
    Redraw(Term),
    Lines,
    Json,
}

impl Watch {
    pub fn new(json: bool) -> Self {
        let mode = if json {
            Mode::Json
        } else if io::stdout().is_terminal() {
            Mode::Redraw(Term::stdout())
        } else {
            Mode::Lines
        };
        Self {
            mode,
            lines: BTreeMap::new(),
        }
    }

    /// `view` draws the whole screen; `rows` names each row's meaningful state for a pipe.
    pub fn show<T: Serialize>(
        &mut self,
        value: &T,
        view: impl FnOnce(&T) -> String,
        rows: impl FnOnce(&T) -> Vec<(String, String)>,
    ) -> Result<()> {
        match &self.mode {
            Mode::Json => json_line(value)?,
            Mode::Redraw(term) => {
                let text = view(value);
                term.move_cursor_to(0, 0)?;
                term.clear_to_end_of_screen()?;
                term.write_str(&text)?;
            }
            Mode::Lines => {
                let stamp = Local::now().format("%H:%M:%S");
                let mut out = io::stdout().lock();
                let previous = std::mem::take(&mut self.lines);
                for (key, line) in rows(value) {
                    if previous.get(&key) != Some(&line) {
                        writeln!(out, "{stamp}  {line}")?;
                    }
                    self.lines.insert(key, line);
                }
                out.flush()?;
            }
        }
        Ok(())
    }

    pub fn start(&self) -> Result<()> {
        if let Mode::Redraw(term) = &self.mode {
            term.clear_screen()?;
        }
        Ok(())
    }
}

/// Where a watched view gets its updates. The agent's change stream leaves out continuous
/// measurements, so a view that shows them reads again every second instead.
pub enum Feed {
    Changes { open: bool },
    Poll { first: bool },
}

impl Feed {
    pub fn new(measurements: bool) -> Self {
        if measurements {
            Self::Poll { first: true }
        } else {
            Self::Changes { open: false }
        }
    }

    /// The next state. While the stream is open, the client takes no other requests.
    pub fn next(&mut self, client: &mut Client) -> Result<State> {
        match self {
            Self::Changes { open } => {
                let reply = if *open {
                    client.receive()?
                } else {
                    *open = true;
                    client.ask(&Request::Watch)?
                };
                match reply {
                    Reply::State(state) => Ok(*state),
                    Reply::Error(error) => bail!(error),
                    _ => bail!("The agent sent no state."),
                }
            }
            Self::Poll { first } => {
                if !std::mem::take(first) {
                    thread::sleep(Duration::from_secs(1));
                }
                client.state()
            }
        }
    }
}
