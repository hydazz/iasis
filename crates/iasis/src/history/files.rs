//! Numbered text files. Rotation keeps the newest, plus the ones around the last failure.

use std::{
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
};

use log::Level;

use super::{
    TARGET, TIME,
    follower::{Cursor, stored_cursor},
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
    /// Why old files couldn't be deleted, until it's logged.
    pub undeleted: Option<io::Error>,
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
            undeleted: None,
        })
    }

    /// The lines reach the operating system before this returns.
    pub(super) fn append(&mut self, lines: &str) -> io::Result<()> {
        if self.length >= FILE {
            self.rotate()?;
        }
        let end = if self.cut { "\n" } else { "" };
        let lines = format!("{end}{lines}\n");
        self.cut = true;
        self.file.write_all(lines.as_bytes())?;
        self.cut = false;
        self.length += lines.len() as u64;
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
        self.undeleted = self.prune().err();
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
    pub(super) fn cursor(&self, hub: u64) -> Option<Cursor> {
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
                let level = Level::Warn;
                let note = format!("{last} {level:<5} {TARGET}: older lines deleted up to {next}");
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

/// Whether the file holds an error from Iasis or one of its hubs. Errors that libraries log
/// don't count: Iasis logs its own failures.
fn failed(text: &str) -> bool {
    text.lines()
        .filter_map(|line| line.get(TIME + 1..)?.strip_prefix("ERROR "))
        .any(|source| source.starts_with("iasis") || source.starts_with("hub "))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::{HISTORY, History, Log, timeline},
        logging::tests::Seen,
    };
    use std::{
        sync::mpsc,
        thread,
        time::{Duration, Instant},
    };

    const LINE: usize = 1000;

    fn line(level: Level, number: usize) -> String {
        let text =
            format!("2026-11-30T23:00:01.310+11:00 {level:<5} iasis::agent: entry {number} ");
        format!("{text:x<width$}", width = LINE - 1)
    }

    fn fill(files: &mut Files, count: usize) {
        for _ in 0..count * (FILE as usize / LINE + 1) {
            files.append(&line(Level::Info, 0)).unwrap();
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
        files.append(&line(Level::Error, 1)).unwrap();
        let failure = files.number;
        assert_eq!(failure, 11);
        fill(&mut files, 12);
        let newest = files.number;
        let expected: Vec<_> = (10..=12).chain(newest - 7..=newest).collect();
        assert_eq!(kept(&files), expected);
        let lines = files.lines().unwrap();
        assert!(lines.contains(&line(Level::Error, 1)));
        // The files after the failure's were deleted.
        let gaps = lines.iter().filter(|line| line.contains("deleted"));
        assert_eq!(
            gaps.collect::<Vec<_>>(),
            [
                "2026-11-30T23:00:01.310+11:00 WARN  iasis::history: older lines deleted up to \
              2026-11-30T23:00:01.310+11:00"
            ]
        );

        // A later failure takes its place.
        files.append(&line(Level::Error, 2)).unwrap();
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
    fn a_librarys_error_isnt_kept_as_a_failure() {
        let directory = tempfile::tempdir().unwrap();
        let mut files = Files::open(directory.path().join("history")).unwrap();
        fill(&mut files, 10);
        let error = "2026-11-30T23:00:01.310+11:00 ERROR nusb::platform::macos_iokit::device: \
                     Failed to submit control In 0x74a729c960: e00002c0";
        files.append(error).unwrap();
        fill(&mut files, 12);
        let newest = files.number;
        assert_eq!(kept(&files), (newest - 7..=newest).collect::<Vec<_>>());
    }

    #[test]
    fn records_lost_while_it_cant_be_written_are_counted() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history");
        let mut log = Log::new(Files::open(path.clone()).unwrap());
        log.files.file = File::open(path.join(name(1))).unwrap();
        assert!(!log.append("lost", 1).0);
        assert!(!log.append("lost too", 1).0);
        assert!(!log.append("a hub entry, which is read again later", 0).0);
        log.files.file = File::options()
            .append(true)
            .open(path.join(name(1)))
            .unwrap();
        assert!(log.append("kept", 1).0);
        let lines = log.files.lines().unwrap();
        let [missing, kept] = &lines[..] else {
            panic!("{lines:?}");
        };
        assert!(missing.contains(" WARN  iasis::history: couldn't be written since "));
        assert!(missing.contains(", 2 records lost: "), "{missing}");
        assert_eq!(kept, "kept");
    }

    /// The logger and its history belong to the whole test process, so other tests' records
    /// reach them too. It ends with writes failing, so none of them use the deleted folder.
    #[test]
    fn the_logger_stores_what_it_keeps_and_never_waits_on_its_own_failures() {
        let seen = Seen::install();
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("history");
        // The newest file is full, and the oldest can't be deleted.
        fs::create_dir_all(path.join(name(1))).unwrap();
        for number in 2..=9 {
            File::create(path.join(name(number))).unwrap();
        }
        let mut files = Files::open(path.clone()).unwrap();
        files.length = FILE;
        assert!(HISTORY.set(History::new(files)).is_ok());

        let log = |target: &'static str, text: &'static str| {
            let (done, logged) = mpsc::channel();
            thread::spawn(move || {
                log::info!(target: target, "{text}");
                let _ = done.send(());
            });
            let logged = logged.recv_timeout(Duration::from_secs(10));
            logged.expect("the logger finishes");
        };
        // Another test's record can find the failure first, and log it a little later.
        let logged_once = |failure: &str| {
            let deadline = Instant::now() + Duration::from_secs(10);
            while seen.mentioning(failure).is_empty() && Instant::now() < deadline {
                thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(seen.mentioning(failure).len(), 1, "{failure}");
        };

        log("iasis::restore", "a record to keep\non two lines");
        log("nusb", "a record to drop");
        logged_once("WARN iasis::history Couldn't delete old history: ");
        fs::remove_dir(path.join(name(1))).unwrap();
        let lines = timeline().unwrap();
        for kept in [
            " INFO  iasis::restore: a record to keep",
            " INFO  iasis::restore: on two lines",
        ] {
            assert!(lines.iter().any(|line| line.ends_with(kept)), "{lines:?}");
        }
        assert!(!lines.iter().any(|line| line.contains("a record to drop")));

        {
            let files = &mut HISTORY.get().unwrap().log.lock().unwrap().files;
            files.file = File::open(path.join(name(9))).unwrap();
            files.length = 0;
        }
        log("iasis::restore", "lost");
        log("iasis::restore", "lost too");
        logged_once("ERROR iasis::history Couldn't write the history: ");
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
