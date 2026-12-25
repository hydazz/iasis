//! The Power Timeline window, and the live voltage in Power.

mod events;

use crate::{
    agent,
    model::{Device, volts},
};
use adw::prelude::*;
use chrono::{DateTime, SecondsFormat};
use events::{Annotation, EventId, EventList, annotations};
use gtk::{cairo, gio, glib};
use iasis_api::{CurrentSample, Timeline, TimelineSample};
use std::{
    cell::RefCell,
    collections::VecDeque,
    fmt::Write,
    rc::Rc,
    time::{Duration, Instant},
};

const SECONDS: [u64; 5] = [1, 5, 10, 30, 60];
/// About an hour.
const LIMIT: usize = 360_000;

struct Recording {
    /// Everything since Start, up to the limit.
    samples: VecDeque<TimelineSample>,
    average_mv: Option<u32>,
    /// The newest scan, on a hub that measures current.
    scan: Option<CurrentSample>,
    cursor: Option<f64>,
    seconds: u64,
}

impl Recording {
    fn extend(&mut self, batch: Timeline) {
        self.average_mv = batch.average_mv;
        if let Some(scan) = batch.samples.iter().rev().find_map(|s| s.current.clone()) {
            self.scan = Some(scan);
        }
        self.samples.extend(batch.samples);
        let extra = self.samples.len().saturating_sub(LIMIT);
        self.samples.drain(..extra);
    }

    /// The samples in range, newest first.
    fn latest(&self) -> impl Iterator<Item = &TimelineSample> + Clone {
        let start = self
            .samples
            .back()
            .map_or(0, |s| s.ms.saturating_sub(self.seconds * 1000));
        self.samples.iter().rev().take_while(move |s| s.ms >= start)
    }

    fn csv(&self) -> String {
        // A scan is listed with the sample it arrived on, which it precedes by a few milliseconds.
        let mut csv = String::from("time,mv,ua,event\n");
        for sample in &self.samples {
            let time = DateTime::from_timestamp_millis(sample.ms as i64)
                .unwrap_or_default()
                .to_rfc3339_opts(SecondsFormat::Millis, true);
            let mv = sample.mv.map(|v| v.to_string()).unwrap_or_default();
            let ua = sample.current.as_ref().and_then(|scan| scan.ua);
            let ua = ua.map(|v| v.to_string()).unwrap_or_default();
            let mut event = sample
                .events
                .iter()
                .map(|e| e.label.as_str())
                .collect::<Vec<_>>()
                .join(" / ");
            if !event.is_empty() {
                event = format!("\"{}\"", event.replace('"', "\"\""));
            }
            writeln!(csv, "{time},{mv},{ua},{event}").unwrap();
        }
        csv
    }
}

pub fn open(parent: &adw::ApplicationWindow, device: &Device) {
    let port = device.port.number;
    let hub = device.hub.clone();
    let title = format!("{} · Port {}", device.hub_title, port.number());
    let key = format!("timeline-{hub}-{}", port.number());
    let app = parent.application().unwrap();
    if let Some(window) = app.windows().into_iter().find(|w| w.widget_name() == key) {
        window.present();
        return;
    }
    let window = adw::Window::builder()
        .application(&app)
        .title(&title)
        .name(&key)
        .default_width(850)
        .default_height(420)
        .width_request(680)
        .height_request(340)
        .build();
    let header = adw::HeaderBar::new();
    let range = gtk::DropDown::from_strings(
        &SECONDS
            .map(|s| format!("{s} s"))
            .each_ref()
            .map(|s| s.as_str()),
    );
    range.set_selected(2);
    range.set_tooltip_text(Some("Time Range"));
    header.pack_start(&range);
    let export = gtk::Button::builder()
        .label("Export CSV…")
        .tooltip_text("Export the whole recording")
        .sensitive(false)
        .build();
    let toggle = gtk::ToggleButton::builder()
        .icon_name("sidebar-show-right-symbolic")
        .tooltip_text("Show or hide events")
        .build();
    header.pack_end(&toggle);
    header.pack_end(&export);
    let run = gtk::ToggleButton::new();
    header.pack_end(&run);
    let plot = gtk::DrawingArea::builder().vexpand(true).build();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let error = adw::Banner::new("");
    page.append(&error);
    page.append(&plot);
    let events = EventList::new(&plot);
    let sidebar = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&events.list)
        .build();
    let split = adw::OverlaySplitView::builder()
        .sidebar(&sidebar)
        .content(&page)
        .min_sidebar_width(208.)
        .max_sidebar_width(260.)
        .sidebar_position(gtk::PackType::End)
        .show_sidebar(false)
        .build();
    toggle
        .bind_property("active", &split, "show-sidebar")
        .bidirectional()
        .build();
    let view = adw::ToolbarView::builder().content(&split).build();
    view.add_top_bar(&header);
    window.set_content(Some(&view));

    let recording = Rc::new(RefCell::new(Recording {
        samples: VecDeque::new(),
        average_mv: None,
        scan: None,
        cursor: None,
        seconds: SECONDS[2],
    }));
    let data = recording.clone();
    let parent = window.downgrade();
    let name = format!("{} Port {}.csv", device.hub_title, port.number());
    export.connect_clicked(move |_| {
        if let Some(window) = parent.upgrade() {
            let csv = data.borrow().csv();
            glib::spawn_future_local(save_csv(window, name.clone(), csv));
        }
    });
    let hits = Rc::new(RefCell::new(Vec::new()));
    let areas = hits.clone();
    let data = recording.clone();
    let list = events.clone();
    plot.set_draw_func(move |area, cr, width, height| {
        let selected = list.selected.get().filter(|_| list.list.is_mapped());
        areas.replace(
            data.borrow()
                .draw(cr, area.color(), width.into(), height.into(), selected),
        );
    });
    let data = recording.clone();
    let redraw = plot.downgrade();
    let list = events.clone();
    toggle.connect_toggled(move |button| {
        if button.is_active() {
            list.show(&data.borrow());
        }
        if let Some(plot) = redraw.upgrade() {
            plot.queue_draw();
        }
    });
    let at_label = move |x: f64, y: f64| {
        if !(30.0..=64.0).contains(&y) {
            return None;
        }
        hits.borrow()
            .iter()
            .find(|a| x >= a.left - 5. && x <= a.right + 5.)
            .map(|a| a.target)
    };
    let click = gtk::GestureClick::new();
    let list = events.clone();
    let button = toggle.downgrade();
    let hit = at_label.clone();
    click.connect_pressed(move |_, _, x, y| {
        if let Some(id) = hit(x, y)
            && let Some(toggle) = button.upgrade()
        {
            toggle.set_active(true);
            list.select(id);
        }
    });
    plot.add_controller(click);
    let redraw = plot.downgrade();
    let data = recording.clone();
    let list = events.clone();
    range.connect_selected_notify(move |range| {
        data.borrow_mut().seconds = SECONDS[range.selected() as usize];
        if list.list.is_mapped() {
            list.show(&data.borrow());
        }
        if let Some(plot) = redraw.upgrade() {
            plot.queue_draw();
        }
    });
    let motion = gtk::EventControllerMotion::new();
    let data = recording.clone();
    motion.connect_motion(move |motion, x, y| {
        let plot = motion.widget().unwrap();
        plot.set_cursor_from_name(at_label(x, y).map(|_| "pointer"));
        data.borrow_mut().cursor = (TOP..=f64::from(plot.height()) - 32.)
            .contains(&y)
            .then_some(x);
        plot.queue_draw();
    });
    let data = recording.clone();
    motion.connect_leave(move |motion| {
        data.borrow_mut().cursor = None;
        motion.widget().unwrap().queue_draw();
    });
    plot.add_controller(motion);
    let reader = Rc::new(RefCell::new(None::<glib::JoinHandle<()>>));
    let task = reader.clone();
    run.connect_toggled(move |button| {
        if let Some(follow) = task.take() {
            follow.abort();
        }
        if !button.is_active() {
            button.set_icon_name("media-playback-start-symbolic");
            button.set_tooltip_text(Some("Start a new recording"));
            return;
        }
        button.set_icon_name("media-playback-stop-symbolic");
        button.set_tooltip_text(Some("Stop"));
        recording.borrow_mut().samples.clear();
        recording.borrow_mut().average_mv = None;
        recording.borrow_mut().scan = None;
        events.selected.set(None);
        events.show(&recording.borrow());
        export.set_sensitive(false);
        error.set_revealed(false);
        plot.queue_draw();
        let button = button.downgrade();
        let events = events.clone();
        let (recording, hub, plot, export, error) = (
            recording.clone(),
            hub.clone(),
            plot.clone(),
            export.clone(),
            error.clone(),
        );
        task.replace(Some(glib::spawn_future_local(async move {
            let message = agent::timeline(&hub, port, |batch| {
                recording.borrow_mut().extend(batch);
                if events.list.is_mapped() {
                    events.show(&recording.borrow());
                }
                export.set_sensitive(!recording.borrow().samples.is_empty());
                plot.queue_draw();
            })
            .await;
            error.set_title(&message);
            error.set_revealed(true);
            if let Some(button) = button.upgrade() {
                button.set_active(false);
            }
        })));
    });
    window.connect_close_request(move |_| {
        if let Some(follow) = reader.take() {
            follow.abort();
        }
        glib::Propagation::Proceed
    });
    run.set_active(true);
    window.present();
}

async fn save_csv(window: adw::Window, name: String, csv: String) {
    let chooser = gtk::FileDialog::builder()
        .title("Export Timeline")
        .initial_name(name)
        .accept_label("Export")
        .modal(true)
        .build();
    let Ok(file) = chooser.save_future(Some(&window)).await else {
        return;
    };
    if let Err((_, error)) = file
        .replace_contents_future(csv, None, false, gio::FileCreateFlags::NONE)
        .await
    {
        let dialog = adw::AlertDialog::new(Some("Export Failed"), Some(error.message()));
        dialog.add_response("ok", "OK");
        dialog.present(Some(&window));
    }
}

const TOP: f64 = 79.;
const VOLTAGE: (f64, f64, f64) = (0.18, 0.5, 0.89);
const CURRENT: (f64, f64, f64) = (0.9, 0.38, 0.);

/// One of 4 round steps from zero, so one grid serves both axes.
fn step(peak: f64, least: f64) -> f64 {
    let target = peak.max(least) / 4.;
    let magnitude = 10f64.powf(target.log10().floor());
    let round = [1., 1.5, 2., 2.5, 3., 4., 5., 6., 7.5, 10.]
        .into_iter()
        .find(|round| round * magnitude >= target * 0.999_999)
        .unwrap_or(10.);
    round * magnitude
}

/// An axis value, such as `0.075`.
fn tick(value: f64) -> String {
    let text = format!("{value:.3}");
    text.trim_end_matches('0').trim_end_matches('.').into()
}

/// A measured current, such as `2.643 A`.
fn amps(microamps: Option<i32>) -> String {
    microamps.map_or_else(|| "—".into(), |ua| format!("{:.3} A", f64::from(ua) / 1e6))
}

impl Recording {
    fn draw(
        &self,
        cr: &cairo::Context,
        color: gtk::gdk::RGBA,
        width: f64,
        height: f64,
        selected: Option<EventId>,
    ) -> Vec<Annotation> {
        let Some(now) = self.samples.back().map(|s| s.ms) else {
            return Vec::new();
        };
        let samples = self.latest();
        let scans = samples.clone().filter_map(|s| s.current.as_ref());
        let (left, right) = (44., width - if self.scan.is_some() { 56. } else { 24. });
        let (top, bottom) = (TOP, height - 32.);
        let scale = (right - left) / (1000. * self.seconds as f64);
        let at = |ms: u64| right - now.saturating_sub(ms) as f64 * scale;
        let cursor = self.cursor.filter(|x| (left..=right).contains(x));
        let time = now.saturating_sub(((right - cursor.unwrap_or(right)) / scale) as u64);
        let text = |x, y, content: &str| {
            cr.move_to(x, y);
            let _ = cr.show_text(content);
        };
        let advance = |content: &str| cr.text_extents(content).map_or(0., |e| e.x_advance());
        let ink = |alpha| {
            let (red, green, blue) = (color.red(), color.green(), color.blue());
            cr.set_source_rgba(red.into(), green.into(), blue.into(), alpha);
        };
        let paint = |(red, green, blue)| cr.set_source_rgb(red, green, blue);
        cr.set_font_size(14.);
        cr.set_line_width(1.);

        let point = cursor.and_then(|_| samples.clone().find(|s| s.ms <= time));
        let scan = cursor.and_then(|_| scans.clone().find(|scan| scan.ms <= time));
        let reading = |x, label: &str, value: &str, color| {
            ink(1.);
            text(x, 23., label);
            let x = x + advance(label) + 8.;
            paint(color);
            text(x, 23., value);
            x + advance(value) + 20.
        };
        let mv = match cursor {
            Some(_) => point.and_then(|s| s.mv.map(u32::from)),
            None => self.average_mv,
        };
        let next = reading(16., "Voltage", &volts(mv), VOLTAGE);
        if let Some(newest) = &self.scan {
            let ua = if cursor.is_some() {
                scan.and_then(|scan| scan.ua)
            } else {
                newest.ua
            };
            reading(next, "Current", &amps(ua), CURRENT);
        }
        if cursor.is_some() {
            let when = point.filter(|s| s.mv.is_some()).map_or(time, |s| s.ms);
            let label = format!("{:.3} s", 0. - (now - when) as f64 / 1000.);
            ink(0.75);
            text(right - advance(&label), 23., &label);
        }

        let peak = samples.clone().filter_map(|s| s.mv).max().unwrap_or(0);
        let volt_step = step(f64::from(peak) / 1000., 5.);
        let peak = scans.clone().filter_map(|scan| scan.ua).max().unwrap_or(0);
        let amp_step = step(f64::from(peak) / 1e6, 0.1);
        for index in 0..=4 {
            let y = bottom - f64::from(index) * (bottom - top) / 4.;
            if self.scan.is_some() {
                paint(CURRENT);
                text(right + 8., y + 4., &tick(amp_step * f64::from(index)));
                paint(VOLTAGE);
            } else {
                ink(0.75);
            }
            text(14., y + 4., &tick(volt_step * f64::from(index)));
            cr.move_to(left, y);
            cr.line_to(right, y);
            ink(0.16);
            let _ = cr.stroke();
        }
        ink(0.75);
        for step in 0..=5 {
            let seconds = f64::from(step) * self.seconds as f64 / 5.;
            let x = right - seconds * 1000. * scale;
            text(x - 12., bottom + 18., &format!("{} s", 0. - seconds));
        }

        let events = self.events();
        let labels = annotations(&events, left, right, at, advance);
        for label in &labels {
            let members = &events[label.members.clone()];
            let highlight = members.iter().any(|(id, _)| Some(*id) == selected);
            ink(if highlight { 1. } else { 0.85 });
            if label.fault {
                cr.set_source_rgb(0.85, 0.18, 0.16);
            }
            text(label.left, 49., &label.label);
            ink(if highlight { 0.95 } else { 0.50 });
            let center = (label.left + label.right) / 2.;
            let first = at(members[0].0.ms);
            let last = at(members.last().unwrap().0.ms);
            cr.move_to(center, 55.);
            cr.line_to(center, 61.);
            cr.move_to(first.min(center), 61.);
            cr.line_to(last.max(center), 61.);
            for (id, _) in members {
                let x = at(id.ms);
                cr.move_to(x, 61.);
                cr.line_to(x, 73.);
            }
            let _ = cr.stroke();
        }
        if let Some(id) = selected
            && events.iter().any(|(key, _)| *key == id)
        {
            ink(0.7);
            cr.set_dash(&[4., 3.], 0.);
            cr.move_to(at(id.ms), 73.);
            cr.line_to(at(id.ms), bottom);
            let _ = cr.stroke();
            cr.set_dash(&[], 0.);
        }

        let y = |value: f64, step: f64| bottom - (bottom - top) * value / (step * 4.);
        let dot = |x, y| {
            cr.new_sub_path();
            cr.arc(x, y, 3.5, 0., std::f64::consts::TAU);
            let _ = cr.fill();
        };
        cr.set_line_width(1.6);
        // A missing reading breaks either line.
        if self.scan.is_some() {
            paint(CURRENT);
            let y = |ua: i32| y(f64::from(ua.max(0)) / 1e6, amp_step);
            if let Some(scan) = scan
                && let Some(ua) = scan.ua
            {
                dot(at(scan.ms), y(ua));
            }
            for scan in scans {
                match scan.ua {
                    Some(ua) => cr.line_to(at(scan.ms), y(ua)),
                    None => cr.new_sub_path(),
                }
            }
            let _ = cr.stroke();
        }
        paint(VOLTAGE);
        let y = |mv: u16| y(f64::from(mv) / 1000., volt_step);
        if let Some(point) = point
            && let Some(mv) = point.mv
        {
            dot(at(point.ms), y(mv));
        }
        for sample in samples {
            match sample.mv {
                Some(mv) => cr.line_to(at(sample.ms), y(mv)),
                None => cr.new_sub_path(),
            }
        }
        let _ = cr.stroke();
        labels
    }
}

/// A port's measured voltage, live while the row is on screen.
pub struct Voltage {
    pub row: adw::ActionRow,
    /// The hub, its session and the port to follow.
    source: RefCell<Option<(String, Option<u32>, iasis_api::Port)>>,
    reader: RefCell<Option<glib::JoinHandle<()>>>,
}

impl Drop for Voltage {
    fn drop(&mut self) {
        self.stop();
    }
}

impl Voltage {
    pub fn new(row: adw::ActionRow) -> Rc<Self> {
        let this = Rc::new(Self {
            row,
            source: RefCell::default(),
            reader: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        this.row.connect_map(move |_| {
            if let Some(this) = weak.upgrade() {
                this.follow();
            }
        });
        let weak = Rc::downgrade(&this);
        // A row moved within its list is unmapped for a moment and keeps its stream.
        this.row.connect_unmap(move |_| {
            let weak = weak.clone();
            glib::idle_add_local_once(move || {
                if let Some(this) = weak.upgrade()
                    && !this.row.is_mapped()
                {
                    this.stop();
                }
            });
        });
        this
    }

    pub fn show(&self, device: Option<&Device>) {
        let source = device.map(|d| (d.hub.clone(), d.session, d.port.number));
        if *self.source.borrow() != source {
            self.stop();
            self.source.replace(source);
            if self.row.is_mapped() {
                self.follow();
            }
        }
        self.row.set_visible(device.is_some());
    }

    fn follow(&self) {
        if self.reader.borrow().is_some() {
            return;
        }
        let Some((hub, _, port)) = self.source.borrow().clone() else {
            return;
        };
        let row = self.row.clone();
        self.reader
            .replace(Some(glib::spawn_future_local(async move {
                loop {
                    let mut last = None::<Instant>;
                    let show = |batch: Timeline| {
                        if last.is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
                            || batch.average_mv.is_none()
                            || batch
                                .samples
                                .iter()
                                .flat_map(|sample| &sample.events)
                                .any(|event| !event.observed || event.fault)
                        {
                            row.set_subtitle(&volts(batch.average_mv));
                            last = batch.average_mv.map(|_| Instant::now());
                        }
                    };
                    agent::timeline(&hub, port, show).await;
                    row.set_subtitle(&volts(None));
                    glib::timeout_future_seconds(1).await;
                }
            })));
    }

    fn stop(&self) {
        self.row.set_subtitle(&volts(None));
        if let Some(reader) = self.reader.take() {
            reader.abort();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_recording_exports_more_than_the_plot_shows() {
        let mut recording = Recording {
            samples: VecDeque::new(),
            average_mv: None,
            scan: None,
            cursor: None,
            seconds: 10,
        };
        let sample = |ms: u64, mv, labels: &[&str]| TimelineSample {
            ms: 1_800_000_000_000 + ms,
            mv,
            events: labels
                .iter()
                .map(|label| iasis_api::TimelineEvent {
                    label: (*label).into(),
                    fault: false,
                    observed: true,
                    contract_mv: None,
                })
                .collect(),
            current: None,
        };
        let scan = CurrentSample {
            ms: 1_800_000_000_496,
            ua: Some(760_400),
        };
        let mut samples = vec![
            sample(500, Some(5001), &[]),
            sample(501, None, &[]),
            sample(
                10_510,
                Some(9014),
                &["9 V 3 A contract", "USB 2, \"ready\""],
            ),
        ];
        samples[0].current = Some(scan.clone());
        recording.extend(Timeline {
            average_mv: Some(9014),
            samples,
        });
        assert_eq!(recording.latest().count(), 1);
        assert_eq!(recording.scan, Some(scan));
        assert_eq!(
            recording.csv(),
            "time,mv,ua,event\n\
             2027-01-15T08:00:00.500Z,5001,760400,\n\
             2027-01-15T08:00:00.501Z,,,\n\
             2027-01-15T08:00:10.510Z,9014,,\"9 V 3 A contract / USB 2, \"\"ready\"\"\"\n"
        );
    }
}
