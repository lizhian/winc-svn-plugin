"""Standalone SVN changes and commit window, launched only on local workspaces."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import errno
from functools import partial
import hashlib
import os
from pathlib import Path
import stat
import subprocess
import tempfile
import tkinter as tk
from tkinter import font, messagebox
import time

import svn_ui as api
from svn_ui import STAGED, text
from panel_data import Snapshot, add_folder, commit_checked, scan, set_checked, staged_scope
from panel_list import DARK, LIGHT, MAC, MOD, FileList, Tool, fit, rounded


@contextmanager
def window_session(focus, scope=""):
    """Lock byte 0 while the window lives. Byte 1 only requests a focus change."""
    user = str(os.getuid()) if os.name != "nt" else "local"
    folder = Path(tempfile.gettempdir(), "winc-svn-panel-" + user)
    folder.mkdir(mode=0o700, exist_ok=True)
    info = folder.lstat()
    if not stat.S_ISDIR(info.st_mode) or (os.name != "nt" and (
            info.st_uid != os.getuid() or info.st_mode & 0o077)):
        raise PermissionError(str(folder))
    identity = os.path.normcase(os.getcwd()) + scope
    key = hashlib.sha256(os.fsencode(identity)).hexdigest()
    path = folder / key
    flags = os.O_RDWR | os.O_CREAT | getattr(os, "O_NOFOLLOW", 0) | getattr(os, "O_BINARY", 0)
    with os.fdopen(os.open(path, flags, 0o600), "r+b", buffering=0) as signal:
        try:
            if os.name == "nt":
                import msvcrt
                msvcrt.locking(signal.fileno(), msvcrt.LK_NBLCK, 1)
            else:
                import fcntl
                fcntl.flock(signal, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except OSError as exc:
            if exc.errno not in (errno.EACCES, errno.EAGAIN):
                raise
            signal.seek(1)
            signal.write(b"K" if focus in ("commit", "search") else b"0")
            yield None
            return
        signal.seek(1)
        signal.write(b" ")
        yield signal
    try:
        path.unlink(missing_ok=True)
    except PermissionError:
        pass  # A newly opened window may already own the file on Windows.


def error_message(error):
    if isinstance(error, subprocess.CalledProcessError) and error.stderr:
        msg = error.stderr.decode("utf-8", errors="replace").strip()
        if "E721113" in msg:
            msg = text("script.windowsEncoding") + "\n" + msg
        return msg
    return str(error)


class Window:
    def __init__(self, root):
        self.root = root
        self.p = p = LIGHT if os.getenv("SVN_PANEL_THEME") == "light" else DARK
        self.scale = max(1, root.winfo_fpixels("1i") / 96)
        s = self.px
        if MAC:
            try:
                root.update_idletasks()
                root.tk.call("::tk::unsupported::MacWindowStyle", "appearance", root._w,
                             "darkaqua" if p is DARK else "aqua")
            except tk.TclError:
                pass  # Older Aqua builds follow the OS title bar.
        family = "Helvetica Neue" if MAC else font.nametofont("TkDefaultFont").actual("family")
        self.body = font.Font(family=family, size=-s(15))
        self.small = font.Font(family=family, size=-s(14))
        self.icon = font.Font(family=family, size=-s(19))
        root.configure(bg=p["bg"])

    def request(self):
        if not self.signal or time.monotonic() < self.next_focus:
            return
        self.next_focus = time.monotonic() + .2
        self.signal.seek(1)
        request = self.signal.read(1)
        if request in (b"K", b"0"):
            self.signal.seek(1)
            self.signal.write(b" ")
            return request

    def px(self, n):
        return round(n * self.scale)

    def shortcut(self, callback):
        callback()
        return "break"

    def viewer(self, title, data, approve=None):
        s, p = self.px, self.p
        dialog = tk.Toplevel(self.root, bg=p["bg"])
        dialog.title(title)
        dialog.geometry(f"{s(600)}x{s(430)}")
        dialog.transient(self.root)
        footer = tk.Frame(dialog, bg=p["bg"])
        footer.pack(side="bottom", fill="x", padx=s(12), pady=s(10))
        scroll = tk.Scrollbar(dialog)
        scroll.pack(side="right", fill="y")
        body = tk.Text(dialog, bg=p["bg"], fg=p["fg"], font=self.small if approve else "TkFixedFont",
                       bd=0, highlightthickness=0, padx=s(12), pady=s(10), wrap="char",
                       yscrollcommand=scroll.set)
        body.pack(fill="both", expand=True)
        scroll.configure(command=body.yview)
        body.tag_configure("add", foreground=p["plus"])
        body.tag_configure("delete", foreground=p["minus"])
        for line in data.decode("utf-8", errors="replace").splitlines(keepends=True):
            tag = "add" if line.startswith("+") else "delete" if line.startswith("-") else ""
            body.insert("end", line, tag)
        body.configure(state="disabled")
        dialog.bind("<Escape>", lambda e: dialog.destroy())
        if approve:
            self.modal = True
            dialog.grab_set()
            dialog.bind("<Destroy>", lambda e: setattr(self, "modal", False) if e.widget == dialog else None)
            Tool(footer, self, text("action.commit"), lambda: (dialog.destroy(), approve()),
                 primary=True).pack(side="right")
        cancel = Tool(footer, self, text("panel.cancel") if approve else text("panel.close"), dialog.destroy)
        cancel.pack(side="right", padx=s(6))
        cancel.focus_set()


class Panel(Window):
    def __init__(self, root, focus="files", signal=None):
        super().__init__(root)
        p, s = self.p, self.px
        root.title("SVN · " + Path.cwd().name)
        root.minsize(s(385), s(350))
        root.geometry(f"{s(570)}x{min(s(775), root.winfo_screenheight()-s(110))}")
        root.protocol("WM_DELETE_WINDOW", self.close)
        self.data = Snapshot("", [], set(), {})
        self.empty = text("panel.loading")
        self.cache, self.desired = {}, {}
        self.busy = self.locked = self.closed = False
        self.ready = self.modal = False
        self.worker = ThreadPoolExecutor(max_workers=1)
        # winc --wait keeps temporary comparisons alive until their tabs close.
        self.editor = ThreadPoolExecutor()
        self.editing = {}
        self.result = None
        self.after_refresh = None
        self.last_scan = 0
        self.signal, self.next_focus = signal, 0
        self.menu = tk.Menu(root, tearoff=False)

        bar = tk.Frame(root, bg=p["bg"])
        bar.pack(fill="x", padx=s(14), pady=(s(9), 0))
        self.project = tk.Canvas(bar, bg=p["bg"], height=s(36), width=1, bd=0, highlightthickness=0)
        self.project.pack(side="left", expand=True, fill="x")
        self.project.bind("<Configure>", self.paint_project)
        self.more = Tool(bar, self, "more", self.options, icon=True)
        self.more.pack(side="right")
        Tool(bar, self, "fold", self.fold_all, icon=True).pack(side="right", padx=s(2))
        Tool(bar, self, "refresh", self.refresh, icon=True).pack(side="right", padx=s(3))
        Tool(bar, self, "history", self.history, icon=True).pack(side="right")
        self.location = tk.Canvas(root, bg=p["bg"], height=s(31), bd=0, highlightthickness=0)
        self.location.pack(fill="x", padx=s(14))
        self.location.bind("<Configure>", self.paint_location)

        self.files = FileList(root, self)
        self.files.pack(fill="both", expand=True, padx=s(10), pady=(s(2), s(8)))
        self.box = box = tk.Frame(root, bg=p["field"], highlightthickness=1,
                                  highlightbackground=p["edge"], highlightcolor=p["accent"])
        box.pack(side="bottom", fill="x", padx=s(12), pady=(0, s(12)))
        self.summary = tk.Label(box, bg=p["field"], fg=p["sub"], font=self.small, anchor="w")
        self.summary.pack(fill="x", padx=s(9), pady=(s(7), 0))
        self.message = tk.Text(box, font=self.body, wrap="word", undo=True, width=1, height=3,
                               bg=p["field"], fg=p["fg"], relief="flat", bd=0, highlightthickness=0,
                               selectbackground=p["selected"], insertbackground=p["fg"], padx=0, pady=0)
        self.message.pack(fill="x", padx=s(10), pady=s(6))
        hint = text("panel.placeholder", shortcut="⌘↩" if MAC else "Ctrl+Enter")
        self.hint = tk.Label(self.message, text=hint, font=self.body, padx=0, pady=0,
                             bg=p["field"], fg=p["muted"], cursor="xterm")
        self.hint.bind("<Button-1>", lambda e: self.message.focus_set())
        self.message.bind("<<Modified>>", self.modified)
        self.message.bind("<FocusIn>", lambda e: self.box.configure(highlightbackground=p["accent"]))
        self.message.bind("<FocusOut>", lambda e: self.box.configure(highlightbackground=p["edge"]))
        self.message.bind("<Tab>", self.focus_next)
        self.message.bind("<Escape>", lambda e: self.files.focus_set())
        buttons = tk.Frame(box, bg=p["field"])
        buttons.pack(fill="x", padx=s(7), pady=(s(2), s(7)))
        self.commit_button = Tool(buttons, self, text("action.commit"), self.confirm_commit, primary=True)
        self.commit_button.pack(side="left")
        self.preview_button = Tool(buttons, self, text("action.preview"), self.preview)
        self.preview_button.pack(side="left", padx=s(5))
        self.status = tk.Label(buttons, bg=p["field"], fg=p["muted"], font=self.small, anchor="e")
        self.status.pack(side="right", fill="x", expand=True, padx=s(5))

        root.bind("<Command-9>" if MAC else "<Alt-9>", lambda e: self.shortcut(self.history))
        for key, callback in [(f"{MOD}-k", self.message.focus_set), ("F5", self.refresh),
                              (f"{MOD}-r", self.refresh), (f"{MOD}-w", self.close),
                              ("Command-0" if MAC else "Alt-0", self.files.focus_set)]:
            root.bind("<" + key + ">", lambda e, fn=callback: self.shortcut(fn))
        # Bind before the Text class so submitting does not insert a newline.
        for widget in (self.message, self.files, root):
            widget.bind(f"<{MOD}-Return>", lambda e: self.shortcut(self.confirm_commit))
        if MAC:
            root.createcommand("tk::mac::Quit", self.close)
        self.sync()
        self.refresh()
        self.poll_id = self.root.after(45, self.poll)
        self.periodic_id = self.root.after(6000, self.periodic)
        self.root.bind("<FocusIn>", self.refocus, add="+")
        root.after_idle(self.show, focus)

    def show(self, focus):
        self.root.deiconify()
        self.root.lift()
        (self.message if focus == "commit" else self.files).focus_force()

    def paint_project(self, event):
        c, p, s = self.project, self.p, self.px
        c.delete("all")
        name = Path.cwd().name
        rounded(c, s(3), s(5), s(30), s(32), s(7), p["accent"])
        c.create_text(s(16), s(18), text=name[:2].upper(), font=self.small, fill=p["ink"])
        c.create_text(s(40), s(18), text=fit(self.body, name, event.width-s(45)),
                      anchor="w", font=self.body, fill=p["fg"])

    def paint_location(self, event=None):
        c, p, s = self.location, self.p, self.px
        c.delete("all")
        w = c.winfo_width()
        c.create_line(s(12), s(8), s(12), s(21), fill=p["sub"], width=s(2))
        c.create_line(s(12), s(19), s(21), s(18), s(21), s(10),
                      smooth=True, fill=p["sub"], width=s(2))
        for x, y in ((12, 8), (21, 9), (12, 22)):
            c.create_oval(s(x-2), s(y-2), s(x+2), s(y+2), fill=p["bg"], outline=p["sub"], width=s(2))
        c.create_text(s(40), s(16), anchor="w", text=fit(self.body, self.data.location, w-s(107), True),
                      font=self.body, fill=p["fg"])
        c.create_text(w-s(8), s(16), anchor="e", text="SVN", font=self.small, fill=p["muted"])

    def focus_next(self, event):
        event.widget.tk_focusNext().focus_set()
        return "break"

    def draft(self):
        return self.message.get("1.0", "end-1c")

    def modified(self, event):
        if self.message.edit_modified():
            self.message.edit_modified(False)
            self.sync()

    def checked(self, row):
        if row.path in self.desired:
            return self.desired[row.path][1]
        return row.group == STAGED

    def sync(self):
        staged = sum(self.checked(r) and r.code in "MADR?!" for r in self.data.rows)
        self.summary.configure(text=text("panel.selection", count=staged, total=len(self.data.rows)))
        ok = self.ready and staged > 0 and not self.locked and not self.desired
        self.preview_button.enable(ok)
        self.commit_button.enable(ok and bool(self.draft().strip()))
        if self.draft():
            self.hint.place_forget()
        else:
            self.hint.place(x=self.px(2), y=0)

    def start(self, task, done, label="", lock=False):
        self.busy, self.locked = True, lock
        if label:
            self.status.configure(text=label, fg=self.p["muted"])
        self.sync()
        self.result = (self.worker.submit(task), done)

    def poll(self):
        if self.closed:
            return
        self.poll_id = None
        request = None if self.modal else self.request()
        if request:
            self.show("commit" if request == b"K" else "files")
            self.refresh(True)
        if self.result and self.result[0].done():
            future, done = self.result
            self.result = None
            writing = self.locked or bool(self.desired)
            self.busy = self.locked = False
            self.message.configure(state="normal")
            try:
                value = future.result()
            except Exception as exc:
                self.after_refresh = None
                self.desired.clear()
                self.ready = done != self.loaded
                self.empty = text("panel.failed")
                self.status.configure(text="" if self.ready else self.empty, fg=self.p["minus"])
                self.files.paint()
                self.sync()
                self.show_error(exc)
                if writing:
                    self.refresh()
            else:
                done(value)
                self.flush()
                self.sync()
                if self.after_refresh and not self.busy:
                    callback, self.after_refresh = self.after_refresh, None
                    callback()
        for key, future in list(self.editing.items()):
            if future.done():
                del self.editing[key]
                if future.exception():
                    self.show_error(future.exception())
        if not self.closed:
            self.poll_id = self.root.after(45, self.poll)

    def show_error(self, exc):
        messagebox.showerror(text("dialog.changes"), error_message(exc), parent=self.root)

    def loaded(self, data):
        self.last_scan = time.monotonic()
        self.data, self.ready = data, True
        self.empty = text("panel.clean")
        self.paint_location()
        self.files.rebuild()
        self.status.configure(text="")

    def refresh(self, quiet=False):
        if self.busy or self.modal or self.closed:
            return
        if not quiet:
            self.cache.clear()
        self.start(partial(scan, self.cache), self.loaded, "" if quiet else text("panel.loading"))

    def refocus(self, event):
        if event.widget == self.root and self.ready and time.monotonic() - self.last_scan > 1:
            self.refresh(True)

    def periodic(self):
        if self.root.focus_displayof() and self.ready:
            self.refresh(True)
        self.periodic_id = self.root.after(6000, self.periodic)

    def defer(self, callback):
        # A focus-triggered scan can overlap a click or keyboard shortcut.
        # Execute it against the fresh list, never against an in-flight write.
        if self.result and self.result[1] == self.loaded:
            self.after_refresh = callback
        return self.busy or self.modal

    def toggle(self, rows, on=None):
        if not self.ready or self.locked:
            return
        rows = [r for r in rows if self.data.can_check(r)]
        if on is None:
            on = not all(self.checked(r) for r in rows)
        rows = [r for r in rows if self.checked(r) != on]
        if not rows:
            return
        missing = [r.path for r in rows if r.code == "!"]
        new = [r.path for r in rows if r.code == "?"]
        if on and missing and not self.ask(text("panel.delete"), missing):
            return
        if on and len(new) > 1 and not self.ask(text("panel.add"), new):
            return
        self.desired.update((r.path, (r, on)) for r in rows)
        self.files.paint()
        self.sync()
        self.flush()

    def flush(self):
        if self.busy or not self.desired:
            return
        self.desired = {path: (r, on) for path, (r, on) in self.desired.items()
                        if (r.group == STAGED) != on}
        if not self.desired:
            self.sync()
            return
        # Carry the clicked status through the queue. An external deletion
        # must never turn a queued "stage edit" into "schedule deletion".
        _, on = next(iter(self.desired.values()))
        batch = [row for row, target in self.desired.values() if target == on]

        def apply():
            set_checked(batch, on)
            return scan(self.cache)

        def finished(data):
            current = {r.path: r for r in data.rows}
            skipped = False
            for row in batch:
                latest = current.get(row.path)
                _, target = self.desired.pop(row.path)
                if latest and (latest.group == STAGED) != target:
                    if target != on and (not target or latest.code == row.code):
                        self.desired[row.path] = latest, target
                    else:
                        # SVN may report a skipped file without a failing exit code.
                        skipped = True
            self.loaded(data)
            if skipped:
                self.show_error(ValueError(text("panel.stale")))

        self.start(apply, finished, text("panel.saving"), lock=False)

    def ask(self, prompt, paths):
        self.modal = True
        try:
            details = "\n".join(paths[:10])
            if len(paths) > 10:
                details += "\n" + text("panel.more", count=len(paths)-10)
            return messagebox.askyesno(text("dialog.changes"), prompt + "\n\n" + details,
                                       parent=self.root, default="no")
        finally:
            self.modal = False

    def edit(self, row, action, *args):
        if row.path not in self.data.files:
            self.status.configure(text=text("panel.fileOnly"))
            return
        key = (row.path, action)
        if key not in self.editing:
            self.editing[key] = self.editor.submit(api.main, action, row.path, *args)

    def compare(self, row):
        if row.path in self.data.folders and row.code == "?":
            self.expand_folder(row)
        else:
            self.edit(row, "compare", "BASE")

    def open_file(self, row):
        if row.path in self.data.folders and row.code == "?":
            self.expand_folder(row)
        else:
            self.edit(row, "open")

    def expand_folder(self, row):
        if self.defer(lambda: self.expand_folder(row)) or row not in self.data.rows:
            return
        if self.ask(text("panel.folderConfirm"), [row.path]):
            self.start(partial(add_folder, row), self.changed, text("panel.saving"), lock=True)

    def context(self, item, members, x, y):
        menu = self.menu
        menu.delete(0, "end")
        if any(self.data.can_check(r) for r in members):
            menu.add_command(label=text("action.stage-selected"), command=lambda: self.toggle(members, True))
            menu.add_command(label=text("action.unstage-selected"), command=lambda: self.toggle(members, False))
        if not isinstance(item, str):
            if item.path in self.data.folders and item.code == "?":
                menu.add_command(label=text("panel.folder"), command=lambda: self.expand_folder(item))
            if item.path in self.data.files:
                menu.add_command(label=text("action.diff-selected"), command=lambda: self.compare(item))
                if item.code not in "D!":
                    menu.add_command(label=text("action.open-selected"), command=lambda: self.open_file(item))
                if item.code not in "?A":
                    menu.add_command(label=text("cmd.history"), command=lambda: self.history(item.path))
                if item.code == "C":
                    menu.add_command(label=text("cmd.merge"), command=lambda: self.edit(item, "merge"))
                if item.code not in "?~ ":
                    menu.add_command(label=text("action.revert-selected"), command=lambda: self.revert(item))
            menu.add_command(label=text("panel.copy"), command=lambda: self.copy_path(item.path))
        if menu.index("end") is not None:
            menu.tk_popup(x, y)

    def copy_path(self, path):
        self.root.clipboard_clear()
        self.root.clipboard_append(path)

    def options(self):
        menu = self.menu
        menu.delete(0, "end")
        menu.add_command(label=text("cmd.stage-all"), command=lambda: self.toggle(
            [r for r in self.data.rows if r.code in "MADR" and not r.group], True))
        menu.add_command(label=text("cmd.unstage-all"), command=lambda: self.toggle(self.data.rows, False))
        menu.add_separator()
        menu.add_command(label=text("panel.expand") if self.files.folded else text("panel.collapse"),
                         command=self.fold_all)
        menu.add_command(label=text("panel.refresh"), command=self.refresh)
        menu.add_command(label=text("button.log"), command=self.history)
        menu.tk_popup(self.more.winfo_rootx(), self.more.winfo_rooty()+self.more.winfo_height())

    def fold_all(self):
        self.files.folded = set() if self.files.folded else set(self.files.groups)
        self.files.rebuild()

    def revert(self, row):
        if self.defer(lambda: self.revert(row)) or row not in self.data.rows:
            return
        if not self.ask(text("confirm.revert-selected"), [row.path]):
            return
        self.start(lambda: api.revert(api.local_path(row.path)), self.changed,
                   text("panel.saving"), lock=True)

    def changed(self, value):
        self.refresh()

    def history(self, target="."):
        from svn_log import open_log
        return open_log(self.root, target)

    def preview(self):
        if not self.defer(self.preview) and self.preview_button.enabled:
            self.start(lambda: api.main("preview", "staged"),
                       self.preview_loaded, text("panel.loading"))

    def preview_loaded(self, data):
        self.status.configure(text="")
        self.viewer(text("action.preview"), data)

    def confirm_commit(self):
        if self.defer(self.confirm_commit) or not self.commit_button.enabled:
            return
        try:
            approved = staged_scope(self.data.rows)
        except ValueError as exc:
            self.show_error(exc)
            return
        message = self.draft()
        contents = (text("panel.confirm", count=len(approved)) + "\n\n" + message + "\n\n" +
                    "\n".join(f"{code}   {name}" for name, code in approved))

        def submit():
            self.message.configure(state="disabled")
            self.start(lambda: commit_checked(approved, message), self.committed,
                       text("panel.committing"), lock=True)

        self.viewer(text("dialog.commit"), contents.encode(), approve=submit)

    def committed(self, result):
        self.message.delete("1.0", "end")
        self.message.edit_reset()
        self.refresh()
        messagebox.showinfo(text("dialog.commit"), result.decode("utf-8", errors="replace").strip(),
                            parent=self.root)

    def close(self):
        if self.locked or self.desired:
            self.status.configure(text=text("panel.saving"))
            return
        if self.draft().strip() and not self.ask(text("panel.discard"), []):
            return
        self.closed = True
        if self.poll_id is not None:
            self.root.after_cancel(self.poll_id)
        self.root.after_cancel(self.periodic_id)
        if self.files.delay is not None:
            self.files.after_cancel(self.files.delay)
        self.after_refresh = self.result = None
        self.worker.shutdown(wait=False, cancel_futures=True)
        self.editor.shutdown(wait=False, cancel_futures=True)
        self.root.destroy()


def launch(focus="files", target="."):
    # Apple's obsolete Tk 8.5 can abort the interpreter inside Tk_Init.
    if tk.TkVersion < 8.6:
        raise ValueError(text("panel.noTk"))
    if focus in ("log", "history", "search"):
        from svn_log import open_log
        return open_log(None, target, focus)
    with window_session(focus) as signal:
        if signal is None:
            return
        try:
            root = tk.Tk()
        except tk.TclError as exc:
            raise ValueError(text("panel.noTk") + "\n" + str(exc)) from None
        Panel(root, focus, signal)
        root.mainloop()
