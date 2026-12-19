//! The root edition's second screen: a process of its own, run from the frontend APK the module
//! carries, which answers one request at a time (`SecondScreenServer` in `:root-frontend`).

use contract::ErrorCode;
use domain::DomainError;
use runtime::{SecondScreenReply, SecondScreenRequest};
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
/// How long it may take to give borrowed apps back to the main screen.
const LEAVE_TIMEOUT: Duration = Duration::from_secs(5);
const PART_LIMIT: usize = 8 * 1_024 * 1_024;

pub(crate) struct SecondScreenProcess {
    apk: PathBuf,
    frontend_package: &'static str,
    running: Mutex<Option<Running>>,
}

struct Running {
    child: Child,
    requests: Option<ChildStdin>,
    answers: ChildStdout,
}

impl SecondScreenProcess {
    pub(crate) fn new(apk: PathBuf, frontend_package: &'static str) -> Self {
        Self {
            apk,
            frontend_package,
            running: Mutex::new(None),
        }
    }

    pub(crate) fn call(
        &self,
        request: &SecondScreenRequest,
    ) -> Result<SecondScreenReply, DomainError> {
        let request = serde_json::to_vec(request).map_err(|_| {
            DomainError::new(
                ErrorCode::InternalError,
                "second screen request encoding failed",
            )
        })?;
        let mut running = self
            .running
            .lock()
            .map_err(|_| DomainError::new(ErrorCode::InternalError, "second screen lock failed"))?;
        // It ends by itself once no second screen was used for a while.
        if !running.as_mut().is_some_and(Running::is_alive) {
            *running = Some(self.start()?);
        }
        let answered = running
            .as_mut()
            .ok_or_else(unanswered)
            .and_then(|process| process.exchange(&request));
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
            .arg("com.droidbridge.root.SecondScreenServer")
            .arg(self.frontend_package)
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

    fn exchange(&mut self, request: &[u8]) -> Result<SecondScreenReply, DomainError> {
        let deadline = Instant::now() + ANSWER_TIMEOUT;
        let requests = self.requests.as_mut().ok_or_else(unanswered)?;
        let length = u32::try_from(request.len()).map_err(|_| unanswered())?;
        requests
            .write_all(&length.to_be_bytes())
            .and_then(|()| requests.write_all(request))
            .and_then(|()| requests.flush())
            .map_err(|_| unanswered())?;
        let facts = self.part(deadline)?;
        let image = self.part(deadline)?;
        Ok(SecondScreenReply {
            facts,
            image: (!image.is_empty()).then_some(image),
        })
    }

    fn part(&mut self, deadline: Instant) -> Result<Vec<u8>, DomainError> {
        let mut length = [0; 4];
        self.fill(&mut length, deadline)?;
        let length = u32::from_be_bytes(length) as usize;
        if length > PART_LIMIT {
            return Err(unanswered());
        }
        let mut part = vec![0; length];
        self.fill(&mut part, deadline)?;
        Ok(part)
    }

    fn fill(&mut self, mut target: &mut [u8], deadline: Instant) -> Result<(), DomainError> {
        while !target.is_empty() {
            let left = deadline.saturating_duration_since(Instant::now());
            let mut ready = libc::pollfd {
                fd: self.answers.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            let count = unsafe { libc::poll(&mut ready, 1, left.as_millis() as libc::c_int) };
            if count < 0
                && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
            {
                continue;
            }
            if count == 0 {
                return Err(DomainError::new(
                    ErrorCode::Timeout,
                    "second screen did not answer in time",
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
    DomainError::new(
        ErrorCode::IoError,
        "second screen process ended without an answer",
    )
}
