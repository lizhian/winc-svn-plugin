"""Working copy snapshots and explicit, file-only actions for the staging window."""
from dataclasses import dataclass, field
import os
from pathlib import Path
import stat
import subprocess
from urllib.parse import unquote
from xml.etree import ElementTree as ET

import svn_ui as api
from svn_ui import STAGED, text


@dataclass
class Snapshot:
    location: str
    rows: list
    files: set
    counts: dict
    folders: set = field(default_factory=set)

    def can_check(self, row):
        return row.path in self.files and (
            row.group == STAGED or (not row.group and row.code in "MADR?!"))

    def groups(self):
        groups = {}
        for row in self.rows:
            if row.code == "C":
                title = text("panel.conflicts")
            elif row.group and row.group != STAGED:
                title = text("script.changelist", name=row.group)
            elif row.code == "?":
                title = text("panel.untracked")
            else:
                title = text("panel.changes")
            groups.setdefault(title, []).append(row)
        return groups


def batches(names):
    # Leave room for quoting and the executable path on Windows.
    batch, size = [], 0
    for name in names:
        if batch and size + len(name) > 10000:
            yield batch
            batch, size = [], 0
        batch.append(name)
        size += len(name) + 5
    if batch:
        yield batch


def patch_counts(patch):
    """Read only hunk bodies. Lines in a hunk can themselves start with +++ or ---."""
    counts = {}
    path = header = None
    for line in patch.split(b"\n"):
        if line.startswith(b"@@ "):
            path = header
            added = removed = 0
            if path:
                added, removed = counts.get(path, (0, 0))
        elif path and line.startswith((b"+", b"-")):
            added += line.startswith(b"+")
            removed += line.startswith(b"-")
            counts[path] = added, removed
        elif line.startswith(b"--- "):
            header = str(Path(os.fsdecode(line[4:].split(b"\t", 1)[0])))
        elif not line.startswith((b" ", b"\\")):
            path = None
            if not line.startswith(b"+++ "):
                header = None
    return counts


def scan(cache):
    """Run off the UI thread. Reuse statistics only while file metadata matches."""
    entry = ET.fromstring(api.svn("info", "--xml", "--", ".")).find("entry")
    location = unquote(entry.findtext("relative-url", "^/")) + "  ·  r" + entry.get("revision", "?")
    rows = sorted(api.changes(), key=lambda r: (r.code == "?", r.path.casefold()))
    files, folders, counts, changed, keys = set(), set(), {}, [], {}
    for row in rows:
        name = row.path
        try:
            info = Path(name).lstat()
        except FileNotFoundError:
            if row.code not in "D!":
                continue
            if api.svn("info", "--show-item", "kind", "--", api.peg(name)).strip() != b"file":
                continue
            info = None
        if info and not stat.S_ISREG(info.st_mode):
            if stat.S_ISDIR(info.st_mode):
                folders.add(name)
            continue
        files.add(name)
        if row.code not in "MADR?" or (info and info.st_size > 2 * 1024 * 1024):
            continue
        key = (name, row.code, info and info.st_size, info and info.st_mtime_ns,
               info and info.st_ctime_ns, entry.get("revision"))
        keys[name] = key
        if key in cache:
            counts[name] = cache[key]
        elif row.code == "?":
            try:
                data = Path(name).read_bytes()
            except OSError:
                continue
            if b"\0" not in data:
                counts[name] = (len(data.splitlines()), 0)
        else:
            changed.append(name)
    for batch in batches(changed):
        try:
            # Unlike status, diff takes literal paths without an empty peg suffix.
            patch = api.svn("diff", "--internal-diff", "--ignore-properties", "--depth",
                            "empty", "--", *("./" + name for name in batch))
            counts.update(patch_counts(patch))
        except subprocess.CalledProcessError:
            # Statistics are optional, e.g. a native client can reject a path.
            continue
    cache.clear()
    cache.update((keys[name], counts.get(name)) for name in keys)
    return Snapshot(location, rows, files, counts, folders)


def add_folder(row):
    # Let SVN enumerate the contents (and respect its ignore rules) only after
    # the user explicitly authorizes adding this one directory.
    name = api.local_path(row.path)
    if (row.code != "?" or not Path(name).is_dir() or (Path(name) / ".svn").exists()
            or next(api.changes(name), None) != row):
        raise ValueError(text("panel.stale"))
    api.svn("add", "--depth", "empty", "--", api.peg(name))


def set_checked(selected, checked):
    """Apply exactly the paths clicked. Never silently steal another changelist."""
    current = {r.path: r for r in api.changes()}
    if any(current.get(r.path) != r for r in selected):
        raise ValueError(text("panel.stale"))
    names = [api.local_path(r.path) for r in selected]
    if not checked:
        for batch in batches(names):
            api.svn("changelist", "--remove", "--changelist", STAGED, "--depth", "empty",
                    "--", *map(api.peg, batch))
        return
    if any(r.group for r in selected):
        raise ValueError(text("script.alreadyGrouped"))
    for row in selected:
        if row.code not in "MADR?!" or Path(row.path).is_dir():
            raise ValueError(text("script.modifiedFile"))
        if row.code in "!D":
            api.require_versioned_file(row.path)
    for batch in batches([r.path for r in selected if r.code == "?"]):
        api.svn("add", "--depth", "empty", "--", *map(api.peg, batch))
    for row in selected:
        if row.code == "!":
            if os.path.lexists(row.path):
                raise ValueError(text("panel.stale"))
            api.svn("delete", "--keep-local", "--", api.peg(row.path))
    for batch in batches(names):
        api.svn("changelist", STAGED, "--depth", "empty", "--", *map(api.peg, batch))


def staged_scope(rows):
    staged = [r for r in rows if r.group == STAGED]
    if any(r.code not in "MADRC " for r in staged):
        raise ValueError(text("panel.stale"))
    paths = set(api.commit_targets("staged", rows))
    return sorted((r.path, r.code) for r in rows if r.path in paths)


def commit_checked(approved, message):
    # The confirmation dialog can stay open while another client changes the WC.
    # Never re-expand the selection after the user has approved the path list.
    if staged_scope(list(api.changes())) != approved:
        raise ValueError(text("panel.stale"))
    names = [api.local_path(name) for name, _ in approved]
    return api.commit_files(names, message)
