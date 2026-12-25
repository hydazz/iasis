//! The Power Timeline window, and the live voltage in Power.

use crate::{
    agent,
    model::{Device, volts},
};
use adw::prelude::*;
use chrono::{DateTime, SecondsFormat};
use gtk::{cairo, gio, glib};
use iasis_api::{Timeline, TimelineSample};
use std::{cell::RefCell, collections::VecDeque, fmt::Write, rc::Rc};

const SECONDS: [u64; 5] = [1, 5, 10, 30, 60];
/// About an hour.
const LIMIT: usize = 360_000;

struct Recording {
    /// Everything since Start, up to the limit.
    samples: VecDeque<TimelineSample>,
    average_mv: Option<u32>,
    cursor: Option<f64>,
    seconds: u64,
}

impl Recording {
    fn extend(&mut self, batch: Timeline) {
        self.average_mv = batch.average_mv;
        self.samples.extend(batch.samples);
        let extra = self.samples.len().saturating_sub(LIMIT);
        self.samples.drain(..extra);
    }

    /// The samples in range, newest first.
    fn latest(&self) -> impl Iterator<Item = &TimelineSample> + Clone {
        let start = self
            .samples
            .back()
            .map_or(0, |s| s.ms - self.seconds * 1000);
        self.samples.iter().rev().take_while(move |s| s.ms >= start)
    }

    fn csv(&self) -> String {
        let mut csv = String::from("time,mv,event\n");
        for sample in &self.samples {
            let time = DateTime::from_timestamp_millis(sample.ms as i64)
                .unwrap_or_default()
                .to_rfc3339_opts(SecondsFormat::Millis, true);
            let mv = sample.mv.map(|v| v.to_string()).unwrap_or_default();
            let event = sample.event.as_ref().map(|e| format!("\"{e}\""));
            writeln!(csv, "{time},{mv},{}", event.unwrap_or_default()).unwrap();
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
        .default_width(660)
        .default_height(420)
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
    header.pack_end(&export);
    let run = gtk::ToggleButton::new();
    header.pack_end(&run);
    let plot = gtk::DrawingArea::builder()
        .content_width(420)
        .content_height(280)
        .vexpand(true)
        .build();
    let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
    let error = adw::Banner::new("");
    page.append(&error);
    page.append(&plot);
    let view = adw::ToolbarView::builder().content(&page).build();
    view.add_top_bar(&header);
    window.set_content(Some(&view));

    let recording = Rc::new(RefCell::new(Recording {
        samples: VecDeque::new(),
        average_mv: None,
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
    let data = recording.clone();
    plot.set_draw_func(move |area, cr, width, height| {
        data.borrow()
            .draw(cr, area.color(), width.into(), height.into());
    });
    let redraw = plot.downgrade();
    let data = recording.clone();
    range.connect_selected_notify(move |range| {
        data.borrow_mut().seconds = SECONDS[range.selected() as usize];
        if let Some(plot) = redraw.upgrade() {
            plot.queue_draw();
        }
    });
    let motion = gtk::EventControllerMotion::new();
    let data = recording.clone();
    motion.connect_motion(move |motion, x, _| {
        data.borrow_mut().cursor = Some(x);
        motion.widget().unwrap().queue_draw();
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
        export.set_sensitive(false);
        error.set_revealed(false);
        plot.queue_draw();
        let button = button.downgrade();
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
                export.set_sensitive(true);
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

impl Recording {
    fn draw(&self, cr: &cairo::Context, color: gtk::gdk::RGBA, width: f64, height: f64) {
        let Some(now) = self.samples.back().map(|s| s.ms) else {
            return;
        };
        let samples = self.latest();
        let (left, right) = (44., width - 24.);
        let (top, bottom) = (40., height - 52.);
        let scale = (right - left) / (1000. * self.seconds as f64);
        let at = |ms: u64| right - (now - ms) as f64 * scale;
        let cursor = self.cursor.filter(|x| (left..=right).contains(x));
        let time = now - ((right - cursor.unwrap_or(right)) / scale) as u64;
        let text = |x, y, content: &str| {
            cr.move_to(x, y);
            let _ = cr.show_text(content);
        };
        let ink = |alpha| {
            let (red, green, blue) = (color.red(), color.green(), color.blue());
            cr.set_source_rgba(red.into(), green.into(), blue.into(), alpha);
        };
        cr.set_font_size(13.);
        cr.set_line_width(1.);
        ink(1.);
        text(16., 21., "Voltage");

        let max = samples.clone().filter_map(|s| s.mv).max().unwrap_or(0);
        let range = (f64::from(max) / 4000.).ceil().max(1.) * 4.;
        for step in 0..=4 {
            let y = bottom - f64::from(step) * (bottom - top) / 4.;
            ink(0.75);
            text(14., y + 4., &format!("{}", range * f64::from(step) / 4.));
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

        let events = samples.clone().filter(|s| s.event.is_some());
        cr.set_dash(&[3., 3.], 0.);
        for s in events.clone() {
            cr.move_to(at(s.ms), top);
            cr.line_to(at(s.ms), bottom);
        }
        let _ = cr.stroke();
        cr.set_dash(&[], 0.);
        if let Some(x) = cursor {
            cr.move_to(x, top);
            cr.line_to(x, bottom);
            let _ = cr.stroke();
        }
        if let Some(s) = events.min_by_key(|s| s.ms.abs_diff(time)) {
            let seconds = (s.ms as f64 - now as f64) / 1000.;
            let event = s.event.as_deref().unwrap_or_default();
            text(
                14.,
                height - 9.,
                &format!("{seconds:.2} s   Observed · {event}"),
            );
        }

        cr.set_source_rgb(0.18, 0.5, 0.89);
        let reading = match cursor {
            Some(_) => samples
                .clone()
                .find(|s| s.ms <= time)
                .and_then(|s| s.mv)
                .map(u32::from),
            None => self.average_mv,
        };
        let label = volts(reading);
        if let Ok(size) = cr.text_extents(&label) {
            text(right - size.x_advance(), 21., &label);
        }
        cr.set_line_width(1.6);
        cr.new_path();
        // A missing reading breaks the line.
        for sample in samples {
            match sample.mv {
                Some(mv) => cr.line_to(
                    at(sample.ms),
                    bottom - (bottom - top) * f64::from(mv) / (1000. * range),
                ),
                None => cr.new_sub_path(),
            }
        }
        let _ = cr.stroke();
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
        this.row.connect_unmap(move |_| {
            if let Some(this) = weak.upgrade() {
                this.stop();
            }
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
        self.stop();
        let Some((hub, _, port)) = self.source.borrow().clone() else {
            return;
        };
        let row = self.row.clone();
        self.reader
            .replace(Some(glib::spawn_future_local(async move {
                loop {
                    let show = |batch: Timeline| row.set_subtitle(&volts(batch.average_mv));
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
            cursor: None,
            seconds: 10,
        };
        let sample = |ms: u64, mv, event: Option<&str>| TimelineSample {
            ms: 1_800_000_000_000 + ms,
            mv,
            event: event.map(Into::into),
        };
        recording.extend(Timeline {
            average_mv: Some(9014),
            samples: vec![
                sample(500, Some(5001), None),
                sample(501, None, None),
                sample(10_510, Some(9014), Some("USB PD 9 V 3 A / USB 2")),
            ],
        });
        assert_eq!(recording.latest().count(), 1);
        assert_eq!(
            recording.csv(),
            "time,mv,event\n\
             2027-01-15T08:00:00.500Z,5001,\n\
             2027-01-15T08:00:00.501Z,,\n\
             2027-01-15T08:00:10.510Z,9014,\"USB PD 9 V 3 A / USB 2\"\n"
        );
    }
}
