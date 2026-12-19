"""One-shot adapters for Winc dialogs, editor buffers and native diff/merge views."""
import difflib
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
    raise FileNotFoundError(f"{program}.exe was not found on PATH.")


def winc(*args):
    subprocess.run([executable("winc"), *args], check=True)


def svn(*args, data=None, cwd=None):
    return subprocess.run([executable("svn"), "--non-interactive", *args], input=data,
                          cwd=cwd, stdout=subprocess.PIPE, check=True).stdout


def local_path(name):
    """Never let a choice value address a path outside this working copy."""
    root = Path.cwd()
    path = Path(os.path.abspath(name))
    path = path.parent.resolve() / path.name
    if path == root:
        return "."
    if path.is_symlink() or ".svn" in path.parts:
        raise ValueError("请选择工作副本内的普通文件。")
    try:
        return str(path.relative_to(root))
    except ValueError:
        raise ValueError("文件不在当前项目中。") from None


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
            option("@" + group, "变更列表 · " + group)
    for name, code, group in rows:
        if mode == "scopes" and code not in "MADR":
            continue
        label = "已暂存" if group == STAGED else group
        option("./" + name, f"{code}  {Path(name).name or name}" + (f"  ·  {label}" if label else ""))


def revisions(limit):
    tree = ET.fromstring(svn("log", "--xml", "-r", "HEAD:1", "--limit", limit, "--", "."))
    for entry in tree.findall("logentry"):
        number = entry.get("revision")
        date = entry.findtext("date", "")[:10]
        author = entry.findtext("author", "")
        title = entry.findtext("msg", "").partition("\n")[0]
        option(number, f"r{number}  ·  {date}  ·  {author}  ·  {title[:100]}")


def show_revision(revision, diff):
    # HEAD can belong to a different branch. Find the most recent relevant change.
    revision = "HEAD:1" if revision == "HEAD" else revision
    flags = ["--diff", "--internal-diff"] if diff else ["--verbose"]
    return svn("log", *flags, "--limit", "1", "-r", revision, "--", ".")


def selected(value):
    if not value.startswith("./"):
        raise ValueError("请先选择改动文件。")
    return local_path(unquote(value))


def require_versioned_file(name):
    # A missing directory looks like a missing file on disk. Ask SVN before
    # scheduling a deletion or restoring anything from a file-only action.
    if svn("info", "--show-item", "kind", "--", peg(name)).strip() != b"file":
        raise ValueError("此操作只支持已版本化的文件。")


def stage(name=None):
    if name is None:
        targets = [peg(path) for path, code, group in changes()
                   if not group and code in "MADR" and not Path(path).is_dir()
                   and not Path(path).is_symlink()]
    else:
        if Path(name).is_dir():
            raise ValueError("暂存只支持文件。新目录请先添加到版本控制。")
        change = next(changes(name), None)
        if change and change.group and change.group != STAGED:
            raise ValueError("文件已有变更列表，未移动。可在提交窗口直接选择该列表。")
        if change and change.code == "?" and Path(name).is_file():
            svn("add", "--", peg(name))
        elif change and change.code == "!" and not os.path.lexists(name):
            require_versioned_file(name)
            svn("delete", "--keep-local", "--", peg(name))
        elif not change or change.code not in "MADR":
            raise ValueError("请选择已修改的文件。")
        targets = [peg(name)]
    if not targets:
        raise ValueError("没有可暂存的文件。已有变更列表的文件会保留原分组。")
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


def commit_targets(scope):
    rows = list(changes())
    if scope == "all":
        chosen = rows
    elif scope == "staged" or scope.startswith("@"):
        group = STAGED if scope == "staged" else unquote(scope[1:])
        if not group:
            raise ValueError("请选择变更列表。")
        chosen = [row for row in rows if row.group == group]
    else:
        path = selected(scope)
        chosen = [row for row in rows if row.path == path]
    if any(code == "C" for _, code, _ in chosen):
        raise ValueError("提交范围内有未解决的冲突，请先解决并标记。")
    paths = [name for name, code, _ in chosen if code in "MADR"]
    if not paths:
        raise ValueError("所选范围没有可提交的改动。请先暂存文件，或选择单个文件、变更列表或全部改动。")
    # New ancestor directories must be committed with a child. Never include siblings.
    added = {name for name, code, _ in rows if code == "A"}
    parents = {str(p) for name in paths for p in Path(name).parents if str(p) in added}
    return sorted(set(paths) | parents)


def commit(scope, message):
    if not message.strip():
        raise ValueError("请填写提交说明。")
    targets = [peg(name) for name in commit_targets(scope)]
    return svn("commit", "--depth", "empty", "--encoding", "UTF-8", "--file", "-",
               "--", *targets, data=message.encode("utf-8"))


def rollback_hunk(name, line, document):
    """Return the new editor contents. Only Winc edits the buffer, so Undo works."""
    base = svn("cat", "-r", "BASE", "--", peg(name)).decode("utf-8-sig")
    if "\0" in base or "\0" in document:
        raise ValueError("仅支持 UTF-8 文本。")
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
    raise ValueError("光标所在行没有改动。")


def compare(name, revision):
    if revision not in {"BASE", "PREV", "HEAD"} and not re.fullmatch("[0-9]+", revision):
        raise ValueError("版本号无效。")
    path = Path(name)
    if path.is_dir():
        raise ValueError("请选择文件。目录差异请使用“显示未提交的更改”。")
    if revision == "PREV" and any(code in "MADRC?" for _, code, _ in changes(name)):
        revision = "BASE"
    with tempfile.TemporaryDirectory(prefix="winc-svn-") as directory:
        left = Path(directory, revision + "-" + path.name)
        right = path.absolute()
        if revision == "BASE" and any(code in ("A", "?") for _, code, _ in changes(name)):
            left.touch()
        else:
            left.write_bytes(svn("cat", "-r", revision, "--", peg(name)))
        left.chmod(0o400)
        if not path.exists():
            right = Path(directory, "deleted-" + path.name)
            right.touch()
            right.chmod(0o400)
        winc("--wait", "--diff", str(left), str(right))


def merge_view(name):
    info = ET.fromstring(svn("info", "--xml", "--", peg(name)))
    conflict = info.find("./entry/conflict[@type='text']")
    if conflict is None:
        raise ValueError("没有可三栏合并的文本冲突。")
    files = []
    for tag in ("prev-wc-file", "cur-base-file", "prev-base-file"):
        path = conflict.findtext(tag)
        if not path or not Path(path).is_file():
            raise ValueError("缺少冲突版本文件，请手动处理。")
        files.append(local_path(path))
    winc("--merge", *(str(Path(p).absolute()) for p in files + [name]))


def resolve(name):
    info = ET.fromstring(svn("info", "--xml", "--", peg(name)))
    conflicts = info.findall("./entry/conflict")
    if (len(conflicts) != 1 or conflicts[0].get("type") != "text"
            or info.find("./entry/tree-conflict") is not None):
        raise ValueError("仅支持单独的文本冲突。属性或树冲突请使用 svn resolve 交互处理。")
    if re.search(rb"^(?:<{7}|>{7}|\|{7}|={7})(?:\s|$)", Path(name).read_bytes(), re.M):
        raise ValueError("仍有冲突标记，请先完成合并并保存。")
    return svn("resolve", "--accept", "working", "--depth", "empty", "--", peg(name))


def checkout(url, parent, name):
    parts = urlsplit(url)
    if parts.scheme not in ("https", "http", "svn", "svn+ssh", "file") or parts.password is not None:
        raise ValueError("请输入不含密码的 SVN 仓库地址。")
    if not name.strip() or name in (".", "..") or any(ch in name for ch in "/\\:\r\n"):
        raise ValueError("请填写一个新的目录名称。")
    dest = Path(parent).resolve() / name
    dest.mkdir()
    # Windows SVN converts command arguments to its ANSI code page. Passing the
    # destination as the working directory keeps Unicode paths out of argv.
    try:
        svn("checkout", "--quiet", "--", url + "@", ".", cwd=dest)
    except subprocess.CalledProcessError:
        # Only remove a directory we created and only if it is still empty.
        try:
            dest.rmdir()
        except OSError:
            print(f"检出未完成，已保留目录 {dest}", file=sys.stderr)
        raise
    print(dest)


def branch(destination, message):
    destination = destination.rstrip("/")
    parent, _, name = destination.rpartition("/")
    if not destination.startswith("^/") or not message.strip() or name in (".", ".."):
        raise ValueError("请填写仓库相对路径和提交说明。")
    # svn copy into an existing directory silently creates a nested branch.
    listing = ET.fromstring(svn("list", "--xml", "--", parent + "/@HEAD"))
    if unquote(name) in {node.text for node in listing.findall(".//entry/name")}:
        raise ValueError("目标分支已存在，请选择新路径。")
    source = svn("info", "--show-item", "url", "--", ".").decode("utf-8").strip()
    return svn("copy", "--encoding", "UTF-8", "--file", "-", "--", source + "@HEAD",
               destination + "@", data=message.encode("utf-8"))


def main(action, *args):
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
        return svn("diff", "--internal-diff", "--depth", "empty", "--", *("./" + n for n in names))
    if action == "stage-all":
        return stage()
    if action.startswith("selected-"):
        name = selected(args[0])
        action = action[9:]
    else:
        name = local_path(args[0])
    if action == "open":
        if not Path(name).is_file():
            raise ValueError("文件不存在或已删除。")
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
    raise ValueError("未知的 SVN 操作。")


if __name__ == "__main__":
    try:
        output = main(*sys.argv[1:])
        if output:
            sys.stdout.buffer.write(output)
    except subprocess.CalledProcessError as error:
        sys.exit(error.returncode)
    except (ValueError, OSError, ET.ParseError) as error:
        sys.exit(str(error))
