"""Exercise the CPUI-to-SVN protocol over real pipes and disposable repositories."""
import json
import subprocess
from threading import Timer
from urllib.parse import quote
from xml.etree import ElementTree as ET

from test_plugin import FILE, WorkingCopyCase


class BridgeTests(WorkingCopyCase):
    def start(self, command):
        argv, cwd, env = self.command(command, language="zh-CN")
        env.update(SVN_PANEL_LOG_LIMIT="1", SVN_PANEL_THEME="light")
        self.child = subprocess.Popen(argv, cwd=cwd, env=env, text=True, encoding="utf-8",
                                      stdin=subprocess.PIPE, stdout=subprocess.PIPE)
        self.addCleanup(self.stop)
        self.timeout = Timer(40, self.child.kill)
        self.timeout.start()
        hello = self.receive()
        self.assertTrue(hello["light"])
        self.assertEqual(hello["project"], self.wc.name)
        self.assertEqual(hello["strings"]["message.empty"], "请填写提交说明。")
        return hello

    def stop(self):
        self.child.stdin.close()
        try:
            self.assertEqual(self.child.wait(timeout=10), 0)
        finally:
            self.timeout.cancel()
            self.child.stdout.close()
            if self.child.poll() is None:
                self.child.kill()
                self.child.wait()

    def receive(self):
        line = self.child.stdout.readline()
        self.assertTrue(line, "Unexpected backend exit")
        return json.loads(line)

    def request(self, op, error=False, **args):
        print(json.dumps(dict(op=op, **args), ensure_ascii=False), file=self.child.stdin, flush=True)
        reply = self.receive()
        self.assertEqual(reply["op"], op)
        if error:
            self.assertTrue(reply.get("error"), reply)
            return reply["error"]
        self.assertNotIn("error", reply)
        return reply["data"]

    def test_repository_info_is_complete_and_reuses_only_its_own_window(self):
        self.assertEqual(self.start("info")["focus"], "info")
        for command in ("open-panel", "log"):
            self.assertNotIn("reuse", json.loads(self.invoke(command, stdin=b"")))
        self.assertEqual(self.request("info"), {
            "text": self.svn("info", "--", "."),
            "url": self.svn("info", "--show-item", "url", "--", ".").strip(),
        })
        self.assertTrue(json.loads(self.invoke("info", stdin=b""))["reuse"])
        self.assertEqual(self.receive(), {"op": "focus", "data": False})
        self.svn("copy", self.url + "/trunk", self.url + "/branches/dev", "-m", "branch")
        self.svn("switch", self.url + "/branches/dev")
        self.assertTrue(self.request("info")["url"].endswith("/branches/dev"))

    def test_info_shows_chinese_paths_but_copy_url_keeps_the_encoded_address(self):
        branch = "中文文档-研发中心"
        target = self.url + "/branches/" + quote(branch)
        self.svn("copy", self.url + "/trunk", target, "-m", "branch")
        self.svn("switch", target)
        self.start("info")
        info = self.request("info")
        raw = self.svn("info", "--show-item", "url", "--", ".").strip()
        self.assertEqual(info["url"], raw)
        self.assertIn(raw.replace(quote(branch), branch), info["text"])
        self.assertIn("^/branches/" + branch, info["text"])
        self.assertNotIn(quote(branch), info["text"])

    def test_focus_and_confirmed_paths(self):
        self.write(FILE, "selected\n")
        self.write("other.txt", "private\n")
        self.assertEqual(self.start("open-panel")["focus"], "files")
        self.assertTrue(json.loads(self.invoke("focus-commit", stdin=b""))["reuse"])
        self.assertEqual(self.receive(), {"op": "focus", "data": True})
        snapshot = self.request("refresh", force=True)
        rows = {f["row"][0]: f for group in snapshot["groups"] for f in group["files"]}
        self.assertTrue(rows[FILE]["checkable"])
        self.request("set", rows=[rows[FILE]["row"]], checked=True)
        patch = self.request("preview")
        self.assertIn("+selected", patch)
        self.assertNotIn("private", patch)
        self.request("commit", error=True)
        message = '调整界面\n\n第二行 "UTF-8"'
        self.assertEqual(self.request("prepare", message=message), [[FILE, "M"]])
        self.svn("changelist", "winc-staged", "other.txt")
        self.request("commit", error=True)
        self.svn("changelist", "--remove", "other.txt")
        self.request("commit", error=True)  # Expired confirmations cannot be replayed.
        self.request("prepare", message=message)
        self.request("commit")
        # Plain svn log may print '?' on an English Windows code page.
        # Compare the actual UTF-8 revision property and the window's rendering input.
        log = ET.fromstring(self.svn("log", "--xml", "-r", "HEAD"))
        self.assertEqual(log.findtext("logentry/msg"), message)
        self.assertEqual(self.request("log", query="")["entries"][0]["message"], message)
        self.assertEqual(self.svn("cat", "-r", "HEAD", "other.txt"), "base\n")

    def test_stale_rows_and_added_directory(self):
        self.write("other.txt", "private\n")
        (self.wc / "docs").mkdir()
        self.write("docs/first.txt", "new\n")
        self.start("focus-commit")
        snapshot = self.request("refresh")
        rows = {f["row"][0]: f["row"] for group in snapshot["groups"] for f in group["files"]}
        self.svn("changelist", "review", "other.txt")
        self.request("revert", row=rows["other.txt"], error=True)
        self.request("set", rows=[rows["other.txt"]], checked=True, error=True)
        self.assertEqual((self.wc / "other.txt").read_bytes(), b"private\n")
        after = self.request("folder", row=rows["docs"])
        names = {f["row"][0]: f["row"][1] for group in after["groups"] for f in group["files"]}
        self.assertEqual(names["docs"], "A")
        self.assertIn("?", names.values())

    def test_file_history_search_paging_and_diffs(self):
        self.write(FILE, "file change\n")
        self.write("other.txt", "separate change\n")
        self.invoke("commit", scope="all", message="改动\n\n第二行")
        self.svn("update")
        self.assertEqual(self.start("history")["target"], FILE)
        page = self.request("log", query="")
        self.assertTrue(page["more"])
        first, = page["entries"]
        self.assertEqual(first["paths"][first["selected"]][1], "/trunk/" + FILE)
        diff = self.request("diff", revision=3, index=first["selected"])
        self.assertIn("+file change", diff)
        self.assertNotIn("separate change", diff)
        self.assertIn("+separate change", self.request("diff", revision=3, index=None))
        older = self.request("log", query="", before=3)
        self.assertEqual(older["entries"][0]["revision"], 2)
        self.assertFalse(older["more"])
        self.assertEqual(self.request("log", query="第二行")["entries"], [first])
        self.request("diff", revision=2, index=0, error=True)
