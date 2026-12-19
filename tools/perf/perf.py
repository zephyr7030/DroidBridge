"""Record and read Perfetto traces of DroidBridge on a test phone.

Traces go to build/perf/. trace_processor_shell v54 from the Perfetto release page belongs in
build/perf-tools/. Build the App with profile.init.gradle first: a debuggable App runs slower.

  python tools/perf/perf.py trace NAME --seconds 20
  python tools/perf/perf.py query NAME [processes threads frames main_thread memory binder]
"""

import argparse
from pathlib import Path
import subprocess
import time

PERF = Path(__file__).resolve().parent
BUILD = PERF.parents[1] / "build"
TRACE_PROCESSOR = BUILD / "perf-tools" / "trace_processor_shell.exe"


def adb(serial, *args, **options):
    return subprocess.run(["adb", *(["-s", serial] if serial else []), *args], capture_output=True, text=True, check=True, **options).stdout


def trace(args):
    config = (PERF / "app.pbtxt").read_text(encoding="utf-8")
    config = config.replace("DURATION_MS", str(args.seconds * 1000)).replace("APP_PACKAGE", args.package)
    remote = f"/data/misc/perfetto-traces/droidbridge-{args.name}.pftrace"
    adb(args.serial, "shell", "perfetto", "--txt", "-c", "-", "-o", remote, input=config, timeout=args.seconds + 60)
    local = BUILD / "perf" / f"{args.name}.pftrace"
    local.parent.mkdir(parents=True, exist_ok=True)
    adb(args.serial, "pull", remote, str(local))
    adb(args.serial, "shell", "rm", "-f", remote)
    print(f"{local} {local.stat().st_size} bytes")


def query(args):
    for name in args.queries or sorted(path.stem for path in (PERF / "queries").glob("*.sql")):
        done = subprocess.run(
            [str(TRACE_PROCESSOR), "-q", str(PERF / "queries" / f"{name}.sql"), str(BUILD / "perf" / f"{args.name}.pftrace")],
            capture_output=True, text=True,
        )
        print(f"== {name}\n{done.stdout.strip() or done.stderr.strip()}")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--serial", help="needed when several devices are connected")
    parser.add_argument("--package", default="com.droidbridge.standalone.debug")
    commands = parser.add_subparsers(required=True)
    record = commands.add_parser("trace")
    record.add_argument("name")
    record.add_argument("--seconds", type=int, default=20)
    record.set_defaults(run=trace)
    read = commands.add_parser("query")
    read.add_argument("name")
    read.add_argument("queries", nargs="*")
    read.set_defaults(run=query)
    args = parser.parse_args()
    args.run(args)


if __name__ == "__main__":
    main()
