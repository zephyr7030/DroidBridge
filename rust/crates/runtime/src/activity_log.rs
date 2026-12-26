//! What agents did on this phone, for its user: when, who, which action and how it ended. Never
//! what was typed, read or run. It stays in one file here and holds the last [KEPT] calls.

use crate::{McpCaller, remote_store::replace_file};
use contract::ErrorCode;
use domain::DomainError;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::{self, Write},
    path::{Path, PathBuf},
    sync::{Mutex, MutexGuard, PoisonError},
    time::{SystemTime, UNIX_EPOCH},
};

const FILE: &str = "activity.jsonl";
const KEPT: usize = 500;
/// A call is appended; only a file this long is written anew.
const REWRITTEN_AT: usize = 2 * KEPT;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum ActivityOutcome {
    Completed,
    Failed,
    /// The answer never came, so it may have run.
    Unknown,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct Activity {
    at_epoch_ms: u64,
    /// The name the user approved the agent under; none for Local MCP, which knows no names.
    agent: Option<String>,
    operation: String,
    outcome: ActivityOutcome,
    /// The Task that the call started, which tells how the work itself ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
}

/// The calls, the newest first, and when the user last cleared them. Tasks outlive the log, and those
/// from before are no longer listed with it.
#[derive(Debug, Eq, PartialEq, Serialize)]
pub(crate) struct Recorded {
    entries: Vec<Activity>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cleared_at_epoch_ms: Option<u64>,
}

/// The first line of a log that was cleared.
#[derive(Serialize, Deserialize)]
struct Cleared {
    cleared_at_epoch_ms: u64,
}

pub struct ActivityLog {
    path: PathBuf,
    /// How many lines the file has, once it was read.
    lines: Mutex<Option<usize>>,
}

/// One call under way. It is recorded when this is dropped, so a call its agent gave up is too.
pub(crate) struct ActivityEntry<'a> {
    log: Option<&'a ActivityLog>,
    activity: Activity,
}

impl ActivityEntry<'_> {
    pub(crate) fn ended(&mut self, outcome: ActivityOutcome) {
        self.activity.outcome = outcome;
    }

    pub(crate) fn started(&mut self, task_id: &str) {
        self.activity.task_id = Some(task_id.to_owned());
    }
}

impl Drop for ActivityEntry<'_> {
    fn drop(&mut self) {
        // The call itself was served, so its answer does not depend on this.
        if let Some(log) = self.log
            && let Err(error) = log.append(&self.activity)
        {
            eprintln!("droidbridge: activity was not recorded: {error}");
        }
    }
}

pub(crate) fn begin<'a>(
    log: Option<&'a ActivityLog>,
    caller: &McpCaller,
    operation: &str,
) -> ActivityEntry<'a> {
    ActivityEntry {
        log,
        activity: Activity {
            at_epoch_ms: now_ms(),
            agent: caller.agent.as_deref().map(str::to_owned),
            operation: operation.to_owned(),
            outcome: ActivityOutcome::Unknown,
            task_id: None,
        },
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| {
            u64::try_from(elapsed.as_millis()).unwrap_or(u64::MAX)
        })
}

impl ActivityLog {
    pub fn new(base: &Path) -> Self {
        Self {
            path: base.join(FILE),
            lines: Mutex::new(None),
        }
    }

    /// The newest first, by when they began: a call is recorded as it ends.
    pub(crate) fn recent(&self) -> Result<Recorded, DomainError> {
        let _lines = self.lines();
        let recorded = self.read().map_err(|error| failed(&error))?;
        Ok(Recorded {
            entries: newest(&recorded),
            cleared_at_epoch_ms: cleared(&recorded).map(|mark| mark.cleared_at_epoch_ms),
        })
    }

    pub fn clear(&self) -> Result<(), DomainError> {
        let mut lines = self.lines();
        let mark = Cleared {
            cleared_at_epoch_ms: now_ms(),
        };
        self.replace(Some(&mark), &[])
            .map_err(|error| failed(&error))?;
        *lines = Some(1);
        Ok(())
    }

    fn append(&self, activity: &Activity) -> io::Result<()> {
        let mut lines = self.lines();
        let known = match *lines {
            Some(known) => known,
            None => self.read()?.len(),
        };
        let mut line = serde_json::to_string(activity)?;
        line.push('\n');
        owner_only(fs::OpenOptions::new().append(true).create(true))
            .open(&self.path)?
            .write_all(line.as_bytes())?;
        *lines = Some(known + 1);
        if known + 1 >= REWRITTEN_AT {
            let recorded = self.read()?;
            let (mark, kept) = (cleared(&recorded), newest(&recorded));
            self.replace(mark.as_ref(), &kept)?;
            *lines = Some(kept.len() + usize::from(mark.is_some()));
        }
        Ok(())
    }

    /// Writes the file anew with these calls, given the newest first.
    fn replace(&self, mark: Option<&Cleared>, calls: &[Activity]) -> io::Result<()> {
        let mut text = String::new();
        for line in mark
            .map(serde_json::to_string)
            .into_iter()
            .chain(calls.iter().rev().map(serde_json::to_string))
        {
            text.push_str(&line?);
            text.push('\n');
        }
        let temporary = self.path.with_extension("tmp");
        owner_only(
            fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true),
        )
        .open(&temporary)?
        .write_all(text.as_bytes())?;
        replace_file(&temporary, &self.path)
    }

    fn read(&self) -> io::Result<Vec<String>> {
        match fs::read(&self.path) {
            Ok(bytes) => Ok(String::from_utf8_lossy(&bytes)
                .lines()
                .map(str::to_owned)
                .collect()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(error) => Err(error),
        }
    }

    fn lines(&self) -> MutexGuard<'_, Option<usize>> {
        self.lines.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// The [KEPT] calls that began last, the newest first.
fn newest(recorded: &[String]) -> Vec<Activity> {
    // A line cut short by a power loss is no call.
    let mut calls: Vec<Activity> = recorded
        .iter()
        .rev()
        .filter_map(|line| serde_json::from_str(line).ok())
        .collect();
    calls.sort_by_key(|activity| std::cmp::Reverse(activity.at_epoch_ms));
    calls.truncate(KEPT);
    calls
}

fn cleared(recorded: &[String]) -> Option<Cleared> {
    serde_json::from_str(recorded.first()?).ok()
}

fn failed(error: &io::Error) -> DomainError {
    DomainError::os(ErrorCode::IoError, "the activity log failed", error)
}

#[cfg(unix)]
fn owner_only(options: &mut fs::OpenOptions) -> &mut fs::OpenOptions {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600)
}

#[cfg(not(unix))]
fn owner_only(options: &mut fs::OpenOptions) -> &mut fs::OpenOptions {
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_calls_are_kept_newest_first_until_cleared() {
        let base =
            std::env::temp_dir().join(format!("droidbridge-activity-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let log = ActivityLog::new(&base);
        assert_eq!(log.recent().unwrap().entries, []);
        for index in 0..REWRITTEN_AT + 3 {
            let mut entry = begin(
                Some(&log),
                &McpCaller::CHATGPT_TUNNEL,
                &format!("tool.{index}"),
            );
            if index % 2 == 0 {
                entry.ended(ActivityOutcome::Completed);
            }
        }
        let recent = ActivityLog::new(&base).recent().unwrap();
        assert_eq!(recent.cleared_at_epoch_ms, None);
        let recent = recent.entries;
        assert_eq!(recent.len(), KEPT);
        assert_eq!(recent[0].operation, format!("tool.{}", REWRITTEN_AT + 2));
        assert_eq!(recent[0].agent.as_deref(), Some("ChatGPT"));
        assert_eq!(recent[0].outcome, ActivityOutcome::Completed);
        assert_eq!(recent[1].outcome, ActivityOutcome::Unknown);
        assert_eq!(log.read().unwrap().len(), KEPT + 3);

        let mut started = begin(Some(&log), &McpCaller::CHATGPT_TUNNEL, "command.run");
        started.started("task");
        drop(started);
        assert_eq!(
            log.recent().unwrap().entries[0].task_id.as_deref(),
            Some("task")
        );

        log.clear().unwrap();
        let emptied = log.recent().unwrap();
        assert_eq!(emptied.entries, []);
        assert!(emptied.cleared_at_epoch_ms.is_some());
        drop(begin(Some(&log), &McpCaller::CHATGPT_TUNNEL, "tool.after"));
        assert_eq!(log.recent().unwrap().entries.len(), 1);

        let mut long = begin(Some(&log), &McpCaller::CHATGPT_TUNNEL, "tool.long");
        long.activity.at_epoch_ms = 1;
        drop(long);
        assert_eq!(log.recent().unwrap().entries[1].operation, "tool.long");

        // One that began before all the others does not push a newer one out by ending last.
        for index in 0..KEPT - 1 {
            drop(begin(
                Some(&log),
                &McpCaller::CHATGPT_TUNNEL,
                &format!("tool.{index}"),
            ));
        }
        let mut long = begin(Some(&log), &McpCaller::CHATGPT_TUNNEL, "tool.long");
        long.activity.at_epoch_ms = 1;
        drop(long);
        let recent = log.recent().unwrap();
        assert_eq!(recent.entries.len(), KEPT);
        assert_eq!(recent.entries[KEPT - 1].operation, "tool.after");

        // Written anew, the file still tells when it was cleared.
        for index in 0..KEPT {
            drop(begin(
                Some(&log),
                &McpCaller::CHATGPT_TUNNEL,
                &format!("tool.{index}"),
            ));
        }
        assert!(log.read().unwrap().len() < REWRITTEN_AT);
        let rewritten = ActivityLog::new(&base).recent().unwrap();
        assert_eq!(rewritten.entries.len(), KEPT);
        assert_eq!(rewritten.cleared_at_epoch_ms, emptied.cleared_at_epoch_ms);
        fs::remove_dir_all(&base).unwrap();
    }
}
