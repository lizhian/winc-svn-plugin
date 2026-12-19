"""Open the packaged CPUI windows against isolated local repositories."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time
import unittest
from zipfile import ZipFile

from test_plugin import FILE, MANIFEST, WorkingCopyCase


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
        process = subprocess.Popen(self.args(command), cwd=self.wc, env=env)
        try:
            deadline = time.monotonic() + 12
            while not any(temp.glob("winc-svn-panel-*/*")):
                self.assertIsNone(process.poll(), command)
                self.assertLess(time.monotonic(), deadline, command)
                time.sleep(.1)
            subprocess.run(self.args(second), cwd=self.wc, env=env, check=True, timeout=10)
            time.sleep(.6)
            self.assertIsNone(process.poll(), command)
        finally:
            if process.poll() is None:
                process.terminate()
            process.wait(timeout=10)

    def test_packaged_windows(self):
        self.write(FILE, "modified\n")
        self.write("untracked.txt", "untracked\n")
        self.check_window("open-panel", "focus-commit")
        self.check_window("log", "log-search")
        self.check_window("history", "history")


if __name__ == "__main__":
    unittest.main()
