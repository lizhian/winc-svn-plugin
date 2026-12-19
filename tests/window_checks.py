"""Exercise actual Tk widgets with a disposable SVN working copy and no remote account."""
import gc
import os
from pathlib import Path
import subprocess
import sys
import time
import tkinter as tk
import unittest
from unittest.mock import patch

from test_plugin import FILE, PLUGIN, WorkingCopyCase

sys.path.insert(0, str(PLUGIN))
from svn_panel import Panel, Tool, MOD, window_session
import svn_ui as api


class WindowTests(WorkingCopyCase):
    def setUp(self):
        super().setUp()
        previous = Path.cwd()
        os.chdir(self.wc)
        self.addCleanup(os.chdir, previous)
        self.write(FILE, "edited\n")
        self.write("other.txt", "also edited\n")
        self.write("untracked.txt", "untracked\n")
        self.errors = []
        alerts = patch("svn_panel.messagebox.showerror", side_effect=lambda title, msg, **kw: self.errors.append(msg))
        alerts.start()
        self.addCleanup(alerts.stop)
        self.root = tk.Tk()
        self.root.report_callback_exception = lambda kind, err, tb: self.errors.append(repr(err))
        self.ui = Panel(self.root)
        self.addCleanup(self.cleanup_window)
        self.files = self.ui.files
        self.wait()
        self.files.focus_force()
        self.root.update()

    def cleanup_window(self):
        if not self.ui.closed:
            self.ui.worker.shutdown(wait=True)
            self.ui.editor.shutdown(wait=True)
            self.ui.locked = False
            self.ui.desired.clear()
            with patch("svn_panel.messagebox.askyesno", return_value=True):
                self.ui.close()
        del self.ui, self.files, self.root
        gc.collect()  # Collect Tcl references on the main thread before the next test.
        self.assertEqual(self.errors, [])

    def wait(self, extra=lambda: True):
        deadline = time.monotonic() + 20
        while True:
            self.root.update()
            if self.errors:
                self.fail(self.errors)
            if not self.ui.busy and not self.ui.desired and not self.ui.editing and extra():
                return
            if time.monotonic() > deadline:
                self.fail("Timed out waiting for the window to finish the SVN operation")
            time.sleep(.015)

    def click(self, index, x=29, state=0):
        y = int((index - self.files.top + .5) * self.files.rh)
        self.files.event_generate("<ButtonPress-1>", x=self.ui.px(x), y=y, state=state)
        self.files.event_generate("<ButtonRelease-1>", x=self.ui.px(x), y=y, state=state)
        self.root.update()

    def key(self, widget, sequence):
        widget.focus_force()
        self.root.update()
        widget.event_generate(sequence)
        self.root.update()

    def dialog(self):
        return next(c for c in self.root.winfo_children() if isinstance(c, tk.Toplevel))

    def test_group_keyboard_and_refresh(self):
        self.assertEqual(len(self.files.items), 5)
        self.click(0, 9)
        self.assertEqual(len(self.files.items), 3)
        self.key(self.files, "<Right>")
        self.assertEqual(len(self.files.items), 5)
        self.click(1)
        self.click(2)
        self.wait()
        self.assertEqual(sum(r.group == api.STAGED for r in self.ui.data.rows), 2)
        self.click(0)
        self.wait()
        self.assertNotIn("winc-staged", self.svn("status"))
        self.key(self.files, "<Down>")
        self.assertEqual(self.files.cursor, 1)
        self.key(self.files, "<space>")
        self.wait()
        self.assertEqual(sum(r.group == api.STAGED for r in self.ui.data.rows), 1)
        self.ui.message.insert("1.0", "preserve me")
        self.write("another.txt", "saved")
        self.key(self.files, "<F5>")
        self.wait(lambda: len(self.ui.data.rows) == 4)
        self.assertEqual(self.ui.draft(), "preserve me")
        self.assertTrue(self.ui.commit_button.enabled)

    def test_preview_cancel_and_commit(self):
        self.click(1)
        self.wait()
        self.assertFalse(self.ui.commit_button.enabled)
        self.ui.message.insert("1.0", "First line\n\n说明")
        self.ui.message.focus_force()
        self.root.update()
        self.assertTrue(self.ui.commit_button.enabled)
        self.ui.preview()
        self.wait()
        preview = self.dialog()
        body = next(c for c in preview.winfo_children() if isinstance(c, tk.Text))
        self.assertIn("+edited", body.get("1.0", "end"))
        self.assertNotIn("+also edited", body.get("1.0", "end"))
        preview.destroy()
        self.wait()
        self.ui.message.focus_force()
        self.root.update()
        self.ui.refresh(quiet=True)
        self.ui.message.event_generate(f"<{MOD}-Return>")
        self.wait(lambda: self.ui.modal)
        self.dialog().destroy()
        self.wait()
        self.assertEqual(self.ui.draft(), "First line\n\n说明")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "--", FILE + "@"), "一\n二\n三\n四\n")
        self.ui.confirm_commit()
        self.root.update()
        dialog = self.dialog()
        ok = next(b for f in dialog.winfo_children() for b in f.winfo_children()
                  if isinstance(b, Tool) and b.primary)
        with patch("svn_panel.messagebox.showinfo") as success:
            self.key(ok, "<space>")
            self.wait()
            success.assert_called_once()
        self.assertEqual(self.ui.draft(), "")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "--", FILE + "@"), "edited\n")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "other.txt"), "base\n")
        self.assertIn("untracked.txt", self.svn("status"))

    def test_multiselect_diff_and_open(self):
        seen = []
        with patch.object(api, "winc", side_effect=lambda *args: seen.append(args)):
            self.click(1, 111)
            self.wait(lambda: bool(seen))
            self.assertEqual(seen[0][:2], ("--wait", "--diff"))
            self.click(2, 110, state=1)
            self.assertEqual(len(self.files.selected), 2)
            self.key(self.files, "<space>")
            self.wait()
            self.assertEqual(sum(r.group == api.STAGED for r in self.ui.data.rows), 2)
            self.click(1, 111)
            self.click(1, 111)
            self.wait(lambda: len(seen) > 1)
            self.assertEqual(seen[-1], (str(self.wc / FILE),))

    def test_new_file_with_draft_and_rapid_toggles(self):
        self.ui.message.insert("1.0", "draft")
        self.ui.toggle([self.files.items[1]])
        self.ui.toggle([self.files.items[1]])
        self.wait()
        self.assertNotIn("winc-staged", self.svn("status"))
        self.click(4)
        self.wait()
        self.assertEqual([r.path for r in self.ui.data.rows if r.group == api.STAGED], ["untracked.txt"])
        with patch("svn_panel.messagebox.askyesno", return_value=False):
            self.ui.close()
        self.assertFalse(self.ui.closed)
        self.assertEqual(self.ui.draft(), "draft")

    def test_winc_shortcuts_reuse_draft(self):
        with window_session("files") as signal:
            self.ui.signal = signal
            self.ui.message.insert("1.0", "work in progress")
            self.ui.message.mark_set("insert", "end-1c")
            draft = self.ui.draft()
            for command, target in [("focus-commit", self.ui.message), ("open-panel", self.files)]:
                argv, cwd, env = self.command(command)
                subprocess.run(argv, cwd=cwd, env=env, check=True, timeout=10)
                self.wait(lambda: self.root.focus_get() is target)
                self.assertEqual(self.ui.draft(), draft)
                if target is self.ui.message:
                    target.event_generate("<KeyPress-x>")
                    self.root.update()
                    draft += "x"
                    self.assertEqual(self.ui.draft(), draft)
            self.ui.signal = None

    def test_hover_controls_and_cancel_revert(self):
        y = int(self.files.rh * 1.5)
        def action(slot):
            x = self.files.winfo_width() - self.ui.px(46 + 25*slot)
            self.files.event_generate("<Motion>", x=x, y=y)
            self.files.event_generate("<Button-1>", x=x, y=y)
            self.files.event_generate("<ButtonRelease-1>", x=x, y=y)
            self.wait()
        action(0)
        self.assertEqual(self.ui.data.rows[0].group, api.STAGED)
        with patch("svn_panel.messagebox.askyesno", return_value=False) as confirm:
            action(2)
            confirm.assert_called_once()
        self.assertEqual(Path(FILE).read_text(encoding="utf-8"), "edited\n")
        self.assertEqual(self.ui.data.rows[0].group, api.STAGED)

    def test_log_window_search_pagination_and_diff(self):
        api.commit("all", "summary with <tag>\n\n详细说明")
        self.ui.message.insert("1.0", "pending message")
        with patch.dict(os.environ, SVN_PANEL_LOG_LIMIT="1"):
            log = self.ui.history()
        self.wait(lambda: not log.job)
        self.assertEqual(log.commits.get_children(), ("r3",))
        self.assertTrue(log.older.enabled)
        self.assertEqual(log.message.get("1.0", "end-1c"), "summary with <tag>\n\n详细说明")
        self.assertEqual(len(log.paths.get_children()), 2)
        self.key(log.older, "<space>")
        self.wait(lambda: not log.job)
        self.assertEqual(log.commits.get_children(), ("r3", "r2"))
        self.assertEqual(log.selected().revision, 3)
        self.key(log.commits, "<Down>")
        self.assertEqual(log.selected().revision, 2)
        self.assertEqual(log.message.get("1.0", "end-1c"), "initial")
        log.term.set("详细说明")
        self.assertEqual(log.commits.get_children(), ("r3",))
        log.term.set("r1")
        self.assertIsNone(log.selected())
        self.assertFalse(log.diff_button.enabled)
        self.key(log.entry, "<Return>")
        self.wait(lambda: not log.job)
        self.assertEqual(log.selected().revision, 1)
        log.clear()
        self.wait(lambda: not log.job)
        self.assertEqual(log.selected().revision, 3)
        log.paths.selection_set("1")
        with patch.object(log, "copy") as copied:
            log.copy_path()
            copied.assert_called_once_with("/trunk/other.txt")
        self.key(log.paths, "<Return>")
        self.wait(lambda: not log.job)
        view = next(c for c in log.root.winfo_children() if isinstance(c, tk.Toplevel))
        body = next(c for c in view.winfo_children() if isinstance(c, tk.Text))
        self.assertIn("+also edited", body.get("1.0", "end"))
        self.assertNotIn("+edited", body.get("1.0", "end"))
        view.destroy()
        self.key(log.commits, "<Escape>")
        self.assertTrue(log.closed)
        self.assertEqual(self.ui.draft(), "pending message")

    def test_log_commands_reuse_window_and_scope_file_history(self):
        self.svn("commit", "-m", "other change", "--", "other.txt")
        project = self.ui.history()
        self.wait(lambda: not project.job)
        self.assertEqual(project.selected().revision, 3)
        for command in ("log-search", "log"):
            argv, cwd, env = self.command(command)
            subprocess.run(argv, cwd=cwd, env=env, check=True, timeout=10)
            control = project.entry if command == "log-search" else project.commits
            self.wait(lambda: project.root.focus_get() == control)
        file_log = self.ui.history(FILE)
        self.wait(lambda: not file_log.job)
        self.assertEqual(file_log.commits.get_children(), ("r2",))
        self.assertEqual(file_log.selected_path().path, "/trunk/" + FILE)
        other = self.ui.history("other.txt")
        self.wait(lambda: not other.job)
        self.key(other.commits, "<Down>")
        self.assertEqual(other.selected().revision, 2)
        self.assertEqual(other.selected_path().path, "/trunk/other.txt")
        other.root.destroy()
        argv, cwd, env = self.command("history")
        subprocess.run(argv, cwd=cwd, env=env, check=True, timeout=10)
        self.assertEqual(len([w for w in self.root.winfo_children() if isinstance(w, tk.Toplevel)]), 2)
        project.root.destroy()
        file_log.root.destroy()
        self.assertTrue(project.closed and file_log.closed)


if __name__ == "__main__":
    unittest.main()
