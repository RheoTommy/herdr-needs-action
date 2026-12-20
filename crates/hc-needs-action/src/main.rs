//! Persistent watcher for `herdr-core` that maintains the `herdr.needs_review`
//! terminal label from OSC 7501 agent status transitions.

mod hc;
mod tracker;

use std::env;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, ExitCode};
use std::thread;
use std::time::Duration;

use anyhow::{Context, Result, bail};

use crate::hc::Hc;
use crate::tracker::{DEFAULT_LABEL_KEY, LabelUpdate, StreamMessage, Tracker, parse_line};

const INITIAL_BACKOFF: Duration = Duration::from_millis(500);
const MAX_BACKOFF: Duration = Duration::from_secs(5);

const USAGE: &str = "\
usage: hc-needs-action [OPTIONS]

Watch `herdr-core` terminal status events and maintain the review label.

Options:
  --hc <PATH>        Path to the `hc` binary (default: $HC_BIN or `hc`)
  --label <KEY>      Terminal label key to maintain (default: herdr.needs_review)
  --include-remote   Also watch terminals on connected remote machines (`machine/t7`)
  -h, --help         Print this help message
  -V, --version      Print version";

struct Args {
    hc_bin: PathBuf,
    label_key: String,
    include_remote: bool,
}

enum Action {
    Run(Args),
    Print(&'static str),
}

/// Ensures the `hc events` child process is terminated if the stream loop exits
/// early (for example on a `missed` reconnect or read error).
struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("hc-needs-action: {e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<()> {
    let args = match parse_args(env::args().skip(1))? {
        Action::Print(text) => {
            println!("{text}");
            return Ok(());
        }
        Action::Run(args) => args,
    };

    let hc = Hc::new(args.hc_bin);
    let mut tracker = Tracker::new(args.label_key, args.include_remote);
    let mut backoff = INITIAL_BACKOFF;

    loop {
        match watch_once(&hc, &mut tracker) {
            Ok(saw_message) => {
                if saw_message {
                    backoff = INITIAL_BACKOFF;
                }
            }
            Err(e) => {
                eprintln!("hc-needs-action: {e:#}");
            }
        }
        thread::sleep(backoff);
        backoff = (backoff * 2).min(MAX_BACKOFF);
    }
}

fn watch_once(hc: &Hc, tracker: &mut Tracker) -> Result<bool> {
    let mut child = ChildGuard(hc.spawn_events()?);
    let stdout = child
        .0
        .stdout
        .take()
        .context("hc events child has no stdout")?;
    let reader = BufReader::new(stdout);
    let mut saw_message = false;

    for line in reader.lines() {
        let line = line.context("failed reading hc events stream")?;
        if line.trim().is_empty() {
            continue;
        }
        let message = match parse_line(&line) {
            Ok(msg) => msg,
            Err(e) => {
                eprintln!("hc-needs-action: ignoring unparseable event line: {e:#}");
                continue;
            }
        };
        saw_message = true;

        match message {
            StreamMessage::Snapshot(snap) | StreamMessage::Missed(Some(snap)) => {
                for update in tracker.apply_snapshot(snap) {
                    apply_label_update(hc, tracker, update);
                }
            }
            StreamMessage::Event(event) => {
                if let Some(update) = tracker.apply_event(event) {
                    apply_label_update(hc, tracker, update);
                }
            }
            StreamMessage::Missed(None) => {
                // Reconnect to obtain a fresh snapshot when `missed` carries none.
                break;
            }
            StreamMessage::Heartbeat | StreamMessage::Other => {}
        }
    }

    Ok(saw_message)
}

fn apply_label_update(hc: &Hc, tracker: &mut Tracker, update: LabelUpdate) {
    if let Err(e) = hc.set_label(&update.terminal, tracker.label_key(), update.marked) {
        eprintln!(
            "hc-needs-action: failed to update {} on {}: {e:#}",
            tracker.label_key(),
            update.terminal
        );
        tracker.rollback(&update);
    }
}

fn parse_args<I>(mut args: I) -> Result<Action>
where
    I: Iterator<Item = String>,
{
    let mut hc_bin = env::var_os("HC_BIN")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("hc"));
    let mut label_key = DEFAULT_LABEL_KEY.to_owned();
    let mut include_remote = false;

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => return Ok(Action::Print(USAGE)),
            "-V" | "--version" => {
                return Ok(Action::Print(concat!(
                    env!("CARGO_PKG_NAME"),
                    " ",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            "--hc" => {
                let value = args.next().context("--hc requires a path")?;
                hc_bin = PathBuf::from(value);
            }
            "--label" => {
                let value = args.next().context("--label requires a key")?;
                if value.is_empty() || value.contains('=') {
                    bail!("invalid label key `{value}`");
                }
                label_key = value;
            }
            "--include-remote" => {
                include_remote = true;
            }
            other => bail!("unexpected argument `{other}`\n\n{USAGE}"),
        }
    }

    Ok(Action::Run(Args {
        hc_bin,
        label_key,
        include_remote,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_cli_flags() {
        let Action::Run(args) = parse_args(
            [
                "--hc",
                "/nix/store/hc",
                "--label",
                "custom.flag",
                "--include-remote",
            ]
            .into_iter()
            .map(str::to_owned),
        )
        .unwrap() else {
            panic!("expected Run");
        };
        assert_eq!(args.hc_bin, PathBuf::from("/nix/store/hc"));
        assert_eq!(args.label_key, "custom.flag");
        assert!(args.include_remote);
    }

    #[test]
    fn rejects_invalid_label_key() {
        assert!(parse_args(["--label", "a=b"].into_iter().map(str::to_owned)).is_err());
        assert!(parse_args(["--label", ""].into_iter().map(str::to_owned)).is_err());
    }
}
