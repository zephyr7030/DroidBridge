//! A process that works on a screen for the daemon, run from the frontend APK the module carries. It
//! answers one request at a time: `SecondScreenServer` or `MainScreenInputServer` in `:root-frontend`.

use contract::ErrorCode;
use domain::DomainError;
use runtime::{LocalExecutionClaim, SecondScreenReply};
use serde::Serialize;
use std::{
    io::{Read, Write},
    os::fd::AsRawFd,
    path::PathBuf,
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

/// Longer than the slowest step, which starts an app and waits for it to appear.
const ANSWER_TIMEOUT: Duration = Duration::from_secs(40);
/// How often a request that can be cancelled looks whether it was.
const CANCEL_POLL: Duration = Duration::from_millis(25);
/// How long it may take to give borrowed apps back to the main screen, or to lift a finger.
const LEAVE_TIMEOUT: Duration = Duration::from_secs(5);
const PART_LIMIT: usize = 8 * 1_024 * 1_024;

pub(crate) struct ScreenProcess {
    apk: PathBuf,
    main_class: &'static str,
    arguments: Vec<&'static str>,
    running: Mutex<Option<Running>>,
}

struct Running {
    child: Child,
    requests: Option<ChildStdin>,
    answers: ChildStdout,
}

impl ScreenProcess {
    pub(crate) fn new(
        apk: PathBuf,
        main_class: &'static str,
        arguments: Vec<&'static str>,
    ) -> Self {
        Self {
            apk,
            main_class,
            arguments,
            running: Mutex::new(None),
        }
    }

    /// A cancelled `claim` ends the process, which then leaves nothing pressed.
    pub(crate) fn call(
        &self,
        request: &impl Serialize,
        claim: Option<&LocalExecutionClaim>,
    ) -> Result<SecondScreenReply, DomainError> {
        let request = serde_json::to_vec(request).map_err(|_| {
            DomainError::new(ErrorCode::InternalError, "screen request encoding failed")
        })?;
        let mut running = self.running.lock().map_err(|_| {
            DomainError::new(ErrorCode::InternalError, "screen process lock failed")
        })?;
        // It ends by itself once no second screen was used for a while.
        if !running.as_mut().is_some_and(Running::is_alive) {
            *running = Some(self.start()?);
        }
        // It may have been cancelled while another request had the process.
        if let Some(claim) = claim {
            claim.checkpoint()?;
        }
        let answered = running
            .as_mut()
            .ok_or_else(unanswered)
            .and_then(|process| process.exchange(&request, claim));
        if answered.is_err() {
            // A late answer would be read as the one to the next request.
            *running = None;
        }
        answered
    }

    fn start(&self) -> Result<Running, DomainError> {
        let mut child = Command::new("/system/bin/app_process")
            .env("CLASSPATH", &self.apk)
            .arg("/system/bin")
            .arg(self.main_class)
            .args(&self.arguments)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| unanswered())?;
        let requests = child.stdin.take();
        let answers = child.stdout.take().ok_or_else(unanswered)?;
        Ok(Running {
            child,
            requests,
            answers,
        })
    }
}

impl Running {
    fn is_alive(&mut self) -> bool {
        self.child.try_wait().is_ok_and(|status| status.is_none())
    }

    fn exchange(
        &mut self,
        request: &[u8],
        claim: Option<&LocalExecutionClaim>,
    ) -> Result<SecondScreenReply, DomainError> {
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        let requests = self.requests.as_mut().ok_or_else(unanswered)?;
        let length = u32::try_from(request.len()).map_err(|_| unanswered())?;
        requests
            .write_all(&length.to_be_bytes())
            .and_then(|()| requests.write_all(request))
            .and_then(|()| requests.flush())
            .map_err(|_| unanswered())?;
        let facts = self.part(deadline, claim)?;
        let image = self.part(deadline, claim)?;
        Ok(SecondScreenReply {
            facts,
            image: (!image.is_empty()).then_some(image),
        })
    }

    fn part(
        &mut self,
        deadline: Instant,
        claim: Option<&LocalExecutionClaim>,
    ) -> Result<Vec<u8>, DomainError> {
        let mut length = [0; 4];
        self.fill(&mut length, deadline, claim)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > PART_LIMIT {
            return Err(unanswered());
        }
        let mut part = vec![0; length];
        self.fill(&mut part, deadline, claim)?;
        Ok(part)
    }

    fn fill(
        &mut self,
        mut target: &mut [u8],
        deadline: Instant,
        claim: Option<&LocalExecutionClaim>,
    ) -> Result<(), DomainError> {
        while !target.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            let wait = match claim {
                Some(claim) => {
                    claim.checkpoint()?;
                    left.min(CANCEL_POLL)
                }
                None => left,
            };
            let mut ready = libc::pollfd {
                fd: self.answers.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let count = unsafe { libc::poll(&mut ready, 1, wait.as_millis() as libc::c_int) };
            if count < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            if count == 0 && wait < left {
                continue;
            }
            if count == 0 {
                return Err(DomainError::new(
                    ErrorCode::Timeout,
                    "screen process did not answer in time",
                ));
            }
            match self.answers.read(target) {
                Ok(read) if count > 0 && read > 0 => target = &mut target[read..],
                _ => return Err(unanswered()),
            }
        }
        Ok(())
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        // It leaves when its input ends, giving borrowed apps back first.
        self.requests = None;
        let deadline = Instant::now() + LEAVE_TIMEOUT;
        while self.is_alive() {
            if Instant::now() >= deadline {
                let _ = self.child.kill();
                let _ = self.child.wait();
                return;
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn unanswered() -> DomainError {
    DomainError::new(ErrorCode::IoError, "screen process ended without an answer")
}
