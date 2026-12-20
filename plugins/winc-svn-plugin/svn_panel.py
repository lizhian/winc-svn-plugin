"""Local, line-delimited JSON bridge for the CPUI executable. No network listener."""
from concurrent.futures import ThreadPoolExecutor
from contextlib import contextmanager
import errno
import hashlib
import os
from pathlib import Path
import re
import stat
import subprocess
import tempfile
import json
import sys
from threading import Event, Lock, Thread
from urllib.parse import unquote

import svn_ui as api
from svn_ui import text
from panel_data import add_folder, commit_checked, scan, set_checked, staged_scope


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


def display_info(report):
    """Decode printable UTF-8 in SVN URL paths without changing URL delimiters or local paths."""
    def character(match):
        try:
            value = unquote(match[0], errors="strict")
        except UnicodeDecodeError:
            return match[0]
        return value if value.isprintable() else match[0]

    def link(match):
        # Only multibyte characters. Keep ASCII escapes such as %2F, %23 and %25 intact.
        return match[1] + re.sub(r"(?i)%[c-f][0-9a-f](?:%[89ab][0-9a-f]){1,3}", character, match[2])

    # Match values instead of localized field names, including relative URLs starting with ^/.
    return re.sub(r"(?im)^([^:：\r\n]+[:：][ \t]*(?:\^|(?:https?|file|svn(?:\+[\w.-]+)?)://[^/\s?#]*))"
                  r"(/[^\s?#]*)", link, report)


class Backend:
    def __init__(self, target):
        self.target = target
        self.cache = {}
        self.snapshot = None
        self.limit = int(os.getenv("SVN_PANEL_LOG_LIMIT", "50"))
        self.entries = {}
        self.approved = None

    def refresh(self):
        self.snapshot = data = scan(self.cache)
        return {"location": data.location, "groups": [
            {"title": title, "files": [
                {"row": row, "checkable": data.can_check(row), "file": row.path in data.files,
                 "folder": row.path in data.folders, "counts": data.counts.get(row.path)}
                for row in members]}
            for title, members in data.groups().items()]}

    def log(self, request, cancelled):
        before = request.get("before")
        rows, more = api.read_log(self.target, self.limit, request["query"], before, cancelled=cancelled)
        if not before:
            self.entries.clear()
            self.relative = None
            if self.target != "." and rows:
                url = api.svn("info", "--show-item", "relative-url", "--", api.peg(self.target), report=False)
                self.relative = unquote(url.decode().strip().removeprefix("^"))
        records = []
        for entry in rows:
            self.entries[entry.revision] = entry
            index = next((i for i, p in enumerate(entry.paths) if p.path == self.relative), None)
            if index is not None and entry.paths[index].source:
                self.relative = entry.paths[index].source
            records.append(dict(entry._asdict(), selected=index))
        return {"entries": records, "more": more}

    def handle(self, request, cancelled):
        op = request["op"]
        if op == "info":
            # Preserve the human-readable report, including fields added by newer clients.
            # The copy action must work independently of the client's output language.
            report = api.svn("info", "--", ".", report=False)
            try:
                url = api.svn("info", "--show-item", "url", "--", ".", report=False).decode().strip()
            except subprocess.CalledProcessError:
                url = ""  # Older clients can still show and copy the complete report.
            try:
                content = report.decode("utf-8")
            except UnicodeDecodeError:
                content = report.decode("mbcs" if os.name == "nt" else "utf-8", "replace")
            return {"text": display_info(content.replace("\r\n", "\n")), "url": url}
        if op == "log":
            return self.log(request, cancelled)
        if op == "diff":
            entry = self.entries[request["revision"]]
            index = request.get("index")
            change = entry.paths[index] if index is not None else None
            return api.log_diff(entry.revision, change).decode("utf-8", "replace") or text("log.noDiff")
        if op == "refresh":
            if request.get("force"):
                self.cache.clear()
            return self.refresh()
        if op == "set":
            rows = [api.Change(*r) for r in request["rows"]]
            set_checked(rows, request["checked"])
            return self.refresh()
        if op in ("folder", "revert"):
            row = api.Change(*request["row"])
            if op == "folder":
                add_folder(row)
            else:
                name = api.local_path(row.path)
                if next(api.changes(name), None) != row:
                    raise ValueError(text("panel.stale"))
                api.revert(name)
            return self.refresh()
        if op in ("prepare", "preview"):
            scope = staged_scope(self.snapshot.rows)
            if scope != staged_scope(list(api.changes())):
                raise ValueError(text("panel.stale"))
            if op == "preview":
                return b"".join(api.file_diffs([name for name, _ in scope])).decode("utf-8", "replace")
            self.approved = scope, request["message"]
            return scope
        if op == "commit":
            if self.approved is None:
                raise ValueError(text("panel.stale"))
            approved, message = self.approved
            self.approved = None
            return commit_checked(approved, message).decode("utf-8", "replace").strip()
        if op in ("compare", "open", "merge"):
            args = ("BASE",) if op == "compare" else ()
            api.main(op, request["path"], *args)
            return None
        raise ValueError(text("script.unknownAction"))


def serve(focus, target):
    scope = ""
    if focus == "info":
        scope = "\0info"
    elif focus in ("log", "search", "history"):
        scope = "\0log\0" + os.path.normcase(target)
    with window_session(focus, scope) as signal:
        if signal is None:
            print('{"reuse":true}', flush=True)
            return
        backend = Backend(target)
        stopped, cancel = Event(), Event()
        output = Lock()

        def send(value):
            with output:
                if not stopped.is_set():
                    print(json.dumps(value, ensure_ascii=False), flush=True)

        def watch_focus():
            while not stopped.wait(.2):
                signal.seek(1)
                key = signal.read(1)
                if key in (b"K", b"0"):
                    signal.seek(1)
                    signal.write(b" ")
                    send({"op": "focus", "data": key == b"K"})

        def respond(request, cancelled):
            try:
                data = backend.handle(request, cancelled)
            except Exception as error:
                send({"op": request["op"], "error": error_message(error)})
            else:
                send({"op": request["op"], "data": data})

        send({"focus": focus, "target": target, "project": Path.cwd().name,
              "light": os.getenv("SVN_PANEL_THEME") == "light", "strings": api.translations})
        watcher = Thread(target=watch_focus, daemon=True)
        watcher.start()
        # Serialize WC operations. Native diffs wait for their Winc tabs independently.
        jobs = ThreadPoolExecutor(max_workers=1)
        editors = ThreadPoolExecutor()
        try:
            for line in sys.stdin:
                request = json.loads(line)
                if request["op"] == "cancel":
                    cancel.set()
                else:
                    if request["op"] == "log":
                        cancel = Event()
                    pool = editors if request["op"] in ("open", "compare", "merge") else jobs
                    pool.submit(respond, request, cancel)
        finally:
            stopped.set()
            cancel.set()
            watcher.join()
            jobs.shutdown(wait=True, cancel_futures=True)
            editors.shutdown(wait=False, cancel_futures=True)
