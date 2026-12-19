"""Exercise commands exactly as declared, against disposable file:// repositories."""
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

PLUGIN = Path(__file__).resolve().parents[1] / "plugins" / "winc-svn-plugin"
MANIFEST = json.loads((PLUGIN / "plugin.json").read_text(encoding="utf-8"))
UI = MANIFEST["contributes"]
COMMANDS = {item["id"]: item for item in UI["commands"]}
INPUTS = {item["key"]: item for item in UI["inputs"]}
FILE = "-test file@3.txt" if os.name == "nt" else "-测试 文档@3.txt"


class ManifestTests(unittest.TestCase):
    def test_translations_and_references(self):
        self.assertEqual(len(COMMANDS), len(UI["commands"]))
        refs = set(re.findall(r"%([a-zA-Z0-9_.-]+)%", json.dumps(MANIFEST)))
        for language in ["zh-CN", "en-US"]:
            strings = json.loads((PLUGIN / "locales" / (language + ".json")).read_text(encoding="utf-8"))
            self.assertEqual(refs, set(strings))
            self.assertTrue(all(strings.values()))
        targets = set(COMMANDS)
        for dialog in UI["dialogs"]:
            targets.add(f"dialog:{MANIFEST['id']}.{dialog['id']}")
            keys = {row for row in dialog["fields"] if isinstance(row, str)}
            self.assertLessEqual(keys, set(INPUTS))
            buttons = [row for row in dialog["fields"] if isinstance(row, dict)]
            if "left" in dialog["footer"]:
                buttons.append(dialog["footer"]["left"])
            for button in buttons + dialog["footer"]["right"]:
                cmd = COMMANDS[button["command"]]
                needs = re.findall(r"\$\{input:([^}]+)\}", json.dumps(cmd))
                self.assertLessEqual(set(needs), keys)
        for item in UI["menus"] + UI["buttons"] + UI["keybindings"]:
            self.assertIn(item["command"], targets)

    def test_keys_and_safety(self):
        for platform, k, alt in [("macos", "cmd", "cmd"), ("windows", "ctrl", "alt"), ("linux", "ctrl", "alt")]:
            keys = {b["key"]: b["command"] for b in UI["keybindings"] if platform in b["platforms"]}
            prefix = "dialog:" + MANIFEST["id"] + "."
            self.assertEqual(keys[alt + "+0"], prefix + "changes")
            self.assertEqual(keys[alt + "+9"], prefix + "log")
            self.assertEqual(keys[k + "+k"], prefix + "commit")
            self.assertEqual(keys[k + "+shift+k"], prefix + "commit")
            self.assertEqual(keys[k + "+t"], "update")
            self.assertEqual(keys[k + "+alt+z"], "rollback")
            self.assertNotIn(k + "+d", keys)
            self.assertNotIn(k + "+r", keys)
        for item in UI["keybindings"] + UI["buttons"]:
            self.assertEqual(item["when"]["projectFiles"], [".svn"])
        for bar in ("toolbar", "tabBar", "statusBar"):
            self.assertLessEqual(sum(button["where"] == bar for button in UI["buttons"]), 4)
        for cmd in COMMANDS.values():
            self.assertIs(cmd["shell"], False)
            if cmd["id"] not in ("checkout", "authenticate"):
                self.assertEqual(cmd["when"]["projectFiles"], [".svn"])
            self.assertNotIn("--force", cmd["args"])
        for command in ["commit", "delete", "revert", "revert-selected", "rollback", "resolve",
                        "create-branch", "switch", "merge-branch"]:
            self.assertTrue(COMMANDS[command]["confirm"])
        self.assertEqual(COMMANDS["rollback"]["output"], "replaceDocument")
        self.assertFalse(INPUTS["message"]["remember"])


class WorkingCopyTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory(prefix="winc svn @ ")
        self.addCleanup(temporary.cleanup)
        self.base = Path(temporary.name).resolve()
        self.wc = self.base / ("work copy" if os.name == "nt" else "工作副本")
        self.repo = self.base / "repo"
        self.env = dict(os.environ, HOME=str(self.base),
                        LC_ALL="en_US.UTF-8" if sys.platform == "darwin" else "C.UTF-8")
        self.run_tool(["svnadmin", "create", self.repo], cwd=self.base)
        self.url = self.repo.as_uri()
        self.svn("mkdir", "-m", "init", self.url + "/trunk", self.url + "/branches", cwd=self.base)
        self.svn("checkout", self.url + "/trunk", self.wc.name, cwd=self.base)
        self.assertTrue((self.wc / ".svn").is_dir(), list(self.base.iterdir()))
        self.write(FILE, "一\n二\n三\n四\n")
        self.write("other.txt", "base\n")
        self.svn("add", "--", FILE + "@", "other.txt")
        self.svn("commit", "-m", "initial")
        self.svn("update")

    def run_tool(self, argv, cwd=None, stdin=None, ok=True):
        result = subprocess.run(argv, cwd=cwd or self.wc, env=self.env, capture_output=True, input=stdin)
        if ok:
            self.assertEqual(result.returncode, 0, (argv, result.stderr.decode(errors="replace")))
        else:
            self.assertNotEqual(result.returncode, 0, argv)
        output = (result.stdout if ok else result.stderr).decode("utf-8")
        # Preserve exact editor buffer bytes and file contents. SVN's own
        # command-line messages use the host line separator.
        if os.name == "nt" and "rollback" not in argv and "cat" not in argv:
            output = output.replace("\r\n", "\n")
        return output

    def svn(self, *args, **kw):
        return self.run_tool(["svn", "--non-interactive", *args], **kw)

    def write(self, name, text):
        (self.wc / name).write_bytes(text.encode("utf-8"))

    def invoke(self, key, filename=FILE, line=1, stdin=None, ok=True, **inputs):
        cmd = INPUTS[key[1:]]["discover"]["command"] if key.startswith("?") else COMMANDS[key]
        values = {"project:root": str(self.wc), "plugin:dir": str(PLUGIN),
                  "file:path": str(self.wc / filename), "file:line": str(line)}
        values.update({"input:" + k: v for k, v in inputs.items()})
        values.update({"setting:" + s["key"]: s["default"] for s in UI["settings"]})
        def expand(arg):
            return re.sub(r"\$\{([^}]+)\}", lambda m: str(values[m[1]]), arg)
        program = cmd["command"]
        if isinstance(program, dict):
            program = program["windows" if os.name == "nt" else "default"]
        return self.run_tool([program, *map(expand, cmd["args"])],
                             cwd=expand(cmd["cwd"]), stdin=stdin, ok=ok)

    def test_staged_commit_and_literal_arguments(self):
        self.write(FILE, "changed\n")
        self.write("other.txt", "private\n")
        self.write("not added", "secret\n")
        self.invoke("stage")
        self.assertIn("winc-staged", self.invoke("status"))
        self.assertIn("./" + FILE + "\t", self.invoke("?changed"))
        self.assertNotIn("not added", self.invoke("?scope"))
        patch = self.invoke("preview", scope="staged")
        self.assertIn("+changed", patch)
        self.assertNotIn("private", patch)
        message = "-m 修复 '引号' $(touch NO) & $HOME"
        self.invoke("commit", scope="staged", message=message)
        self.assertIn(message, self.invoke("?revision"))
        self.assertFalse((self.wc / "NO").exists())
        self.assertEqual(self.svn("cat", "-r", "HEAD", "--", FILE + "@"), "changed\n")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "other.txt"), "base\n")
        self.assertNotIn("winc-staged", self.invoke("status"))
        self.invoke("commit", scope="staged", message="empty", ok=False)
        self.invoke("commit", scope="all", message="  ", ok=False)
        self.assertEqual(self.svn("info", "--show-item", "revision", "-r", "HEAD", "."), "3\n")

    def test_changelists_and_unstage_never_revert(self):
        self.write(FILE, "preserved\n")
        self.write("other.txt", "my work\n")
        self.svn("changelist", "my group", "other.txt")
        self.invoke("stage-all")
        self.assertIn("winc-staged", self.invoke("status"))
        self.invoke("stage", filename="other.txt", ok=False)
        self.invoke("unstage", filename="other.txt")
        self.invoke("unstage-all")
        self.assertIn("my group", self.invoke("status"))
        self.assertNotIn("winc-staged", self.invoke("status"))
        self.assertEqual((self.wc / FILE).read_bytes(), b"preserved\n")
        self.assertIn("@my group", self.invoke("?scope"))
        self.invoke("commit", scope="@my group", message="group only")
        self.assertIn(FILE, self.invoke("status"))
        self.assertNotIn("other.txt", self.invoke("status"))

    def test_new_file_and_single_file_commit(self):
        name = "new @ file.txt"
        target = "./" + name
        self.write(name, "new file\n")
        self.write("other.txt", "unrelated\n")
        self.assertIn(target, self.invoke("?changed"))
        self.invoke("stage-selected", changed=target)
        self.invoke("unstage-selected", changed=target)
        self.assertIn("A       " + name, self.invoke("status"))
        self.invoke("commit", scope=target, message="one")
        self.assertEqual(self.svn("cat", "-r", "HEAD", "--", name + "@"), "new file\n")
        self.assertIn("other.txt", self.invoke("status"))
        self.invoke("commit", scope=target, message="stale", ok=False)
        self.invoke("stage-selected", changed="./../outside", ok=False)
        self.invoke("stage-selected", changed="./.svn/wc.db", ok=False)
        self.invoke("stage-selected", changed=INPUTS["changed"]["discover"]["auto"], ok=False)
        self.invoke("stage-selected", changed="./.", ok=False)
        self.assertNotIn("winc-staged", self.invoke("status"))

    def test_nested_add_and_property_only_commit(self):
        (self.wc / "dir").mkdir()
        self.write("dir/first", "only this file")
        self.write("dir/other", "not this file")
        self.invoke("add", filename="dir/first")
        self.invoke("add", filename="dir/other")
        self.invoke("commit", scope="./dir/first", message="include parents")
        self.assertEqual(self.svn("list", "-r", "HEAD", "dir"), "first\n")
        self.svn("propset", "custom", "value", "--", FILE + "@")
        self.assertIn("custom", self.invoke("preview", scope="./" + FILE))
        self.invoke("commit", scope="./" + FILE, message="property")
        self.assertIn(str(Path("dir/other")), self.invoke("status"))

    def test_missing_file_must_be_explicitly_staged_or_restored(self):
        target = "./" + FILE
        (self.wc / FILE).unlink()
        self.assertIn("!       " + FILE, self.invoke("status"))
        self.invoke("stage-all", ok=False)
        self.invoke("revert-selected", changed=target)
        self.assertTrue((self.wc / FILE).exists())
        (self.wc / FILE).unlink()
        self.invoke("stage-selected", changed=target)
        self.assertIn("D       " + FILE, self.invoke("status"))
        self.assertIn("-一", self.invoke("preview", scope="staged"))
        self.invoke("revert-selected", changed=target)
        self.assertEqual(self.invoke("status"), "")
        self.write(FILE, "new work")
        self.invoke("commit", scope="staged", message="not staged", ok=False)
        self.svn("changelist", "personal", "--", FILE + "@")
        self.invoke("revert")
        self.assertIn("personal", self.invoke("status"))
        self.invoke("revert-selected", changed="./.", ok=False)

    def test_checkout_and_repository_commands(self):
        output = self.invoke("checkout", url=self.url + "/trunk", parent=self.base, name="新目录@")
        dest = self.base / "新目录@"
        self.assertEqual(output.strip(), str(dest))
        self.assertEqual((dest / FILE).read_bytes(), (self.wc / FILE).read_bytes())
        self.invoke("checkout", url=self.url + "/trunk", parent=self.base, name="新目录@", ok=False)
        self.invoke("checkout", url=self.url, parent=self.base, name="../outside", ok=False)
        self.invoke("checkout", url="https://name:pass@example.org/repo", parent=self.base, name="no", ok=False)
        self.assertIn("trunk", self.invoke("info"))
        self.invoke("cleanup")
        self.invoke("authenticate", url=self.url + "/trunk")
        self.invoke("check-updates")
        self.invoke("lock")
        self.invoke("unlock")

    def test_unicode_path_in_status_and_open(self):
        name = "中文 & 100% @2.txt"
        self.write(name, "内容\n")
        value = "./中文 & 100%25 @2.txt"
        self.assertIn(value + "\t", self.invoke("?changed"))
        call = self.record_winc("open-selected", changed=value)
        self.assertEqual(call["argv"], [str(self.wc / name)])
        self.assertEqual(call["contents"], ["内容\n"])

    def test_log_and_diff(self):
        self.write(FILE, "一\nnew\n")
        self.assertIn("+new", self.invoke("diff-file"))
        self.assertIn("+new", self.invoke("diff-all"))
        self.assertIn("initial", self.invoke("history"))
        self.assertIn("initial", self.invoke("log-search", search="init"))
        annotated = self.invoke("blame")
        self.assertRegex(annotated, r"(?m)^\s*2\s+.+一$")
        self.assertRegex(annotated, r"(?m)^\s*-\s+.+new$")
        self.assertIn("2\tr2", self.invoke("?revision"))
        self.assertIn("initial", self.invoke("revision", revision=2))
        self.assertIn("+一", self.invoke("revision-diff", revision=2))
        self.assertIn("+一", self.invoke("revision-diff", revision=INPUTS["revision"]["discover"]["auto"]))
        self.assertIn(FILE, self.invoke("file-info"))
        self.invoke("revert")
        self.assertEqual(self.invoke("status"), "")
        self.invoke("delete")
        self.assertTrue((self.wc / FILE).exists())
        self.assertIn("D       " + FILE, self.invoke("status"))

    def test_caret_rollbacks_are_undoable_buffer_edits(self):
        for line, before, after in [
            (2, "一\n改\n三\n末\n", "一\n二\n三\n末\n"),
            (1, "加\n一\n二\n三\n四\n", "一\n二\n三\n四\n"),
            (2, "一\n三\n四\n", "一\n二\n三\n四\n"),
            (4, "一\n二\n三\n", "一\n二\n三\n四\n"),
            (2, "一\r\n改\r\n三\r\n四\r\n", "一\r\n二\r\n三\r\n四\r\n"),
            (2, "\ufeff一\r\n改\n三\r\n四\n", "\ufeff一\r\n二\n三\r\n四\n"),
        ]:
            with self.subTest(line=line, before=before):
                self.assertEqual(self.invoke("rollback", line=line, stdin=before.encode()), after)
        self.invoke("rollback", line=1, stdin="一\n二\n三\n改\n".encode(), ok=False)
        self.assertEqual(self.invoke("status"), "")

    def test_conflict_and_resolution(self):
        other = self.base / "second"
        self.svn("checkout", self.url + "/trunk", other.name, cwd=self.base)
        (other / FILE).write_bytes(b"incoming\n")
        self.svn("commit", "-m", "remote", cwd=other)
        self.write(FILE, "mine\n")
        self.invoke("update")
        self.assertIn("<<<<<<<", (self.wc / FILE).read_text(encoding="utf-8"))
        view = self.record_winc("merge")
        self.assertEqual(view["argv"][0], "--merge")
        self.assertEqual(view["argv"][-1], str(self.wc / FILE))
        self.assertEqual(view["contents"][:3], ["mine\n", "incoming\n", "一\n二\n三\n四\n"])
        self.invoke("commit", scope="all", message="conflict", ok=False)
        self.invoke("resolve", ok=False)
        self.write(FILE, "merged\n")
        self.invoke("resolve")
        self.invoke("commit", scope="all", message="fixed")
        self.invoke("update-file")
        self.assertEqual(self.invoke("status"), "")

    def test_switch_and_merge(self):
        self.write("other.txt", "not in branch\n")
        branch = "^/branches/test"
        self.invoke("create-branch", branch=branch, message="branch")
        self.invoke("create-branch", branch=branch, message="must not nest", ok=False)
        self.assertNotIn("trunk/", self.svn("list", branch))
        self.assertIn("initial", self.invoke("revision", revision="HEAD"))
        self.assertEqual(self.svn("cat", branch + "/other.txt"), "base\n")
        self.invoke("revert", filename="other.txt")
        self.invoke("switch", branch=branch)
        self.write("other.txt", "feature\n")
        self.invoke("commit", scope="all", message="feature")
        self.invoke("switch", branch="^/trunk")
        self.invoke("merge-preview", branch=branch)
        self.assertEqual((self.wc / "other.txt").read_bytes(), b"base\n")
        self.invoke("merge-branch", branch=branch)
        self.assertEqual((self.wc / "other.txt").read_bytes(), b"feature\n")
        self.assertIn("other.txt", self.invoke("status"))

    def record_winc(self, key, **inputs):
        # Only replace the GUI call. Inspect the actual SVN data before the
        # helper removes its temporary files, including on Windows.
        main = runpy.run_path(str(PLUGIN / "svn_ui.py"))["main"]
        call = {}

        def record(*args):
            call["argv"] = list(args)
            call["contents"] = [Path(p).read_text(encoding="utf-8") for p in args if not p.startswith("--")]

        args = COMMANDS[key]["args"]
        values = {"${file:path}": str(self.wc / FILE), **{"${input:" + k + "}": str(v) for k, v in inputs.items()}}
        start = args.index("${plugin:dir}/svn_ui.py") + 1
        previous = Path.cwd()
        try:
            os.chdir(self.wc)
            with patch.dict(main.__globals__, winc=record), patch.dict(os.environ, self.env):
                main(*(values.get(arg, arg) for arg in args[start:]))
        finally:
            os.chdir(previous)
        return call

    def test_native_diff_and_open(self):
        self.write(FILE, "changed\n")
        for key, inputs in [
            ("compare", {}), ("compare-prev", {}), ("compare-revision", {"number": 2}),
            ("diff-selected", {"changed": "./" + FILE}),
        ]:
            call = self.record_winc(key, **inputs)
            self.assertEqual(call["argv"][:2], ["--wait", "--diff"])
            self.assertEqual(call["contents"], ["一\n二\n三\n四\n", "changed\n"])
            self.assertFalse(Path(call["argv"][2]).exists())
        call = self.record_winc("open-selected", changed="./" + FILE)
        self.assertEqual(call["argv"], [str(self.wc / FILE)])
        self.write("%20 @.txt", "new contents\n")
        choice = "./%2520 @.txt"
        self.assertIn(choice + "\t", self.invoke("?changed"))
        self.assertEqual(self.record_winc("diff-selected", changed=choice)["contents"], ["", "new contents\n"])


if __name__ == "__main__":
    unittest.main()
