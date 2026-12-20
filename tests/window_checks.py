"""Open the packaged CPUI windows against isolated local repositories."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import unittest
from unittest.mock import patch
from zipfile import ZipFile

from test_plugin import COMMANDS, FILE, MANIFEST, PLUGIN, WorkingCopyCase


class WindowTests(WorkingCopyCase):
    def setUp(self):
        super().setUp()
        self.plugin = self.base / "installed plugin"
        system = {"darwin": "macos", "win32": "windows", "linux": "linux"}[sys.platform]
        root = Path(__file__).resolve().parents[1]
        pattern = f'winc-svn-plugin-{MANIFEST["version"]}-{system}-*.zip'
        package = max((root / "dist").glob(pattern), key=lambda p: p.stat().st_mtime)
        with ZipFile(package) as archive:
            archive.extractall(self.plugin)
            for name in archive.namelist():
                if os.name != "nt" and name.startswith("bin/"):
                    (self.plugin / name).chmod(archive.getinfo(name).external_attr >> 16 & 0o777)
            manifest = json.loads(archive.read("plugin.json"))
        self.commands = {c["id"]: c for c in manifest["contributes"]["commands"]}

    def args(self, command):
        cmd = self.commands[command]
        return [s.replace("${plugin:dir}", str(self.plugin)).replace("${file:path}", str(self.wc / FILE))
                for s in [cmd["command"], *cmd["args"]]]

    def check_window(self, command, second):
        # A second command must signal the running window and exit. A missing
        # backend, a failed window initialization or separate locks fail the test.
        temp = self.base / command
        temp.mkdir()
        env = dict(self.command(command, language="zh-CN")[2],
                   TMPDIR=str(temp), TMP=str(temp), TEMP=str(temp))
        args = self.args(command)
        if command == "info":
            # Own the long-lived process so the test can close it. Invoke the
            # second click through the normal short-lived status-bar command.
            args.insert(1, "--info-window")
        process = subprocess.Popen(args, cwd=self.wc, env=env, stdout=subprocess.PIPE)
        try:
            deadline = time.monotonic() + 12
            while not any(temp.glob("winc-svn-panel-*/*")):
                self.assertIsNone(process.poll(), command)
                self.assertLess(time.monotonic(), deadline, command)
                time.sleep(.1)
            subprocess.run(self.args(second), cwd=self.wc, env=env, check=True, timeout=10, capture_output=True)
            time.sleep(.6)
            self.assertIsNone(process.poll(), command)
        finally:
            if process.poll() is None:
                process.terminate()
            output, _ = process.communicate(timeout=10)
        if command == "info":
            self.assertEqual(output.strip(), b"ready")

    def test_registry_info_with_helper_on_path(self):
        # The registry installs only the source directory. Use the released helper separately.
        self.env["PATH"] = str(self.plugin / "bin") + os.pathsep + self.env["PATH"]
        self.plugin = PLUGIN
        self.commands = COMMANDS
        # Windows resolves executable names using the parent's PATH.
        with patch.dict(os.environ, PATH=self.env["PATH"]):
            self.check_window("info", "info")

    def test_packaged_windows(self):
        self.write(FILE, "modified\n")
        self.write("untracked.txt", "untracked\n")
        self.check_window("open-panel", "focus-commit")
        self.check_window("log", "log-search")
        self.check_window("history", "history")
        self.check_window("info", "info")


if __name__ == "__main__":
    unittest.main()
