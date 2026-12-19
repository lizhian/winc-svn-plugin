"""Read repository history using real revisions, including moves and deletes."""
import os
from pathlib import Path
import subprocess
import sys
from unittest.mock import patch

from test_plugin import FILE, PLUGIN, WorkingCopyCase

sys.path.insert(0, str(PLUGIN))
import svn_ui as api


class LogTests(WorkingCopyCase):
    def setUp(self):
        super().setUp()
        previous = Path.cwd()
        os.chdir(self.wc)
        self.addCleanup(os.chdir, previous)
        environment = patch.dict(os.environ, self.env)
        environment.start()
        self.addCleanup(environment.stop)

    def test_empty_repository_and_absent_revision(self):
        repo = self.base / "empty-repo"
        self.run_tool(["svnadmin", "create", repo])
        self.svn("checkout", repo.as_uri(), "empty-wc", cwd=self.base)
        os.chdir(self.base / "empty-wc")
        self.assertEqual(api.read_log(".", 50), ([], False))
        self.assertEqual(api.read_log(".", 50, "r999"), ([], False))
        with patch.object(api, "svn", side_effect=subprocess.CalledProcessError(
                1, "svn log", stderr=b"svn: E170001: authentication failed")):
            with self.assertRaises(subprocess.CalledProcessError):
                api.read_log(".", 50, "r999")

    def test_paging_search_and_changed_paths(self):
        self.write(FILE, "changed lines\n")
        api.commit("all", "调整 <UI> & config\n\n第二行\n末行")
        self.write("other.txt", "only the other file\n")
        self.svn("commit", "-m", "other file")
        self.svn("mkdir", "-m", "unrelated", self.url + "/branches/elsewhere")
        first, more = api.read_log(".", 2)
        self.assertTrue(more)
        self.assertEqual([r.revision for r in first], [4, 3])
        self.assertEqual(first[1].message, "调整 <UI> & config\n\n第二行\n末行")
        self.assertRegex(first[0].date, r"^\d{4}-\d\d-\d\d \d\d:\d\d:\d\d$")
        self.assertEqual(first[1].paths, (api.LogPath("M", "/trunk/" + FILE, "", ""),))
        second, more = api.read_log(".", 2, before=first[-1].revision)
        self.assertEqual([r.revision for r in second], [2, 1])
        self.assertFalse(more)
        for query in ("r3", "R3", "第二行", "<UI>"):
            self.assertEqual(api.read_log(".", 2, query)[0], [first[1]])
        self.assertEqual(api.read_log(".", 10, "never-matched"), ([], False))
        selected, _ = api.read_log(FILE, 10)
        self.assertEqual([r.revision for r in selected], [3, 2])
        self.assertIn(b"+changed lines", api.log_diff(3, first[1].paths[0]))
        self.assertIn(b"+only the other file", api.log_diff(4))

    def test_history_follows_moves_and_deleted_file_diffs(self):
        new = "new file@name #100%.txt"
        self.svn("move", "--", "other.txt", new)
        self.assertTrue(Path(new).is_file())
        self.svn("commit", "-m", "move file")
        self.write(new, "changed after move\n")
        self.svn("commit", "-m", "update file")
        self.svn("update")
        file_log, _ = api.read_log(new, 10)
        self.assertEqual([r.revision for r in file_log], [4, 3, 2])
        copied = next(p for p in file_log[1].paths if p.action == "A")
        self.assertEqual(copied.source, "/trunk/other.txt")
        self.assertEqual(copied.source_revision, "2")
        self.assertIn(b"+changed after move", api.log_diff(4, file_log[0].paths[0]))
        self.svn("delete", "--", new+"@")
        self.svn("commit", "-m", "remove")
        last = api.read_log(".", 1)[0][0]
        self.assertEqual(last.paths[0].action, "D")
        self.assertIn(b"-changed after move", api.log_diff(last.revision, last.paths[0]))
        with self.assertRaises(ValueError):
            api.log_diff(4, api.LogPath("M", "/trunk/../other", "", ""))

    def test_path_filter_and_no_network_for_local_validation(self):
        self.assertEqual(api.read_log(".", 10, "other.txt")[0][0].revision, 2)
        name = "space @name.txt"
        self.write(name, "test")
        api.stage(name)
        api.commit("staged", "单文件提交")
        self.assertEqual(api.read_log(name, 1, "单文件")[0][0].revision, 3)
        self.assertIn("outside", self.invoke("history", filename="../elsewhere", language="en-US", ok=False))
        self.assertIn("regular file", self.invoke("history", filename=".svn/wc.db", language="en-US", ok=False))
