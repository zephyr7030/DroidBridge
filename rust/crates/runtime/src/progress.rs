//! What the Tasks that run now have done so far. It lives as long as their execution; the outcome
//! has its own place in the Task.

use contract::{TaskProgress, UuidV4};
use std::{
    collections::BTreeMap,
    sync::{Mutex, MutexGuard, PoisonError},
};

/// How much of a command's newest output is kept.
const OUTPUT_TAIL_BYTES: usize = 2_000;

enum Progress {
    Transfer { received: u64, total: Option<u64> },
    Output(Vec<u8>),
}

static RUNNING: Mutex<BTreeMap<String, Progress>> = Mutex::new(BTreeMap::new());

fn running() -> MutexGuard<'static, BTreeMap<String, Progress>> {
    RUNNING.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Keeps the progress of one execution until it is dropped.
pub(crate) struct Tracked(String);

impl Tracked {
    pub(crate) fn command(execution_id: &UuidV4) -> Self {
        running().insert(
            execution_id.as_str().to_owned(),
            Progress::Output(Vec::new()),
        );
        Self(execution_id.as_str().to_owned())
    }

    pub(crate) fn transfer(execution_id: &UuidV4) -> Self {
        Self(execution_id.as_str().to_owned())
    }

    pub(crate) fn received(&self, received: u64, total: Option<u64>) {
        running().insert(self.0.clone(), Progress::Transfer { received, total });
    }
}

impl Drop for Tracked {
    fn drop(&mut self) {
        running().remove(&self.0);
    }
}

/// Takes what a command has just written to either stream. A command nobody follows keeps none.
pub fn command_output(execution_id: &str, bytes: &[u8]) {
    let mut running = running();
    let Some(Progress::Output(tail)) = running.get_mut(execution_id) else {
        return;
    };
    tail.extend_from_slice(bytes);
    let excess = tail.len().saturating_sub(OUTPUT_TAIL_BYTES);
    tail.drain(..excess);
}

pub(crate) fn of(execution_id: &UuidV4) -> Option<TaskProgress> {
    Some(match running().get(execution_id.as_str())? {
        Progress::Transfer { received, total } => TaskProgress {
            received_bytes: Some(*received),
            total_bytes: *total,
            output: None,
        },
        Progress::Output(tail) if tail.is_empty() => return None,
        Progress::Output(tail) => TaskProgress {
            received_bytes: None,
            total_bytes: None,
            output: Some(whole_text(tail)),
        },
    })
}

/// The tail may begin and end inside a character.
fn whole_text(tail: &[u8]) -> String {
    let start = tail
        .iter()
        .take(3)
        .take_while(|byte| **byte & 0b1100_0000 == 0b1000_0000)
        .count();
    let tail = &tail[start..];
    String::from_utf8_lossy(&tail[..crate::filesystem::whole_characters(tail)]).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_running_command_tells_its_newest_output_and_nothing_after_its_end() {
        let id = UuidV4::parse("77000000-0000-4000-8000-000000000001".to_owned()).unwrap();
        command_output(id.as_str(), b"nobody follows it");
        let tracked = Tracked::command(&id);
        assert_eq!(of(&id), None);
        command_output(id.as_str(), "进度".repeat(1_000).as_bytes());
        command_output(id.as_str(), &"度".as_bytes()[..2]);
        let output = of(&id).unwrap().output.unwrap();
        assert!(output.len() > 1_900 && output.len() <= OUTPUT_TAIL_BYTES);
        assert!(output.chars().all(|character| "进度".contains(character)));
        drop(tracked);
        assert_eq!(of(&id), None);
    }
}
