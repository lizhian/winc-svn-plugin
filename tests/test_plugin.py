"""Exercise commands exactly as declared, against disposable file:// repositories."""
import ast
import json
import os
from pathlib import Path
import re
import runpy
import subprocess
from string import Formatter
import sys
import tempfile
import unittest
from unittest.mock import patch

PLUGIN = Path(__file__).resolve().parents[1] / "plugins" / "winc-svn-plugin"
MANIFEST = json.loads((PLUGIN / "plugin.json").read_text(encoding="utf-8"))
UI = MANIFEST["contributes"]
COMMANDS = {item["id"]: item for item in UI["commands"]}
INPUTS = {item["key"]: item for item in UI["inputs"]}
# Exercise Windows SVN on an English code page. Chinese paths have their own
# tests below, including paths the native client cannot receive as arguments.
FILE = "-test file@3.txt" if os.name == "nt" else "-测试 文档@3.txt"
SCRIPT = PLUGIN / "svn_ui.py"


class ManifestTests(unittest.TestCase):
    def test_translations_and_references(self):
        self.assertEqual(len(COMMANDS), len(UI["commands"]))
        refs = set(re.findall(r"%([a-zA-Z0-9_.-]+)%", json.dumps(MANIFEST)))
        placeholders = {}
        for script in PLUGIN.glob("*.py"):
            for call in ast.walk(ast.parse(script.read_text(encoding="utf-8"))):
                if isinstance(call, ast.Call) and isinstance(call.func, ast.Name) and call.func.id == "text":
                    key = call.args[0].value
                    refs.add(key)
                    fields = {arg.arg for arg in call.keywords}
                    self.assertEqual(placeholders.setdefault(key, fields), fields, key)
        for source in (PLUGIN.parents[1] / "native" / "src").glob("*.rs"):
            refs.update(re.findall(r'\.(?:t|count)\("([a-zA-Z0-9_.-]+)"', source.read_text(encoding="utf-8")))
        for language in ["zh-CN", "en-US"]:
            strings = json.loads((PLUGIN / "locales" / (language + ".json")).read_text(encoding="utf-8"))
            self.assertEqual(refs, set(strings))
            self.assertTrue(all(strings.values()))
            for key, expected in placeholders.items():
                fields = {name for _, name, _, _ in Formatter().parse(strings[key]) if name}
                self.assertEqual(fields, expected, (language, key))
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

    def test_language_selection(self):
        language = runpy.run_path(str(SCRIPT))["message_language"]
        for env, expected in [
            ({"LANG": "zh_CN.UTF-8"}, "zh-CN"),
            ({"LANG": "zh-Hant-TW", "LC_MESSAGES": "en_GB.UTF-8"}, "en-US"),
            ({"LC_ALL": "zh-HK", "LC_MESSAGES": "en_US"}, "zh-CN"),
            ({"LC_ALL": "fr_FR.UTF-8"}, "en-US"),
            ({"LC_ALL": "zh_CN", "SVN_PLUGIN_LANGUAGE": "en-US"}, "en-US"),
            ({"LC_ALL": "C", "SVN_PLUGIN_LANGUAGE": "zh-CN"}, "zh-CN"),
        ]:
            with self.subTest(env=env), patch.dict(os.environ, env, clear=True):
                self.assertEqual(language(), expected)
        discovery = [i["discover"]["command"] for i in INPUTS.values() if "discover" in i]
        for command in [*COMMANDS.values(), *discovery]:
            if "${plugin:dir}/svn_ui.py" in command["args"]:
                self.assertEqual(command["env"]["SVN_PLUGIN_LANGUAGE"], "${setting:messageLanguage}")

    def test_keys_and_safety(self):
        for platform, k, alt in [("macos", "cmd", "cmd"), ("windows", "ctrl", "alt"), ("linux", "ctrl", "alt")]:
            prefix = "dialog:" + MANIFEST["id"] + "."
            for panel in (True, False):
                active = [b for b in UI["keybindings"] if platform in b["platforms"]
                          and b["when"]["settings"].get("panelShortcuts", panel) == panel]
                keys = {b["key"]: b["command"] for b in active}
                self.assertEqual(len(keys), len(active))
                self.assertEqual(keys[alt + "+0"], "open-panel" if panel else prefix + "changes")
                self.assertEqual(keys[alt + "+9"], "log" if panel else prefix + "log")
                self.assertEqual(keys[k + "+k"], "focus-commit" if panel else prefix + "commit")
                self.assertTrue(all(b["when"]["settings"]["gitKeys"] for b in active))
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
        for cmd in ("open-panel", "focus-commit", "log", "log-search", "history", "info"):
            self.assertFalse(COMMANDS[cmd]["when"]["remote"])
            self.assertEqual(COMMANDS[cmd]["in"], "background")
            self.assertEqual(COMMANDS[cmd]["output"], {"to": "notify", "title": False})
            self.assertEqual(COMMANDS[cmd]["command"], "winc-svn-ui")
            requirement, = COMMANDS[cmd]["requires"]
            self.assertEqual(requirement["program"], COMMANDS[cmd]["command"])
            self.assertTrue(requirement["url"].endswith("/releases/tag/v" + MANIFEST["version"]))
            self.assertEqual(COMMANDS[cmd]["args"][:2], ["${plugin:dir}/svn_ui.py", "panel"])
            modules = [Path(p).name for p in COMMANDS[cmd]["args"] if p.endswith(".py")]
            self.assertCountEqual(modules, [p.name for p in PLUGIN.glob("*.py")])

    def test_status_bar_does_not_depend_on_the_editor_caret(self):
        buttons = [b for b in UI["buttons"] if b["where"] == "statusBar"]
        self.assertEqual([(b["when"].get("remote"), b["command"]) for b in buttons],
                         [(False, "info"), (True, "info-remote")])
        self.assertEqual(COMMANDS["info"]["args"][2], "info")
        self.assertEqual(COMMANDS["info"]["save"], "none")
        self.assertEqual(COMMANDS["info-remote"]["output"], "newDocument")
        self.assertTrue(COMMANDS["info-remote"]["when"]["remote"])


class WorkingCopyCase(unittest.TestCase):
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

    def run_tool(self, argv, cwd=None, stdin=None, ok=True, env=None):
        result = subprocess.run(argv, cwd=cwd or self.wc, env=env or self.env, capture_output=True, input=stdin)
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

    def command(self, key, filename=FILE, line=1, language=None, **inputs):
        cmd = INPUTS[key[1:]]["discover"]["command"] if key.startswith("?") else COMMANDS[key]
        values = {"project:root": str(self.wc), "plugin:dir": str(PLUGIN),
                  "file:path": str(self.wc / filename), "file:line": str(line)}
        values.update({"input:" + k: v for k, v in inputs.items()})
        values.update({"setting:" + s["key"]: s["default"] for s in UI["settings"]})
        if language:
            values["setting:messageLanguage"] = language

        def expand(arg):
            return re.sub(r"\$\{([^}]+)\}", lambda m: str(values[m[1]]), arg)

        program = cmd["command"]
        if isinstance(program, dict):
            program = program["windows" if os.name == "nt" else "default"]
        if program == "winc-svn-ui":
            # Direct backend protocol tests run the same isolated Python child
            # as the native launcher, including its checked module paths.
            program = sys.executable
            cmd = dict(cmd, args=["-I", "-B", "-X", "utf8", *cmd["args"]])
        env = {**self.env, **{k: expand(v) for k, v in cmd.get("env", {}).items()}}
        return [program, *map(expand, cmd["args"])], expand(cmd["cwd"]), env

    def invoke(self, key, stdin=None, ok=True, **inputs):
        argv, cwd, env = self.command(key, **inputs)
        return self.run_tool(argv, cwd=cwd, env=env, stdin=stdin, ok=ok)


class WorkingCopyTests(WorkingCopyCase):
    def test_localized_errors_and_choices(self):
        self.write(FILE, "changed\n")
        self.write("other.txt", "in a group\n")
        self.svn("changelist", "review {1}", "other.txt")
        self.invoke("stage")
        for lang, empty, invalid, staged, group in [
            ("en-US", "Enter a commit message.", "Select a changed file first.", "Staged", "Changelist"),
            ("zh-CN", "请填写提交说明。", "请先选择改动文件。", "已暂存", "变更列表"),
        ]:
            with self.subTest(language=lang):
                error = self.invoke("commit", scope="staged", message=" ", language=lang, ok=False)
                self.assertEqual(error.strip(), empty)
                error = self.invoke("stage-selected", changed="select", language=lang, ok=False)
                self.assertEqual(error.strip(), invalid)
                self.assertIn(" · " + staged, self.invoke("?changed", language=lang))
                self.assertIn("@review {1}\t" + group + " · review {1}", self.invoke("?scope", language=lang))
        self.assertIn("No changes to commit", self.invoke("commit", scope="@empty", message="x", ok=False))
        self.assertIn("UTF-8", self.invoke("rollback", stdin=b"\xff", language="zh-CN", ok=False))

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
        self.assertIn("trunk", self.invoke("info-remote"))
        self.invoke("cleanup")
        self.invoke("authenticate", url=self.url + "/trunk")
        self.invoke("check-updates")
        self.invoke("lock")
        self.invoke("unlock")
        self.wc = dest
        self.write("other.txt", "中文目录中的修改\n")
        self.invoke("stage", filename="other.txt")
        self.assertIn("中文目录中的修改", self.invoke("preview", scope="staged"))
        self.invoke("commit", scope="staged", message="update from a Unicode folder")
        self.assertEqual(self.invoke("status"), "")

    def test_unicode_path_in_status_and_open(self):
        name = "中文 & 100% @2.txt"
        self.write(name, "内容\n")
        value = "./中文 & 100%25 @2.txt"
        self.assertIn(value + "\t", self.invoke("?changed"))
        call = self.record_winc("open-selected", changed=value)
        self.assertEqual(call["argv"], [str(self.wc / name)])
        self.assertEqual(call["contents"], ["内容\n"])
        if os.name == "nt" and name.encode("mbcs", "replace").decode("mbcs") != name:
            error = self.invoke("stage-selected", changed=value, language="en-US", ok=False)
            self.assertIn("E721113", error)
            self.assertIn("Windows code page", error)
            self.assertIn(value + "\t?", self.invoke("?changed"))
        else:
            self.invoke("stage-selected", changed=value)
            self.assertIn(value + "\tA", self.invoke("?changed"))
        self.assertEqual((self.wc / name).read_bytes(), "内容\n".encode())

    def test_log_and_diff(self):
        self.write(FILE, "一\nnew\n")
        self.assertIn("+new", self.invoke("diff-file"))
        self.assertIn("+new", self.invoke("diff-all"))
        self.assertIn("initial", self.invoke("history-text"))
        self.assertIn("initial", self.invoke("log-search-text", search="init"))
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
        self.assertEqual(self.record_winc("compare")["contents"], ["一\n二\n三\n四\n", ""])
        self.assertEqual((self.wc / FILE).read_bytes(), "一\n二\n三\n四\n".encode())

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
        argv, cwd, env = self.command(key, **inputs)
        call = {}

        def record(*args):
            call["argv"] = list(args)
            call["contents"] = [Path(p).read_text(encoding="utf-8") for p in args if not p.startswith("--")]

        start = next(i for i, arg in enumerate(argv) if Path(arg) == SCRIPT) + 1
        previous = Path.cwd()
        try:
            os.chdir(cwd)
            with patch.dict(os.environ, env):
                main = runpy.run_path(str(SCRIPT))["main"]
                with patch.dict(main.__globals__, winc=record):
                    main(*argv[start:])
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
