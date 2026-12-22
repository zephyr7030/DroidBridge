//! Stopping the agent on the main screen with the volume-down key, for when nothing on the screen
//! can be reached. The keys are read from the kernel, which takes root or the shell user.

const PRESSES: usize = 3;
const WITHIN_MS: u64 = 1_000;

/// Tells three presses in quick succession from an ordinary change of the volume.
#[derive(Default)]
pub struct VolumeDownPresses {
    earlier: [Option<u64>; PRESSES - 1],
}

impl VolumeDownPresses {
    pub const fn new() -> Self {
        Self {
            earlier: [None; PRESSES - 1],
        }
    }

    /// Whether this press completes them.
    pub fn press(&mut self, at_ms: u64) -> bool {
        if self.earlier[0].is_some_and(|first| at_ms.abs_diff(first) <= WITHIN_MS) {
            *self = Self::new();
            return true;
        }
        self.earlier.rotate_left(1);
        self.earlier[PRESSES - 2] = Some(at_ms);
        false
    }
}

#[cfg(unix)]
mod keys {
    use super::VolumeDownPresses;
    use std::{
        fs::{File, OpenOptions},
        io::{self, Read},
        os::unix::fs::OpenOptionsExt,
        process::{Command, Stdio},
        thread,
        time::Duration,
    };

    const LOOK_EVERY: Duration = Duration::from_millis(100);
    /// `struct input_event` of a 64-bit kernel: seconds, microseconds, type, code, value.
    const EVENT_BYTES: usize = 24;
    const EV_KEY: u16 = 1;
    const KEY_VOLUMEDOWN: u16 = 114;
    const PRESSED: i32 = 1;

    /// Calls [stop] for each three quick presses of volume-down, as long as [wanted].
    pub fn watch_volume_down(
        mut wanted: impl FnMut() -> bool,
        mut stop: impl FnMut(),
    ) -> io::Result<()> {
        let mut keys = open_keys()?;
        let mut presses = VolumeDownPresses::new();
        while wanted() && !keys.is_empty() {
            thread::sleep(LOOK_EVERY);
            let mut pressed = Vec::new();
            keys.retain_mut(|key| read_presses(key, &mut pressed));
            for at_ms in pressed {
                if presses.press(at_ms) {
                    stop();
                }
            }
        }
        Ok(())
    }

    /// The devices with a volume-down key: the phone's own, and those of a headset.
    fn open_keys() -> io::Result<Vec<File>> {
        let listed = Command::new("/system/bin/getevent")
            .arg("-pl")
            .stdin(Stdio::null())
            .stderr(Stdio::null())
            .output()?;
        devices(&String::from_utf8_lossy(&listed.stdout))
            .iter()
            .map(|path| {
                OpenOptions::new()
                    .read(true)
                    .custom_flags(rustix::fs::OFlags::NONBLOCK.bits().cast_signed())
                    .open(path)
            })
            .collect()
    }

    pub(super) fn devices(listed: &str) -> Vec<&str> {
        let mut found = Vec::new();
        let mut device = None;
        for line in listed.lines() {
            if let Some((_, path)) = line
                .strip_prefix("add device ")
                .and_then(|added| added.split_once(": "))
            {
                device = Some(path.trim());
            } else if line.split_whitespace().any(|word| word == "KEY_VOLUMEDOWN") {
                found.extend(device.take());
            }
        }
        found
    }

    /// Reads what has come in. Answers false for a device that is gone.
    fn read_presses(key: &mut File, pressed: &mut Vec<u64>) -> bool {
        let mut event = [0; EVENT_BYTES];
        loop {
            match key.read(&mut event) {
                Ok(EVENT_BYTES) => pressed.extend(pressed_at(&event)),
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) if error.kind() == io::ErrorKind::WouldBlock => return true,
                _ => return false,
            }
        }
    }

    pub(super) fn pressed_at(event: &[u8; EVENT_BYTES]) -> Option<u64> {
        let number = |at: usize| {
            u64::from_ne_bytes(
                event[at..at + 8]
                    .try_into()
                    .expect("eight bytes were taken"),
            )
        };
        let kind = u16::from_ne_bytes([event[16], event[17]]);
        let code = u16::from_ne_bytes([event[18], event[19]]);
        let value = i32::from_ne_bytes([event[20], event[21], event[22], event[23]]);
        (kind == EV_KEY && code == KEY_VOLUMEDOWN && value == PRESSED)
            .then(|| number(0).saturating_mul(1_000) + number(8) / 1_000)
    }
}

#[cfg(unix)]
pub use keys::watch_volume_down;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn three_quick_presses_stop_and_slower_ones_do_not() {
        let stops = |times: &[u64]| {
            let mut presses = VolumeDownPresses::new();
            times
                .iter()
                .filter(|at_ms| presses.press(**at_ms))
                .copied()
                .collect::<Vec<_>>()
        };
        assert_eq!(stops(&[100, 400, 1_100]), [1_100]);
        assert_eq!(stops(&[100, 700, 1_300, 1_900]), [0_u64; 0]);
        assert_eq!(stops(&[100, 900, 1_300, 1_500]), [1_500]);
        // The next stop takes three presses again.
        assert_eq!(stops(&[100, 200, 300, 400, 500, 600]), [300, 600]);
    }

    #[cfg(unix)]
    #[test]
    fn only_presses_of_the_volume_down_key_count() {
        let listed = "add device 1: /dev/input/event0\n  name:     \"gpio-keys\"\n  events:\n    \
            KEY (0001): KEY_VOLUMEDOWN       \nadd device 2: /dev/input/event4\n  events:\n    \
            KEY (0001): KEY_VOLUMEUP         \nadd device 3: /dev/input/event9\n  events:\n    \
            KEY (0001): KEY_MEDIA             KEY_NEXTSONG\n                KEY_VOLUMEDOWN\n";
        assert_eq!(
            keys::devices(listed),
            ["/dev/input/event0", "/dev/input/event9"]
        );

        let event = |code: u16, value: i32| {
            let mut event = [0; 24];
            event[..8].copy_from_slice(&7_u64.to_ne_bytes());
            event[8..16].copy_from_slice(&250_000_u64.to_ne_bytes());
            event[16..18].copy_from_slice(&1_u16.to_ne_bytes());
            event[18..20].copy_from_slice(&code.to_ne_bytes());
            event[20..].copy_from_slice(&value.to_ne_bytes());
            event
        };
        assert_eq!(keys::pressed_at(&event(114, 1)), Some(7_250));
        // Let go, held down, and another key.
        for other in [event(114, 0), event(114, 2), event(115, 1)] {
            assert_eq!(keys::pressed_at(&other), None);
        }
    }
}
