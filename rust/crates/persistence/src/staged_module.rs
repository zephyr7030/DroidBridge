//! A module version the root manager has staged for the next boot. The managers replace the module
//! directory as a whole at boot; doing exactly that while Android runs puts the version to work at
//! once, because this module carries nothing that is mounted or read only at boot.

use std::{
    fs, io,
    path::{Path, PathBuf},
    thread,
    time::{Duration, SystemTime},
};

/// What the new version cannot start without.
const REQUIRED: [&str; 3] = [
    "service.sh",
    "bin/droidbridge-supervisor",
    "bin/droidbridged",
];

/// How long a staged version stays unchanged before its installer is taken to be done.
pub const STAGED_QUIET: Duration = Duration::from_secs(3);
const SETTLE_ATTEMPTS: usize = 5;

/// Set for a daemon whose supervisor could not apply a staged version.
pub const UPDATE_AT_BOOT: &str = "DROIDBRIDGE_UPDATE_AT_BOOT";

/// Left in the replaced version once the new one's Runtime works.
const PROVED: &str = "replacement-works";

pub struct StagedModule {
    live: PathBuf,
    staged: PathBuf,
}

/// Changes for as long as an installer still writes.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StagedIdentity([SystemTime; 3]);

impl StagedModule {
    /// [live] is the module directory in use, `<root>/modules/<id>`.
    pub fn of(live: &Path) -> Option<Self> {
        Some(Self {
            staged: live
                .parent()?
                .with_file_name("modules_update")
                .join(live.file_name()?),
            live: live.to_path_buf(),
        })
    }

    /// Where the replaced version waits until the new one is known to work.
    pub fn replaced(state_base: &Path) -> PathBuf {
        state_base.join("replaced-module")
    }

    /// Said by the new version once its Runtime works, not merely its process.
    pub fn prove(state_base: &Path) {
        let replaced = Self::replaced(state_base);
        if replaced.is_dir() {
            let _ = fs::write(replaced.join(PROVED), std::process::id().to_string());
        }
    }

    /// Whether the Runtime of [daemon] works; that one before it did says nothing of this one.
    pub fn proved(replaced: &Path, daemon: u32) -> bool {
        fs::read_to_string(replaced.join(PROVED)).is_ok_and(|proved| proved == daemon.to_string())
    }

    /// Whether the manager announced a new version, which also replaced the live `module.prop`.
    pub fn announced(live: &Path) -> bool {
        live.join("update").exists()
    }

    /// The staged version, unless the user has since turned the module off or removed it.
    pub fn identity(&self) -> Option<StagedIdentity> {
        if self.live.join("disable").exists() || self.live.join("remove").exists() {
            return None;
        }
        let modified = |path: PathBuf| fs::metadata(path).and_then(|entry| entry.modified()).ok();
        Some(StagedIdentity([
            modified(self.live.join("update"))?,
            modified(self.staged.clone())?,
            modified(self.staged.join("module.prop"))?,
        ]))
    }

    /// The staged version once nothing about it has changed for [`STAGED_QUIET`].
    pub fn settled(&self) -> Option<StagedIdentity> {
        let mut known = self.identity()?;
        let newest = known.0.iter().max()?;
        if newest.elapsed().is_ok_and(|age| age >= STAGED_QUIET) {
            return Some(known);
        }
        for _ in 0..SETTLE_ATTEMPTS {
            thread::sleep(STAGED_QUIET);
            let now = self.identity()?;
            if now == known {
                return Some(now);
            }
            known = now;
        }
        None
    }

    /// Puts the staged version in the place of the live one, which stays in [replaced] until
    /// [`Self::keep`] or [`Self::undo`]. After an error the live version is back in its place and
    /// the staged one still waits for the next boot.
    pub fn apply(&self, replaced: &Path) -> io::Result<()> {
        // The daemon that asked for this has taken a while to end, and an installer may have come.
        let wanted = self.settled().ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "the staged module is not wanted any more",
            )
        })?;
        for file in REQUIRED {
            if !self.staged.join(file).is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!("the staged module has no {file}"),
                ));
            }
        }
        if replaced.exists() {
            fs::remove_dir_all(replaced)?;
        }
        if self.identity() != Some(wanted) {
            return Err(io::Error::other("the staged module changed"));
        }
        fs::rename(&self.live, replaced)?;
        if let Err(error) = fs::rename(&self.staged, &self.live) {
            fs::rename(replaced, &self.live)?;
            return Err(error);
        }
        Ok(())
    }

    /// The new version works. What cannot be deleted now goes with the next update.
    pub fn keep(replaced: &Path) {
        let _ = fs::remove_dir_all(replaced);
    }

    /// The new version did not start: it waits for the next boot again, and the old one is back. An
    /// installer that has staged another version meanwhile takes its turn.
    pub fn undo(&self, replaced: &Path) -> io::Result<()> {
        if self.staged.exists() {
            fs::remove_dir_all(&self.live)?;
        } else {
            fs::rename(&self.live, &self.staged)?;
        }
        fs::rename(replaced, &self.live)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(label: &str) -> (PathBuf, PathBuf, StagedModule) {
        let root =
            std::env::temp_dir().join(format!("droidbridge-staged-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let live = root.join("modules/droidbridge");
        for (directory, version) in [
            (&live, "old"),
            (&root.join("modules_update/droidbridge"), "new"),
        ] {
            fs::create_dir_all(directory.join("bin")).unwrap();
            for file in REQUIRED.iter().chain(&["module.prop"]) {
                fs::write(directory.join(file), version).unwrap();
            }
        }
        fs::write(live.join("update"), "").unwrap();
        let staged = StagedModule::of(&live).unwrap();
        (root, live, staged)
    }

    #[test]
    fn a_staged_version_takes_the_place_of_the_live_one() {
        let (root, live, staged) = module("applied");
        let replaced = root.join("replaced");
        fs::create_dir_all(replaced.join("left over")).unwrap();
        assert!(StagedModule::announced(&live) && staged.identity().is_some());

        staged.apply(&replaced).unwrap();

        assert_eq!(
            fs::read_to_string(live.join("bin/droidbridged")).unwrap(),
            "new"
        );
        assert!(!StagedModule::announced(&live) && staged.identity().is_none());
        assert!(replaced.join("module.prop").exists());
        assert!(!StagedModule::proved(&replaced, std::process::id()));

        // One that does not start gives its place back and waits for the next boot.
        staged.undo(&replaced).unwrap();
        assert_eq!(
            fs::read_to_string(live.join("bin/droidbridged")).unwrap(),
            "old"
        );
        assert!(staged.identity().is_some() && !replaced.exists());

        let replaced = StagedModule::replaced(&root);
        StagedModule::prove(&root);
        assert!(!replaced.exists());
        staged.apply(&replaced).unwrap();
        StagedModule::prove(&root);
        assert!(StagedModule::proved(&replaced, std::process::id()));
        assert!(!StagedModule::proved(&replaced, std::process::id() + 1));
        StagedModule::keep(&replaced);
        assert!(!replaced.exists() && staged.identity().is_none());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn the_old_version_comes_back_although_another_one_was_staged_meanwhile() {
        let (root, live, staged) = module("restaged");
        let replaced = StagedModule::replaced(&root);
        staged.apply(&replaced).unwrap();
        let next = root.join("modules_update/droidbridge");
        fs::create_dir_all(&next).unwrap();
        fs::write(next.join("module.prop"), "newer").unwrap();

        staged.undo(&replaced).unwrap();
        assert_eq!(
            fs::read_to_string(live.join("bin/droidbridged")).unwrap(),
            "old"
        );
        assert_eq!(
            fs::read_to_string(next.join("module.prop")).unwrap(),
            "newer"
        );
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn an_incomplete_or_unwanted_version_leaves_the_live_one_alone() {
        let (root, live, staged) = module("kept");
        fs::write(live.join("disable"), "").unwrap();
        assert_eq!(staged.identity(), None);
        assert!(staged.apply(&root.join("replaced")).is_err());
        assert!(live.join("disable").exists());
        fs::remove_file(live.join("disable")).unwrap();

        fs::remove_file(root.join("modules_update/droidbridge/bin/droidbridged")).unwrap();
        assert!(staged.apply(&root.join("replaced")).is_err());
        assert_eq!(
            fs::read_to_string(live.join("bin/droidbridged")).unwrap(),
            "old"
        );
        assert!(staged.identity().is_some());
        fs::remove_dir_all(root).unwrap();
    }
}
