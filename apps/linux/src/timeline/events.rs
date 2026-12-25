//! Lay out the labels in plot coordinates. Only the event IDs survive a change of range or width.

use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};

use adw::prelude::*;
use gtk::glib;
use iasis_api::TimelineEvent;

use super::Recording;
use crate::model::scaled;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct EventId {
    pub ms: u64,
    pub index: usize,
}

type Event<'a> = (EventId, &'a TimelineEvent);

impl Recording {
    pub fn events(&self) -> Vec<Event<'_>> {
        let mut events = Vec::new();
        for sample in self.latest() {
            for (index, event) in sample.events.iter().enumerate().rev() {
                events.push((
                    EventId {
                        ms: sample.ms,
                        index,
                    },
                    event,
                ));
            }
        }
        events.reverse();
        events
    }
}

pub struct Annotation {
    pub left: f64,
    pub right: f64,
    pub label: String,
    pub target: EventId,
    pub fault: bool,
    pub members: std::ops::Range<usize>,
}

fn summary(group: &[Event<'_>]) -> (String, EventId, bool) {
    let fault = group.iter().find(|(_, e)| e.fault);
    let contracts = group
        .chunk_by(
            |(_, a), (_, b)| matches!((a.contract_mv, b.contract_mv), (Some(a), Some(b)) if a != b),
        )
        .filter(|run| run[0].1.contract_mv.is_some())
        .rev()
        .max_by_key(|run| run.len());
    let (target, mut label, represented) = if let Some((id, fault)) = fault {
        (*id, fault.label.clone(), 1)
    } else if let Some(run) = contracts {
        let volts = |(_, e): &Event<'_>| scaled(e.contract_mv.unwrap().into(), 1000);
        if (2..=5).contains(&run.len()) {
            let sequence = run.iter().map(volts).collect::<Vec<_>>().join(" → ");
            (run[0].0, format!("PD {sequence} V"), run.len())
        } else {
            (run[0].0, format!("{} V contract", volts(&run[0])), 1)
        }
    } else {
        (group[0].0, group[0].1.label.clone(), 1)
    };
    if group.len() > represented {
        label.push_str(&format!(" +{}", group.len() - represented));
    }
    (label, target, fault.is_some())
}

/// Merging can make the label wider and cause another collision on the left.
pub fn annotations(
    events: &[Event<'_>],
    left: f64,
    right: f64,
    at: impl Fn(u64) -> f64,
    measure: impl Fn(&str) -> f64,
) -> Vec<Annotation> {
    let mut labels: Vec<Annotation> = Vec::new();
    let mut end = 0;
    for sample in events.chunk_by(|(a, _), (b, _)| a.ms == b.ms) {
        let mut first = end;
        end += sample.len();
        loop {
            let members = first..end;
            let (label, target, fault) = summary(&events[members.clone()]);
            let width = measure(&label).min(right - left);
            let middle = (at(events[first].0.ms) + at(events[end - 1].0.ms)) / 2.;
            let x = (middle - width / 2.).clamp(left, (right - width).max(left));
            if let Some(prev) = labels.pop_if(|prev| prev.right + 12. > x) {
                first = prev.members.start;
                continue;
            }
            labels.push(Annotation {
                left: x,
                right: x + width,
                label,
                target,
                fault,
                members,
            });
            break;
        }
    }
    labels
}

pub struct EventList {
    pub list: gtk::ListBox,
    pub selected: Cell<Option<EventId>>,
    ids: RefCell<Vec<EventId>>,
}

impl EventList {
    pub fn new(plot: &gtk::DrawingArea) -> Rc<Self> {
        let list = gtk::ListBox::builder()
            .selection_mode(gtk::SelectionMode::Single)
            .css_classes(["navigation-sidebar"])
            .build();
        list.set_placeholder(Some(&gtk::Label::new(Some("No Events"))));
        list.update_property(&[gtk::accessible::Property::Label("Power Events")]);
        let this = Rc::new(Self {
            list,
            selected: Cell::default(),
            ids: RefCell::default(),
        });
        let weak = Rc::downgrade(&this);
        let plot = plot.downgrade();
        this.list.connect_row_selected(move |_, row| {
            if let (Some(this), Some(row), Some(plot)) = (weak.upgrade(), row, plot.upgrade()) {
                this.selected
                    .set(this.ids.borrow().get(row.index() as usize).copied());
                plot.queue_draw();
            }
        });
        this
    }

    pub fn show(&self, recording: &Recording) {
        let events = recording.events();
        if self.ids.borrow().iter().eq(events.iter().map(|(id, _)| id)) {
            return;
        }
        while let Some(row) = self.list.row_at_index(0) {
            self.list.remove(&row);
        }
        self.ids.replace(events.iter().map(|(id, _)| *id).collect());
        for (id, event) in events {
            let time = chrono::DateTime::from_timestamp_millis(id.ms as i64).unwrap_or_default();
            let local = gtk::glib::DateTime::from_unix_local(time.timestamp())
                .and_then(|t| t.format("%H:%M:%S"))
                .map(|s| format!("{s}.{:03}", time.timestamp_subsec_millis()))
                .unwrap_or_else(|_| time.to_rfc3339());
            let row = adw::ActionRow::builder()
                .use_markup(false)
                .title(&event.label)
                .subtitle(local)
                .tooltip_text(time.to_rfc3339())
                .build();
            if event.fault {
                row.add_css_class("error");
            }
            self.list.append(&row);
        }
        if let Some(id) = self.selected.get() {
            self.select(id);
        }
    }

    pub fn select(&self, id: EventId) {
        let Some(i) = self.ids.borrow().iter().position(|key| *key == id) else {
            return;
        };
        let Some(row) = self.list.row_at_index(i as i32) else {
            return;
        };
        self.list.select_row(Some(&row));
        row.add_tick_callback(|row, _| {
            if row.height() == 0 {
                return glib::ControlFlow::Continue;
            }
            if row.is_selected()
                && let Some(viewport) = row
                    .ancestor(gtk::Viewport::static_type())
                    .and_downcast::<gtk::Viewport>()
            {
                viewport.scroll_to(row, None);
            }
            glib::ControlFlow::Break
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contract(mv: u16) -> TimelineEvent {
        TimelineEvent {
            label: "Contract".into(),
            contract_mv: Some(mv),
            fault: false,
            observed: false,
        }
    }

    #[test]
    fn zoom_separates_contracts_but_never_splits_a_sample() {
        let low = contract(5000);
        let high = contract(15000);
        let fault = TimelineEvent {
            label: "Overcurrent".into(),
            contract_mv: None,
            fault: true,
            observed: true,
        };
        let events = [
            (EventId { ms: 0, index: 0 }, &low),
            (EventId { ms: 5, index: 0 }, &high),
            (EventId { ms: 10, index: 0 }, &low),
            (EventId { ms: 10, index: 1 }, &fault),
        ];
        let layout = |count, zoom| {
            annotations(
                &events[..count],
                0.,
                500.,
                |ms| ms as f64 * zoom,
                |label| label.chars().count() as f64 * 7.,
            )
        };
        let start = TimelineEvent {
            label: "Power enabled".into(),
            fault: false,
            ..fault.clone()
        };
        let mixed = [
            (EventId { ms: 0, index: 0 }, &start),
            (EventId { ms: 0, index: 1 }, &low),
            events[1],
            events[2],
        ];
        let (label, target, _) = summary(&mixed);
        assert_eq!(label, "PD 5 → 15 → 5 V +1");
        assert_eq!(target, mixed[1].0);
        assert_eq!(layout(1, 5.)[0].label, "5 V contract");
        assert_eq!(layout(3, 5.)[0].label, "PD 5 → 15 → 5 V");
        let together = layout(4, 5.);
        assert_eq!(together.len(), 1);
        assert_eq!(together[0].label, "Overcurrent +3");
        assert_eq!(together[0].target, events[3].0);
        let apart = layout(4, 50.);
        assert_eq!(apart.len(), 3);
        assert_eq!(apart[2].label, "Overcurrent +1");
        assert_eq!(apart[2].target, events[3].0);
        assert!(apart.windows(2).all(|pair| pair[0].right < pair[1].left));
        assert!(apart[0].left >= 0. && apart[2].right <= 500.);
    }
}
