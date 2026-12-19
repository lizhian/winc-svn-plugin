"""A read-only, paged SVN log for a working copy or a single file."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import ExitStack
from functools import partial
import os
from pathlib import Path
from threading import Event
import tkinter as tk
from tkinter import ttk, messagebox
from urllib.parse import unquote

import svn_ui as api
from svn_ui import text
from panel_list import MAC, MOD, Tool
from svn_panel import Window, error_message, window_session


def open_log(parent, target=".", focus="log"):
    # The staging window and Winc commands share a window per history target.
    with ExitStack() as stack:
        signal = stack.enter_context(window_session(focus, "\0log\0" + os.path.normcase(target)))
        if signal is None:
            return
        try:
            root = tk.Toplevel(parent) if parent else tk.Tk()
        except tk.TclError as exc:
            raise ValueError(text("panel.noTk") + "\n" + str(exc)) from None
        log = LogWindow(root, target, focus, signal)
        if parent:
            # Closing the staging window also destroys its child windows.
            log.session = stack.pop_all()
            return log
        root.mainloop()


class LogWindow(Window):
    def __init__(self, root, target=".", focus="log", signal=None):
        super().__init__(root)
        self.signal, self.next_focus = signal, 0
        self.session = None
        self.target = target
        self.file_indices = {}
        self.limit = int(os.getenv("SVN_PANEL_LOG_LIMIT", "50"))
        self.entries, self.shown = [], {}
        self.query, self.more = "", False
        self.worker = ThreadPoolExecutor(max_workers=1)
        self.cancelled = Event()
        self.job = self.pending_search = self.poll_id = None
        self.closed = False
        s, p = self.px, self.p
        root.title(text("button.log") + " · " + (Path.cwd().name if target == "." else target))
        root.minsize(s(640), s(410))
        w = min(s(940), root.winfo_screenwidth() - s(64))
        h = min(s(675), root.winfo_screenheight() - s(100))
        root.geometry(f"{w}x{h}")
        self.styles()

        bar = tk.Frame(root, bg=p["bg"])
        bar.pack(fill="x", padx=s(14), pady=s(12))
        Tool(bar, self, "refresh", self.refresh, icon=True).pack(side="right")
        Tool(bar, self, text("log.search"), self.search, primary=True).pack(side="right", padx=s(8))
        field = tk.Frame(bar, bg=p["field"], highlightthickness=1, highlightbackground=p["edge"],
                         highlightcolor=p["accent"])
        field.pack(side="right", fill="y")
        self.term = tk.StringVar(master=root)
        self.entry = tk.Entry(field, bg=p["field"], fg=p["fg"], textvariable=self.term,
                              font=self.small, insertbackground=p["fg"], selectbackground=p["selected"],
                              selectforeground=p["fg"], width=31, relief="flat", bd=0, highlightthickness=0)
        self.entry.pack(side="left", fill="y", padx=(s(8), 0), pady=s(3))
        self.placeholder = tk.Label(self.entry, text=text("log.hint"), bg=p["field"], fg=p["muted"],
                                    font=self.small, padx=0, pady=0, cursor="xterm")
        self.placeholder.bind("<Button-1>", lambda e: self.find())
        self.clear_button = tk.Label(field, text="×", font=self.body, fg=p["sub"], bg=p["field"],
                                     cursor="hand2", padx=s(6))
        self.clear_button.pack(side="right")
        self.clear_button.bind("<Button-1>", lambda e: self.clear())
        self.entry.bind("<Return>", lambda e: self.shortcut(self.search))
        self.entry.bind("<Down>", lambda e: self.shortcut(self.commits_focus))
        self.term.trace_add("write", self.filter)
        tk.Label(bar, text="SVN", font=self.small, bg=p["soft"], fg=p["accent"],
                 padx=s(8), pady=s(3)).pack(side="left")
        title = Path.cwd().name if target == "." else Path(target).name
        tk.Label(bar, text=title, font=self.body, fg=p["fg"], bg=p["bg"],
                 anchor="w").pack(side="left", padx=s(9), fill="x", expand=True)

        self.split = tk.PanedWindow(root, orient="vertical", bg=p["hover"], bd=0, sashwidth=s(5),
                                    sashrelief="flat", opaqueresize=True)
        self.split.pack(expand=True, fill="both")
        upper = tk.Frame(self.split, bg=p["bg"])
        self.split.add(upper, minsize=s(126), height=round(h*.53), stretch="always")
        paging = tk.Frame(upper, bg=p["bg"])
        paging.pack(side="bottom", fill="x", padx=s(13), pady=s(5))
        self.older = Tool(paging, self, text("log.older"), self.next_page)
        self.older.pack(side="right")
        self.status = tk.Label(paging, anchor="w", bg=p["bg"], fg=p["sub"], font=self.small)
        self.status.pack(side="left", fill="x", expand=True)
        self.commits = self.table(upper, [
            ("rev", text("log.revision"), 92, False),
            ("summary", text("log.summary"), 225, True),
            ("author", text("log.author"), 144, False),
            ("date", text("log.date"), 182, False)])
        self.commits.bind("<<TreeviewSelect>>", self.select)
        self.bind_table(self.commits, self.revision_diff, self.copy_revision)
        self.empty = tk.Label(self.commits, text="", font=self.body, bg=p["bg"], fg=p["sub"])

        details = tk.PanedWindow(self.split, orient="horizontal", bg=p["hover"], bd=0,
                                 sashwidth=s(5), sashrelief="flat", opaqueresize=True)
        self.split.add(details, minsize=s(145), height=round(h*.38), stretch="always")
        left = tk.Frame(details, bg=p["bg"], padx=s(15), pady=s(10))
        right = tk.Frame(details, bg=p["bg"], padx=s(10), pady=s(10))
        details.add(left, width=round(w*.46), minsize=s(240), stretch="always")
        details.add(right, width=round(w*.54), minsize=s(235), stretch="always")
        self.meta = tk.Label(left, font=self.small, fg=p["accent"], bg=p["bg"], anchor="w")
        self.meta.pack(fill="x", pady=(0, s(8)))
        footer = tk.Frame(left, bg=p["bg"])
        footer.pack(side="bottom", fill="x", pady=(s(8), 0))
        self.diff_button = Tool(footer, self, text("action.revision-diff"), self.revision_diff, primary=True)
        self.diff_button.pack(side="left")
        self.copy_button = Tool(footer, self, text("log.copyRev"), self.copy_revision)
        self.copy_button.pack(side="left", padx=s(6))
        self.message = tk.Text(left, bg=p["bg"], fg=p["fg"], height=1, width=1, wrap="word",
                               selectbackground=p["selected"], selectforeground=p["fg"],
                               font=self.body, bd=0, highlightthickness=0, padx=0, pady=0, spacing2=s(2),
                               state="disabled")
        self.scrollable(left, self.message)
        self.path_header = tk.Label(right, font=self.small, bg=p["bg"], fg=p["sub"], anchor="w")
        self.path_header.pack(fill="x", padx=s(4), pady=(0, s(6)))
        self.paths = self.table(right, [("action", "", 34, False), ("path", "", 180, True)], headings=False)
        for letter, color in (("A", "plus"), ("D", "minus"), ("M", "accent"), ("R", "warn")):
            self.paths.tag_configure(letter, foreground=p[color])
        self.bind_table(self.paths, self.file_diff, self.copy_path)
        for key, action in [(f"{MOD}-f", self.find), (f"{MOD}-w", root.destroy),
                            (f"{MOD}-r", self.refresh), ("F5", self.refresh), ("Escape", self.escape)]:
            root.bind("<" + key + ">", lambda e, fn=action: self.shortcut(fn))
        root.bind("<Destroy>", self.destroy, add="+")
        self.filter()
        self.refresh()
        self.poll_id = root.after(50, self.poll)
        root.after_idle(self.show, focus == "search")

    def styles(self):
        p, s = self.p, self.px
        style = ttk.Style(self.root)
        if style.theme_use() != "clam":
            style.theme_use("clam")
        style.layout("Log.Treeview", [("Treeview.treearea", {"sticky": "nswe"})])
        style.configure("Log.Treeview", font=self.small, background=p["bg"], fieldbackground=p["bg"],
                        foreground=p["fg"], rowheight=max(s(29), self.small.metrics("linespace")+s(7)),
                        borderwidth=0)
        style.map("Log.Treeview", background=[("selected", p["selected"])],
                  foreground=[("selected", p["fg"])])
        style.configure("Log.Treeview.Heading", font=self.small, foreground=p["sub"],
                        background=p["hover"], lightcolor=p["hover"], darkcolor=p["hover"],
                        bordercolor=p["hover"], relief="flat", padding=(s(5), s(5)))
        style.map("Log.Treeview.Heading", background=[("active", p["hover"])])
        for direction in ("Vertical", "Horizontal"):
            name = f"Log.{direction}.TScrollbar"
            style.configure(name, arrowsize=s(9), troughcolor=p["bg"], background=p["edge"],
                            arrowcolor=p["muted"], lightcolor=p["edge"], darkcolor=p["edge"],
                            bordercolor=p["bg"])
            style.map(name, background=[("active", p["muted"])])

    def scrollable(self, parent, body, horizontal=False):
        def add(axis, direction, side):
            scroll = ttk.Scrollbar(parent, orient=direction.lower(), command=getattr(body, axis+"view"),
                                   style=f"Log.{direction}.TScrollbar")

            def position(first, last):
                if float(first) <= 0 and float(last) >= 1:
                    scroll.pack_forget()
                elif not scroll.winfo_manager():
                    scroll.pack(side=side, fill=axis, before=body)
                scroll.set(first, last)

            body.configure(**{axis+"scrollcommand": position})

        body.pack(fill="both", expand=True)
        add("y", "Vertical", "right")
        if horizontal:
            add("x", "Horizontal", "bottom")

    def table(self, parent, columns, headings=True):
        tree = ttk.Treeview(parent, columns=[c[0] for c in columns], style="Log.Treeview",
                            show="headings" if headings else "", selectmode="browse", height=1)
        for key, title, width, stretch in columns:
            tree.column(key, width=self.px(width), minwidth=self.px(min(width, 85)), stretch=stretch,
                        anchor="center" if key in ("rev", "action") else "w")
            tree.heading(key, text=title, anchor="center" if key == "rev" else "w")
        self.scrollable(parent, tree, horizontal=not headings)
        return tree

    def bind_table(self, tree, open_item, copy):
        tree.bind("<Return>", lambda e: self.shortcut(open_item))
        tree.bind("<Double-Button-1>", lambda e: open_item() if tree.identify_row(e.y) else None)
        tree.bind(f"<{MOD}-c>", lambda e: self.shortcut(copy))
        tree.bind("<Button-2>" if MAC else "<Button-3>", lambda e: self.context(e, tree, open_item, copy))

    def context(self, event, tree, open_item, copy):
        key = tree.identify_row(event.y)
        if not key:
            return
        tree.selection_set(key)
        if tree is self.commits:
            self.select()
        if hasattr(self, "menu"):
            self.menu.destroy()
        self.menu = tk.Menu(self.root, tearoff=False)
        self.menu.add_command(label=text("action.revision-diff"), command=open_item)
        self.menu.add_command(label=text("log.copyRev") if tree == self.commits else text("panel.copy"),
                              command=copy)
        self.menu.tk_popup(event.x_root, event.y_root)

    def show(self, search=False):
        self.root.deiconify()
        self.root.lift()
        (self.entry if search else self.commits).focus_force()
        if search:
            self.find()

    def find(self):
        self.entry.focus_set()
        self.entry.selection_range(0, "end")

    def commits_focus(self):
        self.commits.focus_set()

    def escape(self):
        if self.term.get():
            self.clear()
        else:
            self.root.destroy()

    def clear(self):
        self.term.set("")
        self.find()

    def filter(self, *_):
        query = self.term.get().strip()
        if self.term.get():
            self.placeholder.place_forget()
            self.clear_button.configure(text="×", cursor="hand2")
        else:
            self.placeholder.place(x=1, rely=.5, anchor="w")
            self.clear_button.configure(text=" ", cursor="")
        if not query and self.query:
            self.search()
        else:
            self.display()

    def refresh(self):
        self.search()

    def search(self):
        query = self.term.get().strip()
        if self.job:
            self.cancelled.set()
            self.pending_search = query
        else:
            self.fetch(query)

    def next_page(self):
        if self.more and not self.job:
            self.fetch(self.query, self.entries[-1].revision)

    def fetch(self, query, before=None):
        target, limit, cancelled = self.target, self.limit, self.cancelled

        def read():
            rows, more = api.read_log(target, limit, query, before, cancelled=cancelled)
            path = None
            if target != "." and rows:
                url = api.svn("info", "--show-item", "relative-url", "--", api.peg(target), report=False)
                path = unquote(url.decode().strip().removeprefix("^"))
            return rows, more, path

        def loaded(result):
            records, self.more, path = result
            self.entries = self.entries + records if before else records
            # A verbose file log includes every other path committed alongside
            # the file. Keep the requested file selected, including across moves.
            self.file_indices.clear()
            if path:
                for entry in self.entries:
                    for index, change in enumerate(entry.paths):
                        if change.path == path:
                            self.file_indices[entry.revision] = index
                            path = change.source or path
                            break
            self.query = query
            if query and not self.term.get().strip():
                self.pending_search = ""
            self.display()
            if before:
                for record in records:
                    key = "r" + str(record.revision)
                    if key in self.shown:
                        self.commits.see(key)
                        break
        self.cancelled.clear()
        self.run(read, loaded)

    def run(self, task, done):
        self.job = self.worker.submit(task), done
        self.status.configure(text=text("log.loading"), fg=self.p["sub"])
        self.empty.configure(text=text("log.loading"))
        self.buttons()

    def poll(self):
        self.poll_id = None
        request = self.request()
        if request:
            self.show(request == b"K")
            self.refresh()
        if self.job and self.job[0].done():
            future, done = self.job
            self.job = None
            try:
                result = future.result()
            except Exception as exc:
                self.empty.configure(text=text("log.failed"))
                self.status.configure(text=text("log.failed"), fg=self.p["minus"])
                messagebox.showerror(text("button.log"), error_message(exc), parent=self.root)
            else:
                done(result)
            if self.closed:
                return
            self.buttons()
            if self.pending_search is not None:
                query, self.pending_search = self.pending_search, None
                self.fetch(query)
        self.poll_id = self.root.after(60, self.poll)

    def display(self):
        previous = self.commits.focus()
        needle = self.term.get().strip().casefold()
        local = needle and needle != self.query.casefold()
        self.shown = {}
        self.commits.delete(*self.commits.get_children())
        for entry in self.entries:
            number = "r" + str(entry.revision)
            if local and not entry.matches(needle):
                continue
            self.shown[number] = entry
            summary = entry.message.strip().partition("\n")[0] or text("log.noMessage")
            self.commits.insert("", "end", iid=number, values=(number, summary, entry.author or "—", entry.date))
        if self.shown:
            current = previous if previous in self.shown else next(iter(self.shown))
            self.commits.selection_set(current)
            self.commits.focus(current)
            self.commits.see(current)
            self.empty.place_forget()
        else:
            self.empty.configure(text=text("log.empty"))
            self.empty.place(relx=.5, rely=.55, anchor="center")
        count = text("log.count", count=len(self.shown))
        if local:
            count += "   ·   " + text("log.enter")
        if not self.job:
            self.status.configure(text=count, fg=self.p["sub"])
        self.select()

    def selected(self):
        selected = self.commits.selection()
        return self.shown.get(selected[0]) if selected else None

    def select(self, event=None):
        entry = self.selected()
        self.paths.delete(*self.paths.get_children())
        self.message.configure(state="normal")
        self.message.delete("1.0", "end")
        self.meta.configure(text="")
        self.path_header.configure(text=text("log.paths", count=len(entry.paths) if entry else 0))
        if entry:
            self.meta.configure(text=f"r{entry.revision}  ·  {entry.author or '—'}  ·  {entry.date}")
            self.message.insert("1.0", entry.message or text("log.noMessage"))
            width = self.px(130)
            for i, change in enumerate(entry.paths):
                path = change.path
                if change.source:
                    path += f"  ←  {change.source}@{change.source_revision}"
                width = max(width, self.small.measure(path) + self.px(14))
                self.paths.insert("", "end", iid=str(i), values=(change.action, path), tags=(change.action,))
            self.paths.column("path", minwidth=width)
            self.paths.xview_moveto(0)
            if entry.paths:
                key = str(self.file_indices.get(entry.revision, 0))
                self.paths.selection_set(key)
                self.paths.focus(key)
                self.paths.see(key)
        self.message.configure(state="disabled")
        self.buttons()

    def buttons(self):
        selected = self.selected() is not None
        self.older.enable(self.more and not self.job)
        self.copy_button.enable(selected)
        self.diff_button.enable(selected and not self.job)

    def copy(self, value):
        self.root.clipboard_clear()
        self.root.clipboard_append(value)

    def copy_revision(self):
        if self.selected():
            self.copy(str(self.selected().revision))

    def selected_path(self):
        keys = self.paths.selection()
        if keys and self.selected():
            return self.selected().paths[int(keys[0])]

    def copy_path(self):
        change = self.selected_path()
        if change:
            self.copy(change.path)

    def file_diff(self):
        change = self.selected_path()
        if change:
            self.revision_diff(change)

    def revision_diff(self, change=None):
        entry = self.selected()
        if not entry or self.job:
            return
        title = f"r{entry.revision} · " + (change.path if change else text("action.revision-diff"))

        def finished(data):
            self.status.configure(text=text("log.count", count=len(self.shown)))
            self.viewer(title, data or text("log.noDiff").encode())
        self.run(partial(api.log_diff, entry.revision, change), finished)

    def destroy(self, event):
        if event.widget is not self.root:
            return
        self.closed = True
        self.cancelled.set()
        if self.poll_id is not None:
            self.root.after_cancel(self.poll_id)
        self.worker.shutdown(wait=False, cancel_futures=True)
        if self.session:
            self.session.close()
