//! Translates `hc events --json` lines into `needs_action::Pane` transitions
//! and `herdr.needs_review` label updates.

use std::collections::BTreeMap;

use anyhow::{Context, Result};
use needs_action::{Activity, Pane};
use serde::Deserialize;
use serde_json::Value;

/// Terminal label synced across `herdr-core` clients.
pub const DEFAULT_LABEL_KEY: &str = "herdr.needs_review";

pub type Labels = BTreeMap<String, String>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LabelUpdate {
    pub terminal: String,
    pub marked: bool,
    /// State to restore if writing the label back to `herdr-core` fails.
    pub previous: Option<Tracked>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Tracked {
    pub created_ms: u64,
    pub pane: Pane,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Snapshot {
    pub seq: u64,
    #[serde(default)]
    pub terminals: Vec<Terminal>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Terminal {
    pub address: String,
    pub state: String,
    #[serde(default)]
    pub created_ms: u64,
    #[serde(default)]
    pub labels: Labels,
    #[serde(default)]
    pub status: Option<Status>,
}

#[derive(Debug, Deserialize, PartialEq, Eq)]
pub struct Status {
    pub state: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Event {
    pub seq: u64,
    pub terminal: String,
    pub kind: EventKind,
}

#[derive(Debug, PartialEq, Eq)]
pub enum EventKind {
    Created(Terminal),
    Status(Option<Status>),
    Labels(Labels),
    Finished,
    Removed,
    Ignored,
}

#[derive(Debug, PartialEq, Eq)]
pub enum StreamMessage {
    Snapshot(Snapshot),
    Event(Event),
    /// Sent when a subscriber falls behind; carries a fresh snapshot when
    /// included inline, or `None` to request a reconnect.
    Missed(Option<Snapshot>),
    Heartbeat,
    Other,
}

/// Maps an OSC 7501 `status.state` to domain activity.
///
/// `error` maps to `Resting` so a turn that stopped on an error gets marked as
/// needing review and keeps the mark if the agent later returns to `idle`.
pub fn activity(state: &str) -> Option<Activity> {
    match state {
        "working" => Some(Activity::Working),
        "blocked" => Some(Activity::Waiting),
        "idle" | "done" | "error" => Some(Activity::Resting),
        _ => None,
    }
}

pub fn parse_line(line: &str) -> Result<StreamMessage> {
    let raw: Value = serde_json::from_str(line).context("cannot parse JSON line from hc events")?;
    let Some(obj) = raw.as_object() else {
        return Ok(StreamMessage::Other);
    };

    if let Some(method) = obj.get("method").and_then(Value::as_str) {
        return match method {
            "heartbeat" => Ok(StreamMessage::Heartbeat),
            "missed" => {
                let snapshot = obj
                    .get("params")
                    .and_then(|p| serde_json::from_value::<Snapshot>(p.clone()).ok());
                Ok(StreamMessage::Missed(snapshot))
            }
            "event" => {
                let params = obj
                    .get("params")
                    .cloned()
                    .context("event notification is missing `params`")?;
                match parse_event(params)? {
                    Some(event) => Ok(StreamMessage::Event(event)),
                    None => Ok(StreamMessage::Other),
                }
            }
            _ => Ok(StreamMessage::Other),
        };
    }

    if obj.contains_key("terminals") && obj.contains_key("seq") {
        let snapshot: Snapshot =
            serde_json::from_value(raw).context("cannot parse hc events snapshot")?;
        return Ok(StreamMessage::Snapshot(snapshot));
    }

    Ok(StreamMessage::Other)
}

fn parse_event(params: Value) -> Result<Option<Event>> {
    #[derive(Deserialize)]
    struct RawEvent {
        seq: u64,
        #[serde(default)]
        terminal: Option<String>,
        #[serde(rename = "type")]
        event_type: String,
        #[serde(default)]
        data: Value,
    }
    #[derive(Deserialize)]
    struct StatusData {
        #[serde(default)]
        status: Option<Status>,
    }
    #[derive(Deserialize)]
    struct LabelsData {
        #[serde(default)]
        labels: Labels,
    }

    let raw: RawEvent = serde_json::from_value(params).context("cannot parse event params")?;
    let Some(terminal) = raw.terminal else {
        // Non-terminal events (such as `doc`) carry no `terminal` field.
        return Ok(None);
    };
    let kind = match raw.event_type.as_str() {
        "created" => EventKind::Created(
            serde_json::from_value(raw.data).context("cannot parse `created` event data")?,
        ),
        "status" => {
            let data: StatusData =
                serde_json::from_value(raw.data).context("cannot parse `status` event data")?;
            EventKind::Status(data.status)
        }
        "labels" => {
            let data: LabelsData =
                serde_json::from_value(raw.data).context("cannot parse `labels` event data")?;
            EventKind::Labels(data.labels)
        }
        "finished" => EventKind::Finished,
        "removed" => EventKind::Removed,
        _ => EventKind::Ignored,
    };

    Ok(Some(Event {
        seq: raw.seq,
        terminal,
        kind,
    }))
}

pub struct Tracker {
    label_key: String,
    include_remote: bool,
    panes: BTreeMap<String, Tracked>,
    last_seq: u64,
}

impl Tracker {
    pub fn new(label_key: String, include_remote: bool) -> Self {
        Self {
            label_key,
            include_remote,
            panes: BTreeMap::new(),
            last_seq: 0,
        }
    }

    pub fn label_key(&self) -> &str {
        &self.label_key
    }

    fn tracks(&self, address: &str) -> bool {
        self.include_remote || !address.contains('/')
    }

    fn is_marked(&self, labels: &Labels) -> bool {
        labels.get(&self.label_key).is_some_and(|v| !v.is_empty())
    }

    /// Reconciles tracked terminals against a full snapshot (initial subscribe,
    /// reconnect, or `missed`).
    ///
    /// For a terminal already tracked with the same `created_ms`, the last
    /// known activity is preserved across the gap so a `working -> done/idle`
    /// transition that happened during a restart is still marked, while any
    /// manual label change in the snapshot is respected.
    pub fn apply_snapshot(&mut self, snapshot: Snapshot) -> Vec<LabelUpdate> {
        self.last_seq = snapshot.seq;
        let mut next = BTreeMap::new();
        let mut updates = Vec::new();

        for terminal in snapshot.terminals {
            if terminal.state != "live" || !self.tracks(&terminal.address) {
                continue;
            }
            let snap_marked = self.is_marked(&terminal.labels);
            let snap_activity = terminal.status.as_ref().and_then(|s| activity(&s.state));

            let tracked = match self.panes.get(&terminal.address).copied() {
                Some(prev) if prev.created_ms == terminal.created_ms => {
                    let before = Pane {
                        marked: snap_marked,
                        last: prev.pane.last,
                    };
                    let after = match snap_activity {
                        Some(act) if Some(act) != before.last => before.observe(act),
                        _ => before,
                    };
                    if after.marked != snap_marked {
                        updates.push(LabelUpdate {
                            terminal: terminal.address.clone(),
                            marked: after.marked,
                            previous: Some(Tracked {
                                created_ms: terminal.created_ms,
                                pane: before,
                            }),
                        });
                    }
                    Tracked {
                        created_ms: terminal.created_ms,
                        pane: after,
                    }
                }
                _ => Tracked {
                    created_ms: terminal.created_ms,
                    pane: Pane {
                        marked: snap_marked,
                        last: snap_activity,
                    },
                },
            };

            next.insert(terminal.address, tracked);
        }

        self.panes = next;
        updates
    }

    pub fn apply_event(&mut self, event: Event) -> Option<LabelUpdate> {
        if event.seq <= self.last_seq {
            return None;
        }
        self.last_seq = event.seq;

        if !self.tracks(&event.terminal) {
            return None;
        }

        match event.kind {
            EventKind::Created(terminal) => {
                if terminal.state != "live" {
                    self.panes.remove(&event.terminal);
                    return None;
                }
                let pane = Pane {
                    marked: self.is_marked(&terminal.labels),
                    last: terminal.status.as_ref().and_then(|s| activity(&s.state)),
                };
                self.panes.insert(
                    event.terminal,
                    Tracked {
                        created_ms: terminal.created_ms,
                        pane,
                    },
                );
                None
            }
            EventKind::Status(status) => {
                let act = status.as_ref().and_then(|s| activity(&s.state))?;
                let previous = self.panes.get(&event.terminal).copied();
                let entry = self.panes.entry(event.terminal.clone()).or_insert(Tracked {
                    created_ms: 0,
                    pane: Pane::default(),
                });
                let before = entry.pane;
                let after = before.observe(act);
                entry.pane = after;
                (before.marked != after.marked).then_some(LabelUpdate {
                    terminal: event.terminal,
                    marked: after.marked,
                    previous,
                })
            }
            EventKind::Labels(labels) => {
                let marked = self.is_marked(&labels);
                if let Some(entry) = self.panes.get_mut(&event.terminal) {
                    entry.pane.marked = marked;
                }
                None
            }
            EventKind::Finished | EventKind::Removed => {
                self.panes.remove(&event.terminal);
                None
            }
            EventKind::Ignored => None,
        }
    }

    /// Restores the state from before a failed `hc label` write so a subsequent
    /// event or reconnect snapshot can retry the transition.
    pub fn rollback(&mut self, update: &LabelUpdate) {
        match update.previous {
            Some(prev) => {
                self.panes.insert(update.terminal.clone(), prev);
            }
            None => {
                self.panes.remove(&update.terminal);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn status_line(seq: u64, terminal: &str, state: Option<&str>) -> String {
        let status = match state {
            Some(s) => format!(r#"{{"app":"claude","state":"{s}"}}"#),
            None => "null".to_owned(),
        };
        format!(
            r#"{{"jsonrpc":"2.0","method":"event","params":{{"data":{{"records":{{}},"reported":true,"status":{status},"status_ms":1}},"seq":{seq},"terminal":"{terminal}","type":"status"}}}}"#
        )
    }

    fn labels_line(seq: u64, terminal: &str, marked: bool) -> String {
        let labels = if marked {
            r#"{"herdr.needs_review":"1"}"#
        } else {
            "{}"
        };
        format!(
            r#"{{"jsonrpc":"2.0","method":"event","params":{{"data":{{"labels":{labels}}},"seq":{seq},"terminal":"{terminal}","type":"labels"}}}}"#
        )
    }

    fn created_line(seq: u64, terminal: &str, created_ms: u64) -> String {
        format!(
            r#"{{"jsonrpc":"2.0","method":"event","params":{{"data":{{"address":"{terminal}","created_ms":{created_ms},"labels":{{}},"state":"live","status":null}},"seq":{seq},"terminal":"{terminal}","type":"created"}}}}"#
        )
    }

    fn apply(tracker: &mut Tracker, line: &str) -> Vec<LabelUpdate> {
        match parse_line(line).unwrap() {
            StreamMessage::Snapshot(snap) | StreamMessage::Missed(Some(snap)) => {
                tracker.apply_snapshot(snap)
            }
            StreamMessage::Event(ev) => tracker.apply_event(ev).into_iter().collect(),
            StreamMessage::Heartbeat | StreamMessage::Other | StreamMessage::Missed(None) => {
                Vec::new()
            }
        }
    }

    fn tracker() -> Tracker {
        Tracker::new(DEFAULT_LABEL_KEY.to_owned(), false)
    }

    #[test]
    fn parses_real_hc_events_lines() {
        assert!(matches!(
            parse_line(r#"{"channel":null,"seq":0,"terminals":[]}"#).unwrap(),
            StreamMessage::Snapshot(Snapshot { seq: 0, terminals }) if terminals.is_empty()
        ));
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","method":"heartbeat","params":{}}"#).unwrap(),
            StreamMessage::Heartbeat
        );
        assert!(matches!(
            parse_line(&status_line(2, "t1", Some("working"))).unwrap(),
            StreamMessage::Event(Event {
                seq: 2,
                terminal,
                kind: EventKind::Status(Some(Status { state })),
            }) if terminal == "t1" && state == "working"
        ));
        assert!(matches!(
            parse_line(r#"{"jsonrpc":"2.0","method":"missed","params":{"seq":5,"terminals":[]}}"#)
                .unwrap(),
            StreamMessage::Missed(Some(Snapshot { seq: 5, .. }))
        ));
        assert_eq!(
            parse_line(r#"{"jsonrpc":"2.0","method":"missed","params":{}}"#).unwrap(),
            StreamMessage::Missed(None)
        );
        assert_eq!(
            parse_line(
                r#"{"jsonrpc":"2.0","method":"event","params":{"seq":6,"type":"doc","data":{"name":"herdr.window"}}}"#
            )
            .unwrap(),
            StreamMessage::Other
        );
    }

    #[test]
    fn working_to_done_and_idle_marks_and_keeps_mark() {
        let mut t = tracker();
        assert!(apply(&mut t, r#"{"channel":null,"seq":0,"terminals":[]}"#).is_empty());
        assert!(apply(&mut t, &created_line(1, "t1", 100)).is_empty());
        assert!(apply(&mut t, &status_line(2, "t1", Some("idle"))).is_empty());
        assert!(apply(&mut t, &status_line(3, "t1", Some("working"))).is_empty());

        let updates = apply(&mut t, &status_line(4, "t1", Some("done")));
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].terminal, "t1");
        assert!(updates[0].marked);

        // Echoed labels event and viewing (done -> idle) do not clear or re-write.
        assert!(apply(&mut t, &labels_line(5, "t1", true)).is_empty());
        assert!(apply(&mut t, &status_line(6, "t1", Some("idle"))).is_empty());

        // Starting a new turn clears the mark.
        let updates = apply(&mut t, &status_line(7, "t1", Some("working")));
        assert_eq!(updates.len(), 1);
        assert!(!updates[0].marked);
    }

    #[test]
    fn working_to_error_marks_and_keeps_mark_on_idle() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        apply(&mut t, &status_line(2, "t1", Some("working")));

        let updates = apply(&mut t, &status_line(3, "t1", Some("error")));
        assert_eq!(updates.len(), 1);
        assert!(updates[0].marked);

        // Returning to idle after an error preserves the review mark.
        assert!(apply(&mut t, &status_line(4, "t1", Some("idle"))).is_empty());
        assert!(t.panes["t1"].pane.marked);
    }

    #[test]
    fn blocked_to_idle_does_not_mark() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        apply(&mut t, &status_line(2, "t1", Some("working")));
        assert!(apply(&mut t, &status_line(3, "t1", Some("blocked"))).is_empty());
        assert!(apply(&mut t, &status_line(4, "t1", Some("idle"))).is_empty());
    }

    #[test]
    fn manual_label_toggle_syncs_and_clears_on_next_working() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        apply(&mut t, &status_line(2, "t1", Some("idle")));

        // User manually toggles mark on via Alt+A / hc label.
        assert!(apply(&mut t, &labels_line(3, "t1", true)).is_empty());
        assert!(t.panes["t1"].pane.marked);

        // Staying idle keeps it; starting work clears it.
        assert!(apply(&mut t, &status_line(4, "t1", Some("idle"))).is_empty());
        let updates = apply(&mut t, &status_line(5, "t1", Some("working")));
        assert_eq!(updates.len(), 1);
        assert!(!updates[0].marked);
    }

    #[test]
    fn reconnect_snapshot_catches_missed_completion_and_respects_manual_clear() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        apply(&mut t, &status_line(2, "t1", Some("working")));
        apply(&mut t, &created_line(3, "t2", 200));
        apply(&mut t, &status_line(4, "t2", Some("working")));
        apply(&mut t, &status_line(5, "t2", Some("done")));

        // Reconnect: t1 finished during disconnect (unmarked in snapshot),
        // t2 was manually cleared while staying idle, t3 is brand new and idle.
        let snap = r#"{"channel":null,"seq":10,"terminals":[
            {"address":"t1","created_ms":100,"labels":{},"state":"live","status":{"state":"done"}},
            {"address":"t2","created_ms":200,"labels":{},"state":"live","status":{"state":"idle"}},
            {"address":"t3","created_ms":300,"labels":{},"state":"live","status":{"state":"idle"}}
        ]}"#;
        let updates = apply(&mut t, snap);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].terminal, "t1");
        assert!(updates[0].marked);
        assert!(!t.panes["t2"].pane.marked);
        assert!(!t.panes["t3"].pane.marked);
    }

    #[test]
    fn ignores_stale_seq_and_remote_terminals_by_default() {
        let mut t = tracker();
        apply(&mut t, r#"{"channel":null,"seq":10,"terminals":[]}"#);
        // Stale seq <= 10 is ignored.
        apply(&mut t, &created_line(9, "t1", 100));
        assert!(!t.panes.contains_key("t1"));

        // Remote terminal is ignored when include_remote is false.
        apply(&mut t, &created_line(11, "box/t1", 100));
        apply(&mut t, &status_line(12, "box/t1", Some("working")));
        assert!(apply(&mut t, &status_line(13, "box/t1", Some("done"))).is_empty());
        assert!(!t.panes.contains_key("box/t1"));
    }

    #[test]
    fn rollback_allows_retry_on_reconnect() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        apply(&mut t, &status_line(2, "t1", Some("working")));

        let updates = apply(&mut t, &status_line(3, "t1", Some("done")));
        assert_eq!(updates.len(), 1);
        t.rollback(&updates[0]);

        let snap = r#"{"channel":null,"seq":4,"terminals":[
            {"address":"t1","created_ms":100,"labels":{},"state":"live","status":{"state":"done"}}
        ]}"#;
        let retry = apply(&mut t, snap);
        assert_eq!(retry.len(), 1);
        assert!(retry[0].marked);
    }

    #[test]
    fn finished_and_removed_drop_tracked_terminal() {
        let mut t = tracker();
        apply(&mut t, &created_line(1, "t1", 100));
        assert!(t.panes.contains_key("t1"));
        apply(
            &mut t,
            r#"{"jsonrpc":"2.0","method":"event","params":{"data":{"exit_code":0},"seq":2,"terminal":"t1","type":"finished"}}"#,
        );
        assert!(!t.panes.contains_key("t1"));
    }
}
