"""SVN operations shared by Winc commands and the staging window."""
import difflib
from datetime import datetime
import json
import locale
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
from typing import NamedTuple
from urllib.parse import quote, unquote, urlsplit
import xml.etree.ElementTree as ET

STAGED = "winc-staged"
CODES = {"modified": "M", "added": "A", "deleted": "D", "replaced": "R",
         "conflicted": "C", "missing": "!", "obstructed": "~", "unversioned": "?"}


class Change(NamedTuple):
    path: str
    code: str
    group: str


def message_language():
    language = os.environ.get("SVN_PLUGIN_LANGUAGE", "auto")
    if language == "auto":
        language = (os.getenv("LC_ALL") or os.getenv("LC_MESSAGES") or os.getenv("LANG")
                    or locale.getlocale()[0] or "en")
    return "zh-CN" if language.lower().startswith(("zh", "chinese")) else "en-US"


translations = json.loads(
    (Path(__file__).parent / "locales" / (message_language() + ".json")).read_text(encoding="utf-8")
)


def text(key, **values):
    return translations[key].format(**values)


def executable(program):
    if os.name != "nt":
        return program
    # Windows puts the working directory ahead of PATH for bare process names.
    # Winc's installer adds bin/winc.cmd to PATH, with winc.exe one level up.
    for entry in os.get_exec_path():
        folder = Path(entry.strip('"'))
        if not folder.is_absolute():
            continue
        binary = folder / (program + ".exe")
        if binary.is_file():
            return str(binary)
        if program == "winc" and (folder / "winc.cmd").is_file():
            installed = folder.parent / "winc.exe"
            if installed.is_file():
                return str(installed)
    raise FileNotFoundError(text("script.toolMissing", program=program + ".exe"))


def winc(*args):
    subprocess.run([executable("winc"), *args], check=True)


def svn(*args, data=None, cwd=None, report=True):
    result = subprocess.run([executable("svn"), "--non-interactive", *args],
                            input=data, cwd=cwd, capture_output=True,
                            creationflags=getattr(subprocess, "CREATE_NO_WINDOW", 0))
    if result.stderr and report:
        if b"E721113" in result.stderr:
            print(text("script.windowsEncoding"), file=sys.stderr, flush=True)
        sys.stderr.buffer.write(result.stderr)
    result.check_returncode()
    return result.stdout


def local_path(name):
    """Never let a choice value address a path outside this working copy."""
    root = Path.cwd()
    path = Path(os.path.abspath(name))
    path = path.parent.resolve() / path.name
    if path == root:
        return "."
    if path.is_symlink() or ".svn" in path.parts:
        raise ValueError(text("script.regularFile"))
    try:
        return str(path.relative_to(root))
    except ValueError:
        raise ValueError(text("script.outsideProject")) from None


def peg(name):
    # A final empty peg revision escapes any @ already present in a local name.
    return "./" + name + "@"


def changes(target="."):
    depth = "infinity" if target == "." else "empty"
    tree = ET.fromstring(svn("status", "--xml", "--ignore-externals",
                             "--depth", depth, "--", peg(target)))
    for group in tree:
        listing = group.get("name", "")
        for entry in group.findall("entry"):
            state = entry.find("wc-status")
            code = CODES.get(state.get("item"))
            if state.get("tree-conflicted") == "true" or state.get("props") == "conflicted":
                code = "C"
            elif not code and state.get("props") == "modified":
                code = "M"
            if code or listing:
                yield Change(str(Path(entry.get("path"))), code or " ", listing)


def option(value, label):
    # Winc's discover format is exactly one value, one tab and one label per line.
    # Its menu displays both columns, so leave Unicode paths readable.
    value = re.sub(r"[%\x00-\x1f\x7f]| $", lambda m: quote(m[0]), value)
    print(value + "\t" + " ".join(label.split()))


def choices(mode):
    rows = list(changes())
    if mode == "scopes":
        groups = sorted({group for _, code, group in rows if group and group != STAGED and code != " "})
        for group in groups:
            option("@" + group, text("script.changelist", name=group))
    for name, code, group in rows:
        if mode == "scopes" and code not in "MADR":
            continue
        label = text("script.staged") if group == STAGED else group
        option("./" + name, f"{code}  {Path(name).name or name}" + (f"  ·  {label}" if label else ""))


class LogPath(NamedTuple):
    action: str
    path: str
    source: str
    source_revision: str


class LogEntry(NamedTuple):
    revision: int
    author: str
    date: str
    message: str
    paths: tuple

    def matches(self, needle):
        return (needle in f"r{self.revision}" or needle in self.author.casefold()
                or needle in self.message.casefold() or any(needle in p.path.casefold() for p in self.paths))


def read_log(target, limit, query="", before=None, verbose=True, cancelled=None):
    """Follow copy history from a stable peg and page by revision, not offset."""
    # Some Windows clients convert argv through the ANSI code page. Keep
    # unrepresentable queries out of argv and filter UTF-8 XML in bounded pages.
    if os.name == "nt" and query.encode("mbcs", "replace").decode("mbcs") != query:
        needle, matches = query.casefold(), []
        while len(matches) <= limit and not (cancelled and cancelled.is_set()):
            page, more = read_log(target, max(limit, 200), before=before)
            matches.extend(row for row in page if row.matches(needle))
            if not more:
                break
            before = page[-1].revision
        return matches[:limit], len(matches) > limit
    exact = re.fullmatch(r"[rR]([1-9][0-9]*)", query)
    # A newly created repository has HEAD == 0, and no revision 1 yet.
    revs = exact[1] if exact else f"{before - 1 if before else 'HEAD'}:0"
    flags = ["--verbose"] if verbose else []
    if query and not exact:
        flags += ["--search", "*" + query + "*"]
    path = "." if target == "." else peg(target)
    try:
        data = svn("log", "--xml", *flags, "-r", revs, "--limit", str(limit + 1), "--", path,
                   report=not verbose)  # The GUI shows errors from CalledProcessError.stderr.
    except subprocess.CalledProcessError as error:
        # The revision may be beyond HEAD or predate the selected file.
        if exact and (b"E160006" in error.stderr or b"E195012" in error.stderr):
            return [], False
        raise
    tree = ET.fromstring(data)
    entries = []
    for entry in tree.findall("logentry"):
        date = entry.findtext("date")
        local = datetime.fromisoformat(date.replace("Z", "+00:00")).astimezone() if date else None
        paths = tuple(LogPath(p.get("action", ""), p.text, p.get("copyfrom-path", ""),
                              p.get("copyfrom-rev", "")) for p in entry.findall("paths/path") if p.text)
        entries.append(LogEntry(int(entry.get("revision")), entry.findtext("author", ""),
                                local.strftime("%Y-%m-%d %H:%M:%S") if local else "",
                                entry.findtext("msg", ""), paths))
    return entries[:limit], len(entries) > limit


def revisions(limit):
    entries, _ = read_log(".", int(limit), verbose=False)
    for entry in entries:
        title = entry.message.partition("\n")[0]
        option(str(entry.revision), f"r{entry.revision}  ·  {entry.date[:10]}  ·  {entry.author}  ·  {title[:100]}")


def log_diff(revision, change=None):
    target = "."
    if change:
        if not change.path.startswith("/") or ".." in change.path.split("/"):
            raise ValueError(text("script.invalidLogPath"))
        peg_revision = revision - 1 if change.action == "D" else revision
        target = "^" + quote(change.path) + "@" + str(peg_revision)
    return svn("diff", "--internal-diff", "--change", str(revision), "--", target, report=False)


def show_revision(revision, diff):
    # HEAD can belong to a different branch. Find the most recent relevant change.
    revision = "HEAD:1" if revision == "HEAD" else revision
    flags = ["--diff", "--internal-diff"] if diff else ["--verbose"]
    return svn("log", *flags, "--limit", "1", "-r", revision, "--", ".")


def selected(value):
    if not value.startswith("./"):
        raise ValueError(text("script.selectChange"))
    return local_path(unquote(value))


def require_versioned_file(name):
    # A missing directory looks like a missing file on disk. Ask SVN before
    # scheduling a deletion or restoring anything from a file-only action.
    if svn("info", "--show-item", "kind", "--", peg(name)).strip() != b"file":
        raise ValueError(text("script.versionedFile"))


def stage(name=None):
    if name is None:
        targets = [peg(path) for path, code, group in changes()
                   if not group and code in "MADR" and not Path(path).is_dir()
                   and not Path(path).is_symlink()]
    else:
        if Path(name).is_dir():
            raise ValueError(text("script.stageFilesOnly"))
        change = next(changes(name), None)
        if change and change.group and change.group != STAGED:
            raise ValueError(text("script.alreadyGrouped"))
        if change and change.code == "?" and Path(name).is_file():
            svn("add", "--", peg(name))
        elif change and change.code == "!" and not os.path.lexists(name):
            require_versioned_file(name)
            svn("delete", "--keep-local", "--", peg(name))
        elif not change or change.code not in "MADR":
            raise ValueError(text("script.modifiedFile"))
        targets = [peg(name)]
    if not targets:
        raise ValueError(text("script.nothingToStage"))
    return svn("changelist", STAGED, "--", *targets)


def unstage(name):
    return svn("changelist", "--remove", "--changelist", STAGED, "--", peg(name))


def revert(name):
    require_versioned_file(name)
    result = svn("revert", "--depth", "empty", "--", peg(name))
    # SVN can leave a clean file in its old changelist after a revert.
    change = next(changes(name), None)
    if change and change.group == STAGED:
        unstage(name)
    return result


def commit_targets(scope, rows=None):
    if rows is None:
        rows = list(changes())
    if scope == "all":
        chosen = rows
    elif scope == "staged" or scope.startswith("@"):
        group = STAGED if scope == "staged" else unquote(scope[1:])
        if not group:
            raise ValueError(text("script.selectChangelist"))
        chosen = [row for row in rows if row.group == group]
    else:
        path = selected(scope)
        chosen = [row for row in rows if row.path == path]
    if any(code == "C" for _, code, _ in chosen):
        raise ValueError(text("script.conflicts"))
    paths = [name for name, code, _ in chosen if code in "MADR"]
    if not paths:
        raise ValueError(text("script.nothingToCommit"))
    # New ancestor directories must be committed with a child. Never include siblings.
    added = {name for name, code, _ in rows if code == "A"}
    parents = {str(p) for name in paths for p in Path(name).parents if str(p) in added}
    return sorted(set(paths) | parents)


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


def file_diffs(names, *options):
    args = ("diff", "--internal-diff", "--depth", "empty", *options)
    regular = []
    for name in names:
        # The Windows CLI trims trailing spaces/dots from the part before
        # the last @ in a positional diff path. --old/--new accept proper pegs.
        if os.name == "nt" and "@" in name and name.rsplit("@", 1)[0].endswith((" ", ".")):
            target = peg(name)
            yield svn(*args, "--old=" + target + "BASE", "--new=" + target)
        else:
            regular.append("./" + name)
    for batch in batches(regular):
        yield svn(*args, "--", *batch)


def commit(scope, message):
    return commit_files(commit_targets(scope), message)


def commit_files(names, message):
    if not message.strip():
        raise ValueError(text("message.empty"))
    if not names:
        raise ValueError(text("script.nothingToCommit"))
    targets = [peg(name) for name in names]
    args = ("commit", "--depth", "empty", "--encoding", "UTF-8", "--file", "-")
    if sum(len(p) + 3 for p in targets) <= 10000:
        return svn(*args, "--", *targets, data=message.encode("utf-8"))
    # Keep large selections in a single SVN transaction. SVN splits --targets
    # on CR/LF, reads it in the native encoding and strips outer whitespace.
    if any("\n" in p or "\r" in p for p in targets):
        raise ValueError(text("script.targetLines"))
    lines = "\n".join(targets)
    encoding = "mbcs" if os.name == "nt" else "utf-8"
    try:
        encoded = lines.encode(encoding)
        if encoded.decode(encoding) != lines:
            raise ValueError(text("script.windowsEncoding"))
    except UnicodeError:
        raise ValueError(text("script.windowsEncoding")) from None
    with tempfile.TemporaryDirectory(prefix="winc-svn-") as directory:
        path = Path(directory, "targets")
        path.write_bytes(encoded)
        return svn(*args, "--targets", str(path), data=message.encode("utf-8"))


def rollback_hunk(name, line, document):
    """Return the new editor contents. Only Winc edits the buffer, so Undo works."""
    base = svn("cat", "-r", "BASE", "--", peg(name)).decode("utf-8-sig")
    if "\0" in base or "\0" in document:
        raise ValueError(text("script.utf8Only"))
    bom = "\ufeff" if document.startswith("\ufeff") else ""
    document = document[len(bom):]
    lines = document.splitlines(keepends=True)
    original = base.replace("\r\n", "\n").splitlines(keepends=True)
    current = document.replace("\r\n", "\n").splitlines(keepends=True)
    cursor = int(line) - 1
    for tag, a, b, start, end in difflib.SequenceMatcher(None, original, current, autojunk=False).get_opcodes():
        if tag == "equal":
            continue
        # A deletion has no lines in the buffer. Anchor it to the following line or EOF.
        if start <= cursor < end or (start == end and cursor == min(start, document.count("\n"))):
            nearby = lines[min(start, len(lines) - 1)] if lines else ""
            eol = "\r\n" if nearby.endswith("\r\n") else "\n"
            lines[start:end] = [line.replace("\n", eol) for line in original[a:b]]
            return (bom + "".join(lines)).encode("utf-8")
    raise ValueError(text("script.noChange"))


def compare(name, revision):
    if revision not in {"BASE", "PREV", "HEAD"} and not re.fullmatch("[0-9]+", revision):
        raise ValueError(text("script.invalidRevision"))
    path = Path(name)
    if path.is_dir():
        raise ValueError(text("script.diffFile"))
    change = next(changes(name), None)
    if revision == "PREV" and change and change.code in "MADRC?":
        revision = "BASE"
    with tempfile.TemporaryDirectory(prefix="winc-svn-") as directory:
        left = Path(directory, revision + "-" + path.name)
        right = path.absolute()
        if revision == "BASE" and change and change.code in ("A", "?"):
            left.touch()
        else:
            left.write_bytes(svn("cat", "-r", revision, "--", peg(name)))
        left.chmod(0o400)
        # svn delete --keep-local leaves the old bytes on disk. The staged
        # change is still a deletion, so the working side should be empty.
        if not path.exists() or (change and change.code == "D"):
            right = Path(directory, "deleted-" + path.name)
            right.touch()
            right.chmod(0o400)
        winc("--wait", "--diff", str(left), str(right))


def merge_view(name):
    info = ET.fromstring(svn("info", "--xml", "--", peg(name)))
    conflict = info.find("./entry/conflict[@type='text']")
    if conflict is None:
        raise ValueError(text("script.noConflict"))
    files = []
    for tag in ("prev-wc-file", "cur-base-file", "prev-base-file"):
        path = conflict.findtext(tag)
        if not path or not Path(path).is_file():
            raise ValueError(text("script.missingConflictFiles"))
        files.append(local_path(path))
    winc("--merge", *(str(Path(p).absolute()) for p in files + [name]))


def resolve(name):
    info = ET.fromstring(svn("info", "--xml", "--", peg(name)))
    conflicts = info.findall("./entry/conflict")
    if (len(conflicts) != 1 or conflicts[0].get("type") != "text"
            or info.find("./entry/tree-conflict") is not None):
        raise ValueError(text("script.textConflictOnly"))
    if re.search(rb"^(?:<{7}|>{7}|\|{7}|={7})(?:\s|$)", Path(name).read_bytes(), re.M):
        raise ValueError(text("script.conflictMarkers"))
    return svn("resolve", "--accept", "working", "--depth", "empty", "--", peg(name))


def checkout(url, parent, name):
    parts = urlsplit(url)
    if parts.scheme not in ("https", "http", "svn", "svn+ssh", "file") or parts.password is not None:
        raise ValueError(text("url.pattern"))
    if not name.strip() or name in (".", "..") or any(ch in name for ch in "/\\:\r\n"):
        raise ValueError(text("script.folderName"))
    dest = Path(parent).resolve() / name
    try:
        dest.mkdir()
    except FileExistsError:
        raise ValueError(text("script.destinationExists")) from None
    # Windows SVN converts command arguments to its ANSI code page. Passing the
    # destination as the working directory keeps Unicode paths out of argv.
    try:
        svn("checkout", "--quiet", "--", url + "@", ".", cwd=dest)
    except (OSError, subprocess.CalledProcessError):
        # Only remove a directory we created and only if it is still empty.
        try:
            dest.rmdir()
        except OSError:
            print(text("script.checkoutPartial", path=dest), file=sys.stderr)
        raise
    print(dest)


def branch(destination, message):
    destination = destination.rstrip("/")
    parent, _, name = destination.rpartition("/")
    if not destination.startswith("^/") or not message.strip() or name in (".", ".."):
        raise ValueError(text("script.branchDetails"))
    # svn copy into an existing directory silently creates a nested branch.
    listing = ET.fromstring(svn("list", "--xml", "--", parent + "/@HEAD"))
    if unquote(name) in {node.text for node in listing.findall(".//entry/name")}:
        raise ValueError(text("script.branchExists"))
    source = svn("info", "--show-item", "url", "--", ".").decode("utf-8").strip()
    return svn("copy", "--encoding", "UTF-8", "--file", "-", "--", source + "@HEAD",
               destination + "@", data=message.encode("utf-8"))


def main(action, *args):
    if action == "panel":
        # Winc packs only files referenced by manifest arguments. Check the
        # bundled modules before adding the trusted plugin folder under -I.
        focus, *modules = args
        target = local_path(modules.pop(0)) if focus == "history" else "."
        folder = Path(__file__).resolve().parent
        if any(not Path(p).is_file() or Path(p).resolve().parent != folder for p in modules):
            raise ValueError(text("panel.incomplete"))
        sys.path.insert(0, str(folder))
        try:
            from svn_panel import launch
        except ImportError as error:
            if error.name in ("svn_panel", "panel_list", "panel_data", "svn_log"):
                raise ValueError(text("panel.incomplete")) from None
            if error.name not in ("tkinter", "_tkinter"):
                raise
            raise ValueError(text("panel.noTk")) from None
        return launch(focus, target)
    if action in ("changes", "scopes"):
        return choices(action)
    if action == "revisions":
        return revisions(*args)
    if action in ("revision", "revision-diff"):
        return show_revision(args[0], action == "revision-diff")
    if action == "branch":
        return branch(*args)
    if action == "checkout":
        return checkout(*args)
    if action == "commit":
        return commit(*args)
    if action == "preview":
        names = commit_targets(*args)
        return b"".join(file_diffs(names))
    if action == "stage-all":
        return stage()
    if action.startswith("selected-"):
        name = selected(args[0])
        action = action[9:]
    else:
        name = local_path(args[0])
    if action == "open":
        if not Path(name).is_file():
            raise ValueError(text("script.missingFile"))
        return winc(str(Path(name).absolute()))
    if action == "stage":
        return stage(name)
    if action == "unstage":
        return unstage(name)
    if action == "revert":
        return revert(name)
    if action == "rollback":
        return rollback_hunk(name, args[1], sys.stdin.buffer.read().decode("utf-8"))
    if action == "compare":
        return compare(name, args[1])
    if action == "merge":
        return merge_view(name)
    if action == "resolve":
        return resolve(name)
    raise ValueError(text("script.unknownAction"))


if __name__ == "__main__":
    try:
        output = main(*sys.argv[1:])
        if output:
            sys.stdout.buffer.write(output)
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    except UnicodeDecodeError:
        sys.exit(text("script.utf8Only"))
    except (ValueError, OSError, ET.ParseError) as error:
        sys.exit(str(error))
