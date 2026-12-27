//! Runs `cloudflared` without root: it only needs the network, and answers the internet.

use runtime::CloudflaredHost;
use std::{
    fs::File,
    io,
    os::{fd::AsRawFd, unix::process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

const NOBODY: libc::uid_t = 9999;
const INET_GROUP: libc::gid_t = 3003;

/// None when this module came without the program.
pub(crate) fn host(binary: PathBuf) -> Option<CloudflaredHost> {
    binary.is_file().then(|| CloudflaredHost {
        command: Arc::new(move || unprivileged(&binary)),
        silence: crate::network::tcp_silence,
    })
}

fn unprivileged(binary: &Path) -> io::Result<Command> {
    // Only root may enter the module's directory, so the program is started from this descriptor.
    let program = File::open(binary)?;
    let mut command = Command::new(format!("/proc/self/fd/{}", program.as_raw_fd()));
    command.env_clear().env("HOME", "/").current_dir("/");
    unsafe {
        command.pre_exec(move || {
            let _program = &program;
            if libc::setgroups(1, &INET_GROUP) != 0
                || libc::setgid(NOBODY) != 0
                || libc::setuid(NOBODY) != 0
                || libc::getuid() != NOBODY
                // Changing the user hid this process's own descriptors from it.
                || libc::prctl(libc::PR_SET_DUMPABLE, 1) != 0
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(command)
}
