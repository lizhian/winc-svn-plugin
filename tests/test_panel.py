"""Real SVN tests for the standalone window, independent of the CPUI renderer."""
import os
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

from test_plugin import FILE, PLUGIN, WorkingCopyCase

sys.path.insert(0, str(PLUGIN))
import panel_data as panel
import svn_ui as api
from svn_panel import display_info


class InfoDisplayTests(unittest.TestCase):
    def test_localized_link_fields_preserve_reserved_escapes_and_other_text(self):
        local = "工作副本根目录： /tmp/%E4%B8%AD\n最后修改的作者： %E4%B8%AD\n"
        encoded = "%e4%b8%ad%E6%96%87"
        suffix = "/%20%23%2F%25%0A%FF+%25E4%25B8%25AD?x=%E4%B8%AD"
        for prefix in ("URL: https://example.org/", "相对 URL： ^/", "版本库根: svn+ssh://host/",
                       "Repository Root: file:///", "Relative URL: ^/"):
            with self.subTest(prefix=prefix):
                report = local + prefix + encoded + suffix + "\n\n"
                self.assertEqual(display_info(report), local + prefix + "中文" + suffix + "\n\n")


class PanelTests(WorkingCopyCase):
    def setUp(self):
        super().setUp()
        previous = Path.cwd()
        os.chdir(self.wc)
        self.addCleanup(os.chdir, previous)
        environment = patch.dict(os.environ, self.env)
        environment.start()
        self.addCleanup(environment.stop)

    def test_groups_counts_and_explicit_selection(self):
        self.write(FILE, "一\n++new\n--literal\n四\n")
        self.write("other.txt", "private\n")
        self.svn("changelist", "team", "other.txt")
        self.write("new @file%1.txt", "one\r\ntwo")
        self.write("bin", "\0hello")
        Path("dir").mkdir()
        self.write("dir/hidden", "never add the tree")
        cache = {}
        data = panel.scan(cache)
        self.assertIn("trunk", data.location)
        self.assertEqual(len(data.groups()), 3)
        self.assertEqual(data.counts[FILE], (2, 2))
        self.assertEqual(data.counts["new @file%1.txt"], (2, 0))
        self.assertFalse(data.counts.get("bin"))
        self.assertNotIn("dir", data.files)
        rows = [r for r in data.rows if data.can_check(r) and r.path != "bin"]
        self.assertCountEqual([r.path for r in rows], [FILE, "new @file%1.txt"])
        panel.set_checked(rows, True)
        data = panel.scan(cache)
        approved = panel.staged_scope(data.rows)
        self.assertEqual(approved, sorted([(FILE, "M"), ("new @file%1.txt", "A")]))
        self.assertIn("team", self.svn("status"))
        panel.commit_checked(approved, "two files\n\n中文正文")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "--", "new @file%1.txt@"), "one\r\ntwo")
        self.assertIn("team", self.svn("status"))
        self.assertNotIn("dir", self.svn("list", "-r", "HEAD"))

    def test_stale_selection_never_expands_commit(self):
        self.write(FILE, "mine")
        self.write("other.txt", "late change")
        api.stage(FILE)
        data = panel.scan({})
        approved = panel.staged_scope(data.rows)
        api.stage("other.txt")
        with self.assertRaisesRegex(ValueError, api.text("panel.stale")):
            panel.commit_checked(approved, "must fail")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "other.txt"), "base\n")
        self.assertEqual(self.svn("info", "--show-item", "revision", "-r", "HEAD", "."), "2\n")
        with self.assertRaises(ValueError):
            panel.set_checked([r for r in data.rows if r.path == "other.txt"], True)
        panel.set_checked([r for r in panel.scan({}).rows if r.group == api.STAGED], False)
        self.assertNotIn("winc-staged", self.svn("status"))
        self.assertEqual(Path("other.txt").read_text(), "late change")

    def test_missing_file_and_added_parent(self):
        Path(FILE).unlink()
        Path("new").mkdir()
        self.write("new/a", "include")
        self.write("new/b", "exclude")
        self.svn("add", "new")
        data = panel.scan({})
        self.assertNotIn("new", data.files)
        panel.set_checked([r for r in data.rows if r.path in (FILE, str(Path("new/a")))], True)
        approved = panel.staged_scope(panel.scan({}).rows)
        self.assertCountEqual(approved, [(FILE, "D"), ("new", "A"), (str(Path("new/a")), "A")])
        panel.commit_checked(approved, "add one and delete")
        self.assertEqual(self.svn("list", "-r", "HEAD", "new"), "a\n")
        self.assertNotIn(FILE, self.svn("list", "-r", "HEAD"))

    def test_cache_and_large_list(self):
        for i in range(250):
            self.write(f"new-{i}.py", "line\n")
        self.write(FILE, "edit")
        cache = {}
        first = panel.scan(cache)
        self.assertEqual(len(first.rows), 251)
        with patch.object(api, "svn", wraps=api.svn) as invoke:
            again = panel.scan(cache)
            self.assertFalse(any(c.args[0] == "diff" for c in invoke.call_args_list))
        self.assertEqual(again.counts, first.counts)
        self.write("new-123.py", "one\ntwo\n")
        self.assertEqual(panel.scan(cache).counts["new-123.py"], (2, 0))
        panel.set_checked([r for r in first.rows if r.code == "?"], True)
        checked = panel.scan(cache)
        self.assertEqual(len(panel.staged_scope(checked.rows)), 250)
        panel.set_checked([r for r in checked.rows if r.group == api.STAGED], False)
        self.assertTrue(all(not r.group for r in api.changes()))

    def test_long_selection_commits_one_revision(self):
        for i in range(245):
            self.write(f"item {i:03d} @" + "ab" * 66 + ".txt", f"chosen {i:03d}\n")
        self.write(FILE, "not selected")
        data = panel.scan({})
        panel.set_checked([r for r in data.rows if r.code == "?"], True)
        approved = panel.staged_scope(list(api.changes()))
        self.assertGreater(sum(len(name) for name, _ in approved), 32767)
        preview = api.main("preview", "staged")
        self.assertEqual(preview.count(b"+chosen "), 245)
        self.assertNotIn(b"not selected", preview)
        panel.commit_checked(approved, "one transaction")
        self.assertEqual(self.svn("info", "--show-item", "revision", "-r", "HEAD", "."), "3\n")
        self.assertEqual(self.svn("list", "-r", "HEAD").count("item "), 245)
        self.assertEqual([r.path for r in api.changes()], [FILE])

    def test_non_file_and_foreign_changelist_safety(self):
        Path("sub").mkdir()
        self.write("sub/keep", "private\n")
        self.write(FILE, "nonempty")
        self.svn("changelist", "keep", "--", FILE + "@")
        data = panel.scan({})
        self.assertFalse(any(data.can_check(r) for r in data.rows))
        for row in data.rows:
            with self.assertRaises(ValueError):
                panel.set_checked([row], True)
        self.assertIn("keep", self.svn("status"))
        self.assertNotIn("winc-staged", self.svn("status"))
        self.assertEqual(Path("sub/keep").read_text(), "private\n")

    def test_add_only_folder_then_pick_one_child(self):
        Path("docs @").mkdir()
        self.write("docs @/keep.md", "not picked")
        self.write("docs @/include.md", "include")
        data = panel.scan({})
        self.assertEqual(data.folders, {"docs @"})
        panel.add_folder(data.rows[0])
        children = panel.scan({})
        self.assertEqual(sum(r.code == "?" for r in children.rows), 2)
        panel.set_checked([r for r in children.rows if r.path.endswith("include.md")], True)
        scoped = panel.staged_scope(panel.scan({}).rows)
        self.assertEqual(scoped, [("docs @", "A"), (str(Path("docs @/include.md")), "A")])
        panel.commit_checked(scoped, "one child only")
        self.assertEqual(self.svn("list", "-r", "HEAD", "--", "docs @@"), "include.md\n")
        self.assertEqual(Path("docs @/keep.md").read_bytes(), b"not picked")

    def test_isolated_panel_loader(self):
        self.write("panel_data.py", "raise RuntimeError('loaded working copy')\n")
        argv, cwd, env = self.command("open-panel", language="en-US")
        result = self.run_tool(argv[:-1] + [str(self.wc / "panel_data.py")], cwd, env=env, ok=False)
        self.assertIn("incomplete", result)


class PatchTests(unittest.TestCase):
    def test_hunks_with_header_like_content(self):
        patch = (b"Index: doc.txt\n===\n--- doc.txt\t(revision 2)\n+++ doc.txt\t(working copy)\n"
                 b"@@ -1,2 +1 @@\n--- removed\n-x\n+++ added\n"
                 b"@@ -400 +400 @@\n-before\n+after\n\\ No newline at end of file\n"
                 b"Index: new\n===\n--- new\t(revision 0)\n+++ new\t(working copy)\n"
                 b"@@ -0,0 +1 @@\n+data\n")
        self.assertEqual(panel.patch_counts(patch), {"doc.txt": (2, 3), "new": (1, 0)})


if __name__ == "__main__":
    unittest.main()
