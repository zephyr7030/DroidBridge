"""Exercise the module's install-time detection and boot-time fallback without a phone."""
import os
import shutil
import subprocess
import tempfile
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
SH = shutil.which("sh")


@unittest.skipUnless(SH, "POSIX shell required")
class RootEnvironmentTests(unittest.TestCase):
    def setUp(self):
        self.scratch = tempfile.TemporaryDirectory()
        self.addCleanup(self.scratch.cleanup)
        self.directory = Path(self.scratch.name)

    def shell(self, script, *args):
        env = dict(os.environ)
        for key in ("APATCH", "KSU", "MAGISK_VER", "MAGISK_VER_CODE", "KSU_RUNTIME_MODE"):
            env.pop(key, None)
        return subprocess.run(
            [SH, "-c", '. "$1"; shift\n' + script, "test", str(ROOT / "magisk/root-environment.sh"), *map(str, args)],
            cwd=self.directory, env=env, capture_output=True, text=True,
        )

    def test_provider_detection(self):
        for variables, expected in (
            ("APATCH=true KSU=true MAGISK_VER_CODE=30000", "apatch"),
            ("KSU=true MAGISK_VER_CODE=30000", "kernelsu"),
            ("MAGISK_VER_CODE=30000", "magisk"),
            ("MAGISK_VER=30.0", "magisk"),
            ("", "unknown"),
        ):
            with self.subTest(variables=variables):
                result = self.shell(variables + " detect_root_provider")
                self.assertEqual(result.stdout.strip(), expected)

    def test_capability_detection(self):
        for provider, mode, new_cli, expected in (
            ("kernelsu", "lkm", True, 0),
            ("kernelsu", "built-in", True, 0),
            ("kernelsu", "late-load", True, 1),
            ("kernelsu", "lkm", False, 1),
            ("magisk", "", True, 1),
            ("apatch", "", True, 1),
            ("unknown", "", True, 1),
        ):
            with self.subTest(provider=provider, mode=mode, new_cli=new_cli):
                # Shell function stands in for a new or old ksud executable.
                code = 'ksud() { [ "$*" = "initrc --help" ] && '
                code += 'true; }\n' if new_cli else 'false; }\n'
                result = self.shell(code + 'KSU_RUNTIME_MODE="$2" supports_initrc "$1" ksud', provider, mode)
                self.assertEqual(result.returncode, expected, result.stderr)

    def test_installer_generates_rc_only_for_compatible_manager(self):
        for variables, cli_works, expected_provider, expected_rc in (
            ("KSU=true KSU_RUNTIME_MODE=lkm MAGISK_VER_CODE=30000", True, "kernelsu", True),
            ("KSU=true KSU_RUNTIME_MODE=late-load", True, "kernelsu", False),
            ("KSU=true", False, "kernelsu", False),
            ("APATCH=true MAGISK_VER_CODE=30000", True, "apatch", False),
            ("MAGISK_VER_CODE=30000", True, "magisk", False),
            ("", True, "unknown", False),
        ):
            with self.subTest(variables=variables, cli_works=cli_works):
                module = self.directory / "droidbridge"
                module.mkdir(exist_ok=True)
                shutil.copy(ROOT / "magisk/root-environment.sh", module)
                # An old staged initrc must not survive an incompatible reinstall.
                (module / "initrc").mkdir(exist_ok=True)
                (module / "initrc/supervisor.rc").write_text("old")
                script = """
MODPATH=$1
BOOTMODE=false
set_perm() { :; }
set_perm_recursive() { :; }
ui_print() { :; }
abort() { exit 1; }
ksud() { return "$FAKE_KSUD_RESULT"; }
# Stub command discovery (the Android absolute binary is absent on the host).
"""
                script += f"\nFAKE_KSUD_RESULT={0 if cli_works else 1}\n{variables}" + '\n. "$2"'
                result = self.shell(script, module, ROOT / "magisk/customize.sh")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((module / "root-provider").read_text().strip(), expected_provider)
                rc = module / "initrc/supervisor.rc"
                self.assertEqual(rc.exists(), expected_rc)
                if expected_rc:
                    self.assertTrue(rc.read_text().startswith("service droidbridge_supervisor "))

    def test_stable_and_debug_service_names(self):
        for module in ("droidbridge", "droidbridge_debug"):
            directory = self.directory / module
            result = self.shell('write_initrc "$1" "$2"', directory, module)
            self.assertEqual(result.returncode, 0, result.stderr)
            rc = (directory / "initrc/supervisor.rc").read_text()
            self.assertIn(f"service {module}_supervisor /data/adb/modules/{module}/bin/droidbridge-supervisor\n", rc)
            self.assertIn("    disabled\n", rc)
            self.assertIn("    seclabel u:r:ksu:s0\n", rc)
            self.assertIn("    setenv DROIDBRIDGE_UPDATE_AT_BOOT 1\n", rc)
            self.assertNotIn("oneshot", rc)
            self.assertNotIn("on property:", rc)

    def test_reject_unexpected_module_id(self):
        self.assertNotEqual(self.shell('write_initrc "$1" "$2"', self.directory, "some_other_module").returncode, 0)
        self.assertFalse((self.directory / "initrc").exists())

    def test_boot_service_selection(self):
        # Stub the Android property service. The state file lets getprop run in a subshell.
        script = """
sleep() { :; }
getprop() { cat state 2>/dev/null || :; }
setprop() {
    printf '%s %s\n' "$1" "$2" >> calls
    if [ "$1" = ctl.start ]; then
        case "$scenario" in
            absent) return 1 ;;
            success) echo running > state ;;
            crash|cannot_stop) echo restarting > state ;;
        esac
    elif [ "$1" = ctl.stop ]; then
        [ "$scenario" != cannot_stop ] || return 1
        echo stopped > state
    fi
}
scenario=$1
if [ "$scenario" = already_running ]; then echo running > state; fi
start_init_supervisor droidbridge_debug
"""
        for scenario, expected, calls in (
            ("success", 0, ["ctl.start droidbridge_debug_supervisor"]),
            ("absent", 1, ["ctl.start droidbridge_debug_supervisor"]),
            ("crash", 1, ["ctl.start droidbridge_debug_supervisor", "ctl.stop droidbridge_debug_supervisor"]),
            ("cannot_stop", 0, ["ctl.start droidbridge_debug_supervisor", "ctl.stop droidbridge_debug_supervisor"]),
            ("already_running", 0, []),
        ):
            with self.subTest(scenario=scenario):
                for name in ("state", "calls"):
                    (self.directory / name).unlink(missing_ok=True)
                result = self.shell(script, scenario)
                self.assertEqual(result.returncode, expected, result.stderr)
                log = self.directory / "calls"
                self.assertEqual(log.read_text().splitlines() if log.exists() else [], calls)


if __name__ == "__main__":
    unittest.main()
