"""Exercise the module's install-time detection without a phone."""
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
        for key in ("APATCH", "KSU", "MAGISK_VER", "MAGISK_VER_CODE"):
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

    def test_installer_records_provider(self):
        for variables, expected in (
            ("APATCH=true KSU=true MAGISK_VER_CODE=30000", "apatch"),
            ("KSU=true MAGISK_VER_CODE=30000", "kernelsu"),
            ("MAGISK_VER_CODE=30000", "magisk"),
            ("MAGISK_VER=30.0", "magisk"),
            ("", "unknown"),
        ):
            with self.subTest(variables=variables):
                module = self.directory / "droidbridge"
                module.mkdir(exist_ok=True)
                shutil.copy(ROOT / "magisk/root-environment.sh", module)
                script = """
MODPATH=$1
BOOTMODE=false
set_perm() { :; }
set_perm_recursive() { :; }
ui_print() { :; }
abort() { exit 1; }
"""
                script += "\n" + variables + '\n. "$2"'
                result = self.shell(script, module, ROOT / "magisk/customize.sh")
                self.assertEqual(result.returncode, 0, result.stderr)
                self.assertEqual((module / "root-provider").read_text().strip(), expected)


if __name__ == "__main__":
    unittest.main()
