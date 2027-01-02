//! Runs `cloudflared` without root: it only needs the network, and answers the internet.

use runtime::CloudflaredHost;
use std::{
    ffi::CString,
    io,
    os::unix::{ffi::OsStrExt, process::CommandExt},
    path::{Path, PathBuf},
    process::Command,
    sync::Arc,
};

/// Where it stands in its own directory.
const PROGRAM: &str = "/cloudflared";
const NOBODY: libc::uid_t = 9999;
const INET_GROUP: libc::gid_t = 3003;

/// None when this module came without the program.
pub(crate) fn host(root: PathBuf) -> Option<CloudflaredHost> {
    let program = root.join(PROGRAM.trim_start_matches('/'));
    program.is_file().then(|| CloudflaredHost {
        command: Arc::new(move || unprivileged(&root)),
        silence: crate::network::tcp_silence,
    })
}

/// It sees nothing but `root`, where it also finds the `etc/resolv.conf` that Android does not have.
fn unprivileged(root: &Path) -> io::Result<Command> {
    let root = CString::new(root.as_os_str().as_bytes())?;
    let mut command = Command::new(PROGRAM);
    command.env_clear().env("HOME", "/").current_dir("/");
    unsafe {
        command.pre_exec(move || {
            if libc::chroot(root.as_ptr()) != 0
                || libc::chdir(c"/".as_ptr()) != 0
                || libc::setgroups(1, &INET_GROUP) != 0
                || libc::setgid(NOBODY) != 0
                || libc::setuid(NOBODY) != 0
                || libc::getuid() != NOBODY
                || libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0
            {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    Ok(command)
}
