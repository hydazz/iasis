//! How views reach the terminal: tables, detail blocks, JSON and watching.

use std::{
    collections::BTreeMap,
    fmt::Write as _,
    io::{self, IsTerminal, Write},
};

use anyhow::Result;
use chrono::{DateTime, Local, NaiveDateTime, Utc};
use comfy_table::{ColumnConstraint, ContentArrangement, Row, Table, Width, presets::NOTHING};
use console::{Term, style};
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

/// An indented, borderless table. When the terminal is too narrow, the
/// flexible column gives way first, then the last. Cells that don't fit end in an ellipsis.
pub struct Grid {
    header: Vec<&'static str>,
    rows: Vec<Vec<String>>,
    flexible: Option<usize>,
    wrap_last: bool,
}

/// The narrowest a flexible column gets before the last column gives way too.
const NARROWEST: usize = 12;
/// The room the last column keeps, by shrinking the flexible column, before it's cut short.
const LAST: usize = 24;
const GAP: usize = 2;

impl Grid {
    pub fn new(header: impl IntoIterator<Item = &'static str>) -> Self {
        Self {
            header: header.into_iter().collect(),
            rows: Vec::new(),
            flexible: None,
            wrap_last: false,
        }
    }

    /// Let this column, such as a device name, shrink before the others.
    pub fn flexible(mut self, column: usize) -> Self {
        self.flexible = Some(column);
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
        let mut widths = widths.to_vec();
        let (last, before) = widths.split_last().expect("a column");
        let total = before.iter().sum::<usize>() + GAP * before.len() + LAST.min(*last);
        if let Some(flexible) = self.flexible
            && total > available
        {
            let narrowest = NARROWEST.max(self.header[flexible].len());
            widths[flexible] = widths[flexible]
                .saturating_sub(total - available)
                .max(narrowest.min(widths[flexible]));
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

/// Labelled lines with the values lined up, for one object's details.
#[derive(Default)]
pub struct Details {
    lines: Vec<(String, String)>,
}

impl Details {
    pub fn add(&mut self, label: impl Into<String>, value: impl Into<String>) {
        let value = value.into();
        if !value.is_empty() {
            self.lines.push((label.into(), value));
        }
    }

    pub fn add_some(&mut self, label: &str, value: Option<impl Into<String>>) {
        if let Some(value) = value {
            self.add(label, value);
        }
    }

    pub fn render(&self, indent: usize) -> String {
        let width = self
            .lines
            .iter()
            .map(|(label, _)| label.len())
            .max()
            .unwrap_or(0);
        let mut text = String::new();
        for (label, value) in &self.lines {
            writeln!(text, "{:indent$}{label:width$}  {value}", "").unwrap();
        }
        text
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
