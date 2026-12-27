//! What agents did on this phone, for its user: when, who, which action, on what and how it ended.
//! A command is kept as it was run; what was typed, read, written or put out never is. It stays in one
//! file here and holds the last [KEPT] calls.

use crate::{McpCaller, remote_store::replace_file};
use contract::{
    AndroidCall, AndroidIntentInput, AndroidLaunchInput, AndroidPackageInput, CommandCall,
    ErrorCode, FileTarget, FilesystemArchiveInput, FilesystemCall, FilesystemManageInput,
    FilesystemWriteInput, PublicPayload, ReadSource, RunAs, VisualCall, VisualSecondScreenInput,
};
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
const SUBJECT_CHARS: usize = 4_000;
const LINE_CHARS: usize = 200;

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
    /// Which of the things the operation can do, where its name leaves that open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    step: Option<String>,
    /// The command, file or app it was about.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    subject: Option<String>,
    outcome: ActivityOutcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    command: Option<CommandEnd>,
    /// By which one call is asked for; versions up to 0.9.7 wrote none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<String>,
    /// The Task that the call started, which tells how the work itself ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    task_id: Option<String>,
}

/// How a command ended that was waited for.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub(crate) struct CommandEnd {
    pub(crate) run_as: RunAs,
    /// None for a command that was ended by a signal, as one at its deadline is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) exit_code: Option<i32>,
    pub(crate) timed_out: bool,
    pub(crate) duration_ms: u64,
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

    pub(crate) fn command_ended(&mut self, end: CommandEnd) {
        self.activity.command = Some(end);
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
    call: &PublicPayload,
    id: &str,
) -> ActivityEntry<'a> {
    let (step, subject) = about(call);
    ActivityEntry {
        log,
        activity: Activity {
            at_epoch_ms: now_ms(),
            agent: caller.agent.as_deref().map(str::to_owned),
            operation: operation.to_owned(),
            step: step.map(str::to_owned),
            subject: subject.map(|subject| shortened(&subject, SUBJECT_CHARS)),
            outcome: ActivityOutcome::Unknown,
            command: None,
            id: Some(id.to_owned()),
            task_id: None,
        },
    }
}

fn about(call: &PublicPayload) -> (Option<&'static str>, Option<String>) {
    match call {
        PublicPayload::Command {
            call: CommandCall::Run(input),
        } => (None, Some(input.command.clone())),
        PublicPayload::Filesystem { call } => {
            let step = match call {
                FilesystemCall::Manage(input) => Some(match input {
                    FilesystemManageInput::Mkdir { .. } => "mkdir",
                    FilesystemManageInput::Copy { .. } => "copy",
                    FilesystemManageInput::Move { .. } => "move",
                    FilesystemManageInput::Delete { .. } => "delete",
                }),
                _ => None,
            };
            (step, files(call))
        }
        PublicPayload::Android { call } => match call {
            AndroidCall::Package(input) => match input {
                AndroidPackageInput::Inspect { package_name } => (None, Some(package_name.clone())),
                AndroidPackageInput::List { query, .. } => (Some("list"), query.clone()),
                AndroidPackageInput::ForceStop { package_name } => {
                    (Some("force_stop"), Some(package_name.clone()))
                }
                AndroidPackageInput::Install { path } => (Some("install"), Some(path.clone())),
            },
            AndroidCall::Launch(
                AndroidLaunchInput::Package { package_name, .. }
                | AndroidLaunchInput::Component { package_name, .. },
            )
            | AndroidCall::Intent(AndroidIntentInput::ExplicitActivity { package_name, .. }) => {
                (None, Some(package_name.clone()))
            }
            // Only the app: a link can carry credentials.
            AndroidCall::Intent(AndroidIntentInput::View { package_name, .. }) => {
                (None, package_name.clone())
            }
            AndroidCall::Clipboard(_) | AndroidCall::Notification(_) => (None, None),
        },
        PublicPayload::Visual {
            call: VisualCall::SecondScreen(VisualSecondScreenInput::Open { package_name, .. }),
        } => (None, Some(package_name.clone())),
        _ => (None, None),
    }
}

/// The files a call is about. A download is named by its file, because an address can carry
/// credentials.
pub(crate) fn files(call: &FilesystemCall) -> Option<String> {
    let both = |from: &FileTarget, to: &FileTarget| format!("{} → {}", from.value, to.value);
    Some(match call {
        FilesystemCall::Inspect(input) => input.target.value.clone(),
        FilesystemCall::Read(input) => match &input.source {
            ReadSource::Target { target } => target.value.clone(),
            ReadSource::DataRef { .. } => return None,
        },
        FilesystemCall::Write(
            FilesystemWriteInput::Create { target, .. }
            | FilesystemWriteInput::Replace { target, .. }
            | FilesystemWriteInput::Edit { target, .. },
        )
        | FilesystemCall::Manage(
            FilesystemManageInput::Mkdir { target, .. }
            | FilesystemManageInput::Delete { target, .. },
        )
        | FilesystemCall::Archive(FilesystemArchiveInput::List { target, .. }) => {
            target.value.clone()
        }
        FilesystemCall::Manage(
            FilesystemManageInput::Copy {
                source,
                destination,
                ..
            }
            | FilesystemManageInput::Move {
                source,
                destination,
                ..
            },
        ) => both(source, destination),
        FilesystemCall::Archive(FilesystemArchiveInput::Extract {
            target,
            destination,
            ..
        }) => both(target, destination),
        FilesystemCall::Archive(FilesystemArchiveInput::Create { destination, .. }) => {
            destination.value.clone()
        }
        FilesystemCall::Download(input) => input.destination.value.clone(),
    })
}

/// A subject as a list shows it.
pub(crate) fn line(subject: &str) -> String {
    let line = subject.split_whitespace().collect::<Vec<_>>().join(" ");
    shortened(&line, LINE_CHARS)
}

fn shortened(text: &str, chars: usize) -> String {
    match text.char_indices().nth(chars) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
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

    /// The newest first, by when they began: a call is recorded as it ends. Each names its subject in
    /// one [line], because this is read over and over; [Self::entry] has the whole.
    pub(crate) fn recent(&self) -> Result<Recorded, DomainError> {
        let _lines = self.lines();
        let recorded = self.read().map_err(|error| failed(&error))?;
        let mut entries = newest(&recorded);
        for entry in &mut entries {
            entry.subject = entry.subject.as_deref().map(line);
        }
        Ok(Recorded {
            entries,
            cleared_at_epoch_ms: cleared(&recorded).map(|mark| mark.cleared_at_epoch_ms),
        })
    }

    /// One call with its whole subject, or none once it is no longer kept.
    pub(crate) fn entry(&self, id: &str) -> Result<Option<Activity>, DomainError> {
        let _lines = self.lines();
        let recorded = self.read().map_err(|error| failed(&error))?;
        Ok(newest(&recorded)
            .into_iter()
            .find(|activity| activity.id.as_deref() == Some(id)))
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

    fn payload(call: serde_json::Value) -> PublicPayload {
        serde_json::from_value(call).unwrap()
    }

    fn begin<'a>(
        log: Option<&'a ActivityLog>,
        caller: &McpCaller,
        operation: &str,
    ) -> ActivityEntry<'a> {
        let call = payload(serde_json::json!({"tool": "context", "action": "status", "input": {}}));
        super::begin(log, caller, operation, &call, "id")
    }

    #[test]
    fn a_call_tells_what_it_was_about_and_nothing_it_carried() {
        for (tool, action, input, step, subject) in [
            (
                "command",
                "run",
                r#"{"command":"id\n-u","run_as":"root","stdin":"secret"}"#,
                None,
                Some("id\n-u"),
            ),
            (
                "filesystem",
                "manage",
                r#"{"operation":"move","source":{"type":"path","value":"/a"},"destination":{"type":"path","value":"/b"}}"#,
                Some("move"),
                Some("/a → /b"),
            ),
            (
                "filesystem",
                "download",
                r#"{"url":"https://example.com/?key=secret","destination":{"type":"path","value":"/c"}}"#,
                None,
                Some("/c"),
            ),
            (
                "android",
                "package",
                r#"{"operation":"force_stop","package_name":"com.example"}"#,
                Some("force_stop"),
                Some("com.example"),
            ),
            (
                "android",
                "intent",
                r#"{"operation":"view","data_uri":"https://example.com/?key=secret"}"#,
                None,
                None,
            ),
            (
                "android",
                "clipboard",
                r#"{"operation":"write","text":"secret"}"#,
                None,
                None,
            ),
        ] {
            let input: serde_json::Value = serde_json::from_str(input).unwrap();
            let call = payload(serde_json::json!({"tool": tool, "action": action, "input": input}));
            assert_eq!(
                about(&call),
                (step, subject.map(str::to_owned)),
                "{tool}.{action}"
            );
        }
    }

    #[test]
    fn a_list_names_a_long_command_in_one_line_and_its_entry_has_the_whole() {
        let base =
            std::env::temp_dir().join(format!("droidbridge-activity-whole-{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();
        let log = ActivityLog::new(&base);
        let command = format!("echo\n{}", "é".repeat(SUBJECT_CHARS - 5));
        for (id, command) in [("whole", command.clone()), ("cut", format!("{command}x"))] {
            let call = payload(serde_json::json!(
                {"tool": "command", "action": "run", "input": {"command": command, "run_as": "root"}}
            ));
            drop(super::begin(
                Some(&log),
                &McpCaller::CHATGPT_TUNNEL,
                "command.run",
                &call,
                id,
            ));
        }
        let subject = |id: &str| log.entry(id).unwrap().unwrap().subject.unwrap();
        assert_eq!(subject("whole"), command);
        assert_eq!(subject("cut"), format!("{command}…"));
        assert_eq!(log.entry("other").unwrap(), None);
        let listed = log.recent().unwrap().entries[0].subject.clone().unwrap();
        assert!(listed.starts_with("echo é") && listed.ends_with('…'));
        assert_eq!(listed.chars().count(), LINE_CHARS + 1);
        fs::remove_dir_all(&base).unwrap();
    }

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
