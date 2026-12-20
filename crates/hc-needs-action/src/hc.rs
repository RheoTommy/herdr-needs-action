//! Runs `hc` to subscribe to terminal events and update review labels.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use anyhow::{Context, Result, bail};

pub struct Hc {
    bin: PathBuf,
}

impl Hc {
    pub fn new(bin: PathBuf) -> Self {
        Self { bin }
    }

    pub fn spawn_events(&self) -> Result<Child> {
        let mut command = Command::new(&self.bin);
        command
            .args(["events", "--json"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit());
        command
            .spawn()
            .with_context(|| format!("cannot start `{}` events", self.bin.display()))
    }

    pub fn set_label(&self, terminal: &str, key: &str, marked: bool) -> Result<()> {
        let assignment = if marked {
            format!("{key}=1")
        } else {
            format!("{key}=")
        };
        let mut command = Command::new(&self.bin);
        command.args(["label", terminal, &assignment]);
        let output = command
            .output()
            .with_context(|| format!("cannot run `{}` label", self.bin.display()))?;
        if !output.status.success() {
            bail!(
                "{:?} failed with {}: {}",
                command,
                output.status,
                String::from_utf8_lossy(&output.stderr).trim()
            );
        }
        Ok(())
    }
}
