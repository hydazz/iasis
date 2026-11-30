//! Numbered text files. Rotation keeps the newest, plus the ones around the last failure.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
};

use iasis_protocol::LogLevel;

use super::{
    TIME,
    follower::{Cursor, stored_cursor},
    shareable::Label,
};

const FILE: u64 = 1 << 20;
const KEPT: usize = 8;

pub(super) struct Files {
    directory: PathBuf,
    number: u32,
    file: File,
    length: u64,
    /// The file can end partway through a line, after a crash or a failed write.
    cut: bool,
}

impl Files {
    pub(super) fn open(directory: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&directory)?;
        let number = numbers(&directory)?.last().copied().unwrap_or(1);
        let path = directory.join(name(number));
        let whole = match fs::read(&path) {
            Ok(text) => text.last().is_none_or(|last| *last == b'\n'),
            Err(error) if error.kind() == io::ErrorKind::NotFound => true,
            Err(error) => return Err(error),
        };
        let file = File::options().create(true).append(true).open(&path)?;
        Ok(Self {
            directory,
            number,
            length: file.metadata()?.len(),
            file,
            cut: !whole,
        })
    }

    /// Each line reaches the operating system before this returns.
    pub(super) fn append(&mut self, line: &str) -> io::Result<()> {
        if self.length >= FILE {
            self.rotate()?;
        }
        let end = if self.cut { "\n" } else { "" };
        let line = format!("{end}{line}\n");
        self.cut = true;
        self.file.write_all(line.as_bytes())?;
        self.cut = false;
        self.length += line.len() as u64;
        Ok(())
    }

    fn rotate(&mut self) -> io::Result<()> {
        fs::create_dir_all(&self.directory)?;
        let number = self.number + 1;
        self.file = File::options()
            .create(true)
            .append(true)
            .open(self.directory.join(name(number)))?;
        (self.number, self.length, self.cut) = (number, 0, false);
        if let Err(error) = self.prune() {
            log::warn!("Couldn't delete old history: {error}");
        }
        Ok(())
    }

    /// The newest failure and what surrounds it outlast ordinary rotation.
    fn prune(&self) -> io::Result<()> {
        let numbers = numbers(&self.directory)?;
        let Some((old, _)) = numbers.split_last_chunk::<KEPT>() else {
            return Ok(());
        };
        let failed = numbers
            .iter()
            .rev()
            .find(|number| self.read(**number).is_ok_and(|text| failed(&text)));
        for number in old {
            if failed.is_none_or(|failed| number.abs_diff(*failed) > 1) {
                fs::remove_file(self.directory.join(name(*number)))?;
            }
        }
        Ok(())
    }

    fn read(&self, number: u32) -> io::Result<String> {
        let text = fs::read(self.directory.join(name(number)))?;
        Ok(String::from_utf8_lossy(&text).into_owned())
    }

    /// Where this hub's stored entries end.
    pub(super) fn cursor(&self, hub: Label) -> Option<Cursor> {
        let numbers = numbers(&self.directory).ok()?;
        numbers.into_iter().rev().find_map(|number| {
            let text = self.read(number).ok()?;
            text.lines().rev().find_map(|line| stored_cursor(line, hub))
        })
    }

    /// Every line, with a note where files between two others were deleted.
    pub(super) fn lines(&self) -> io::Result<Vec<String>> {
        let mut lines: Vec<String> = Vec::new();
        let mut before = None;
        for number in numbers(&self.directory)? {
            let text = self.read(number)?;
            let next = text.get(..TIME).unwrap_or_default();
            if before.is_some_and(|before| number != before + 1)
                && let Some(last) = lines.last().and_then(|line| line.get(..TIME))
            {
                let level = LogLevel::Warning;
                let note = format!("{last} {level:<5} agent older history deleted up to {next}");
                lines.push(note);
            }
            let all = text.lines().filter(|line| !line.is_empty());
            lines.extend(all.map(str::to_owned));
            before = Some(number);
        }
        Ok(lines)
    }
}

fn name(number: u32) -> String {
    format!("{number:08}.log")
}

fn numbers(directory: &PathBuf) -> io::Result<Vec<u32>> {
    let mut numbers: Vec<u32> = fs::read_dir(directory)?
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name();
            name.to_str()?.strip_suffix(".log")?.parse().ok()
        })
        .collect();
    numbers.sort_unstable();
    Ok(numbers)
}

fn failed(text: &str) -> bool {
    let error = LogLevel::Error.to_string();
    text.lines()
        .filter_map(|line| line.get(TIME + 1..))
        .any(|line| line.starts_with(&error))
}

#[cfg(test)]
mod tests {
    use super::*;

    const LINE: usize = 1000;

    fn line(level: LogLevel, number: usize) -> String {
        let text = format!("2026-11-30T23:00:01.310+11:00 {level:<5} agent entry {number} ");
        format!("{text:x<width$}", width = LINE - 1)
    }

    fn fill(files: &mut Files, count: usize) {
        for _ in 0..count * (FILE as usize / LINE + 1) {
            files.append(&line(LogLevel::Info, 0)).unwrap();
        }
    }

    fn kept(files: &Files) -> Vec<u32> {
        numbers(&files.directory).unwrap()
    }

    #[test]
    fn rotation_keeps_the_newest_files_and_the_ones_around_the_last_failure() {
        let directory = tempfile::tempdir().unwrap();
        let mut files = Files::open(directory.path().join("history")).unwrap();
        fill(&mut files, 10);
        assert_eq!(kept(&files), (3..=10).collect::<Vec<_>>());
        files.append(&line(LogLevel::Error, 1)).unwrap();
        let failure = files.number;
        assert_eq!(failure, 11);
        fill(&mut files, 12);
        let newest = files.number;
        let expected: Vec<_> = (10..=12).chain(newest - 7..=newest).collect();
        assert_eq!(kept(&files), expected);
        let lines = files.lines().unwrap();
        assert!(lines.contains(&line(LogLevel::Error, 1)));
        // The files after the failure's were deleted.
        let gaps = lines.iter().filter(|line| line.contains("deleted"));
        assert_eq!(
            gaps.collect::<Vec<_>>(),
            [
                "2026-11-30T23:00:01.310+11:00 WARN  agent older history deleted up to \
              2026-11-30T23:00:01.310+11:00"
            ]
        );

        // A later failure takes its place.
        files.append(&line(LogLevel::Error, 2)).unwrap();
        let failure = files.number;
        fill(&mut files, 12);
        let newest = files.number;
        let expected: Vec<_> = (failure - 1..=failure + 1)
            .chain(newest - 7..=newest)
            .collect();
        assert_eq!(kept(&files), expected);
        let size: u64 = fs::read_dir(&files.directory)
            .unwrap()
            .map(|entry| entry.unwrap().metadata().unwrap().len())
            .sum();
        assert!(size <= (KEPT as u64 + 3) * (FILE + LINE as u64));
    }

    #[test]
    fn events_lost_while_it_cant_be_written_are_counted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history");
        let mut log = crate::history::Log::new(Files::open(path.clone()).unwrap());
        log.files.file = File::open(path.join(name(1))).unwrap();
        log.record(LogLevel::Info, format_args!("lost"));
        log.record(LogLevel::Error, format_args!("lost too"));
        assert!(!log.append("a hub entry, which is read again later"));
        log.files.file = File::options()
            .append(true)
            .open(path.join(name(1)))
            .unwrap();
        log.record(LogLevel::Info, format_args!("kept"));
        let lines = log.files.lines().unwrap();
        let [missing, kept] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert!(missing.contains(" WARN  agent history couldn't be written since "));
        assert!(missing.contains(", 2 agent events lost: "), "{missing}");
        assert!(kept.ends_with(" INFO  agent kept"));
    }

    #[test]
    fn a_reopened_history_ends_a_cut_line_and_carries_on() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history");
        let mut files = Files::open(path.clone()).unwrap();
        files.append("one").unwrap();
        drop(files);
        let last = path.join(name(1));
        let mut cut = File::options().append(true).open(&last).unwrap();
        cut.write_all(b"tw").unwrap();
        drop(cut);
        let mut files = Files::open(path).unwrap();
        files.append("three").unwrap();
        assert_eq!(files.lines().unwrap(), ["one", "tw", "three"]);
        assert_eq!(files.length, fs::metadata(&last).unwrap().len());

        // A failed write ends partway through a line too.
        files.file = File::open(&last).unwrap();
        assert!(files.append("lost").is_err());
        files.file = File::options().append(true).open(&last).unwrap();
        files.append("four").unwrap();
        assert_eq!(files.lines().unwrap(), ["one", "tw", "three", "four"]);
    }
}
