//! What the user chose to stop an agent on the main screen with. Both ways can be on together, and
//! both are until the user turns one off.

use crate::remote_store::{read_bounded, write_owner_only};
use domain::DomainError;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

const FILE: &str = "stop_controls.json";
const MAX_BYTES: u64 = 1_024;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct StopChoice {
    /// The window or notification with a Stop button.
    pub button: bool,
    /// Three quick presses of volume-down.
    pub volume_keys: bool,
}

const BOTH: StopChoice = StopChoice {
    button: true,
    volume_keys: true,
};

#[derive(Clone)]
pub struct StopControls {
    base: PathBuf,
}

impl StopControls {
    pub fn new(base: &Path) -> Self {
        Self {
            base: base.to_owned(),
        }
    }

    pub(crate) fn read(&self) -> Result<StopChoice, DomainError> {
        Ok(read_bounded(&self.base.join(FILE), MAX_BYTES)?.unwrap_or(BOTH))
    }

    /// A choice that cannot be read must not leave the user without a way to stop the agent.
    pub fn choice(&self) -> StopChoice {
        self.read().unwrap_or_else(|error| {
            eprintln!("droidbridge: stop controls: {}", error.reason);
            BOTH
        })
    }

    pub(crate) fn write(&self, choice: StopChoice) -> Result<(), DomainError> {
        write_owner_only(&self.base, FILE, &choice)
    }
}
