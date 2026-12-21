//! Execute the manifest as Winc would, including discovery, stdin and literal arguments.
mod support;
use serde_json::Value;
use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use support::{FILE, Repo};

static MANIFEST: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../plugins/winc-svn-plugin/plugin.json")).unwrap()
});

fn entry(id: &str) -> &'static Value {
    let ui = &MANIFEST["contributes"];
    if let Some(input) = id.strip_prefix('?') {
        &ui["inputs"]
            .as_array()
            .unwrap()
            .iter()
            .find(|i| i["key"] == input)
            .unwrap()["discover"]["command"]
    } else {
        ui["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap()
    }
}

impl Repo {
    fn command(&self, id: &str, params: &[(&str, &str)]) -> Command {
        let spec = entry(id);
        let mut command = Command::new(match spec["command"].as_str().unwrap() {
            "svn" => "svn",
            "winc-svn-ui" => env!("CARGO_BIN_EXE_winc-svn-ui"),
            program => panic!("unexpected program {program}"),
        });
        let param = |key, default| {
            params
                .iter()
                .find_map(|(name, val)| (*name == key).then_some(*val))
                .unwrap_or(default)
        };
        let path = self.wc.join(param("file", FILE));
        let expand = |template: &Value| {
            let mut s = template
                .as_str()
                .unwrap()
                .replace("${file:path}", path.to_str().unwrap())
                .replace("${file:line}", param("line", "1"))
                .replace("${setting:messageLanguage}", param("lang", "en-US"))
                .replace("${setting:panelTheme}", "dark")
                .replace("${setting:logLimit}", "50");
            for (key, val) in params {
                s = s.replace(&format!("${{input:{key}}}"), val);
            }
            assert!(!s.contains("${input:"), "unresolved input {s}");
            s
        };
        if let Some(env) = spec["env"].as_object() {
            command.envs(env.iter().map(|(k, v)| (k, expand(v))));
        }
        if spec["command"] == "svn" {
            command.arg("--non-interactive");
        }
        command
            .current_dir(&self.wc)
            .args(spec["args"].as_array().unwrap().iter().map(expand));
        command
    }

    #[track_caller]
    fn call(&self, id: &str, params: &[(&str, &str)], ok: bool) -> String {
        let mut command = self.command(id, params);
        let output = command.output().unwrap();
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.success(), ok, "{id} {params:?}: {stderr}");
        if ok {
            String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
        } else {
            stderr.into_owned()
        }
    }

    #[track_caller]
    fn invoke(&self, id: &str, params: &[(&str, &str)]) -> String {
        self.call(id, params, true)
    }

    #[track_caller]
    fn reject(&self, id: &str, params: &[(&str, &str)]) -> String {
        self.call(id, params, false)
    }
}

#[test]
fn every_window_launcher_reports_failure_before_ready() {
    let repo = Repo::new();
    // Make session creation fail before the child can open a display. The
    // launcher must return a localized error, not report a successful reuse.
    let unavailable = repo.wc.join("other.txt");
    for id in [
        "open-panel",
        "focus-commit",
        "log",
        "log-search",
        "history",
        "info",
    ] {
        let output = repo
            .command(id, &[("lang", "zh-CN")])
            .env("TMPDIR", &unavailable)
            .env("TEMP", &unavailable)
            .env("TMP", &unavailable)
            .output()
            .unwrap();
        assert!(!output.status.success(), "{id}");
        assert!(output.stdout.is_empty(), "{id}");
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(error.contains("无法打开 SVN 窗口"), "{id}: {error}");
        assert!(error.contains("os error"), "{id}: {error}");
        assert!(!error.contains("图形桌面"), "{id}: {error}");
    }
}

#[test]
fn literal_arguments_and_staged_only_commit() {
    let repo = Repo::new();
    repo.write(FILE, "changed\n");
    repo.write("other.txt", "private\n");
    repo.write("not added", "secret\n");
    repo.invoke("stage", &[]);
    assert!(repo.invoke("status", &[]).contains("winc-staged"));
    assert!(
        repo.invoke("?changed", &[])
            .contains(&format!("./{FILE}\t"))
    );
    assert!(!repo.invoke("?scope", &[]).contains("not added"));
    let patch = repo.invoke("preview", &[("scope", "staged")]);
    assert!(patch.contains("+changed") && !patch.contains("private"));
    let message = "-m 修复 '引号' $(touch NO) & $HOME";
    repo.invoke("commit", &[("scope", "staged"), ("message", message)]);
    assert!(repo.invoke("?revision", &[]).contains(message));
    assert!(!repo.wc.join("NO").exists());
    assert_eq!(
        repo.svn(&["cat", "-r", "HEAD", "--", &format!("{FILE}@")]),
        "changed\n"
    );
    assert_eq!(repo.svn(&["cat", "-r", "HEAD", "other.txt"]), "base\n");
    assert!(!repo.invoke("status", &[]).contains("winc-staged"));
    repo.reject("commit", &[("scope", "staged"), ("message", "empty")]);
    repo.reject("commit", &[("scope", "all"), ("message", " ")]);
    assert_eq!(
        repo.svn(&["info", "--show-item", "revision", "-r", "HEAD", "."])
            .trim(),
        "3"
    );
}

#[test]
fn localization_and_locale_precedence() {
    let repo = Repo::new();
    repo.write(FILE, "changed\n");
    repo.write("other.txt", "separate\n");
    repo.svn(&["changelist", "review {1}", "other.txt"]);
    repo.invoke("stage", &[]);
    for (lang, empty, invalid, staged, group) in [
        (
            "en-US",
            "Enter a commit message.",
            "Select a changed file first.",
            "Staged",
            "Changelist",
        ),
        (
            "zh-CN",
            "请填写提交说明。",
            "请先选择改动文件。",
            "已暂存",
            "变更列表",
        ),
    ] {
        assert_eq!(
            repo.reject(
                "commit",
                &[("scope", "staged"), ("message", " "), ("lang", lang)]
            )
            .trim(),
            empty
        );
        assert_eq!(
            repo.reject("stage-selected", &[("changed", "select"), ("lang", lang)])
                .trim(),
            invalid
        );
        assert!(
            repo.invoke("?changed", &[("lang", lang)])
                .contains(&format!(" · {staged}"))
        );
        assert!(
            repo.invoke("?scope", &[("lang", lang)])
                .contains(&format!("@review {{1}}\t{group} · review {{1}}"))
        );
    }
    for (all, messages, lang, expected) in [
        ("", "", "zh_CN.UTF-8", "已暂存"),
        ("", "en_GB", "zh-Hant-TW", "Staged"),
        ("zh-HK", "en_US", "en_US", "已暂存"),
        ("fr_FR.UTF-8", "", "zh_CN", "Staged"),
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        ("zh_WINC_MISSING.UTF-8", "", "C", "已暂存"),
    ] {
        let output = repo
            .command("?changed", &[("lang", "auto")])
            .env("LC_ALL", all)
            .env("LC_MESSAGES", messages)
            .env("LANG", lang)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{:?}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(String::from_utf8(output.stdout).unwrap().contains(expected));
    }
    assert!(
        repo.reject("commit", &[("scope", "@empty"), ("message", "x")])
            .contains("No changes to commit")
    );
}

#[test]
fn unstage_never_reverts_or_takes_another_changelist() {
    let repo = Repo::new();
    repo.write(FILE, "preserved\n");
    repo.write("other.txt", "my work\n");
    repo.svn(&["changelist", "my group", "other.txt"]);
    repo.invoke("stage-all", &[]);
    assert!(repo.invoke("status", &[]).contains("winc-staged"));
    repo.reject("stage", &[("file", "other.txt")]);
    repo.invoke("unstage", &[("file", "other.txt")]);
    repo.invoke("unstage-all", &[]);
    assert!(repo.invoke("status", &[]).contains("my group"));
    assert!(!repo.invoke("status", &[]).contains("winc-staged"));
    assert_eq!(fs::read(repo.wc.join(FILE)).unwrap(), b"preserved\n");
    assert!(repo.invoke("?scope", &[]).contains("@my group"));
    repo.invoke(
        "commit",
        &[("scope", "@my group"), ("message", "group only")],
    );
    let status = repo.invoke("status", &[]);
    assert!(status.contains(FILE) && !status.contains("other.txt"));
}

#[test]
fn single_selection_paths_are_escaped_and_validated() {
    let repo = Repo::new();
    let name = "new @ file.txt";
    let value = "./new @ file.txt";
    repo.write(name, "new file\n");
    repo.write("other.txt", "unrelated\n");
    assert!(repo.invoke("?changed", &[]).contains(value));
    repo.invoke("stage-selected", &[("changed", value)]);
    repo.invoke("unstage-selected", &[("changed", value)]);
    assert!(
        repo.invoke("status", &[])
            .contains(&format!("A       {name}"))
    );
    repo.invoke("commit", &[("scope", value), ("message", "one")]);
    assert_eq!(
        repo.svn(&["cat", "-r", "HEAD", "--", &format!("{name}@")]),
        "new file\n"
    );
    assert!(repo.invoke("status", &[]).contains("other.txt"));
    repo.reject("commit", &[("scope", value), ("message", "stale")]);
    for value in [
        "./../outside",
        "./%2e%2e/outside",
        "./.svn/wc.db",
        "select",
        "./.",
    ] {
        repo.reject("stage-selected", &[("changed", value)]);
    }
    assert!(!repo.invoke("status", &[]).contains("winc-staged"));
    assert!(
        repo.reject("history", &[("file", "../elsewhere")])
            .contains("outside")
    );
    assert!(
        repo.reject("history", &[("file", ".svn/wc.db")])
            .contains("regular file")
    );
}

#[test]
fn nested_add_and_property_only_commit() {
    let repo = Repo::new();
    fs::create_dir(repo.wc.join("dir")).unwrap();
    repo.write("dir/first", "this file");
    repo.write("dir/other", "not this file");
    repo.invoke("add", &[("file", "dir/first")]);
    repo.invoke("add", &[("file", "dir/other")]);
    repo.invoke(
        "commit",
        &[("scope", "./dir/first"), ("message", "include parents")],
    );
    assert_eq!(repo.svn(&["list", "-r", "HEAD", "dir"]), "first\n");
    repo.svn(&["propset", "custom", "value", "--", &format!("{FILE}@")]);
    let scope = format!("./{FILE}");
    assert!(
        repo.invoke("preview", &[("scope", &scope)])
            .contains("custom")
    );
    repo.invoke("commit", &[("scope", &scope), ("message", "property")]);
    assert!(
        repo.invoke("status", &[])
            .contains(Path::new("dir").join("other").to_str().unwrap())
    );
}

#[test]
fn missing_files_require_explicit_action() {
    let repo = Repo::new();
    let name = format!("./{FILE}");
    let choice = [("changed", name.as_str())];
    fs::remove_file(repo.wc.join(FILE)).unwrap();
    repo.reject("stage-all", &[]);
    repo.invoke("revert-selected", &choice);
    assert!(repo.wc.join(FILE).exists());
    fs::remove_file(repo.wc.join(FILE)).unwrap();
    repo.invoke("stage-selected", &choice);
    assert!(
        repo.invoke("status", &[])
            .contains(&format!("D       {FILE}"))
    );
    assert!(
        repo.invoke("preview", &[("scope", "staged")])
            .contains("-一")
    );
    repo.invoke("revert-selected", &choice);
    assert!(repo.invoke("status", &[]).is_empty());
    repo.write(FILE, "new work");
    repo.reject("commit", &[("scope", "staged"), ("message", "not staged")]);
    repo.svn(&["changelist", "personal", "--", &format!("{FILE}@")]);
    repo.invoke("revert", &[]);
    assert!(repo.invoke("status", &[]).contains("personal"));
    repo.reject("revert-selected", &[("changed", "./.")]);
}

#[test]
fn checkout_uses_a_new_directory_and_preserves_local_data() {
    let mut repo = Repo::new();
    let parent = repo.base.to_str().unwrap();
    let trunk = format!("{}/trunk", repo.url);
    let inputs = [
        ("url", trunk.as_str()),
        ("parent", parent),
        ("name", "新目录@"),
    ];
    let dest = repo.base.join("新目录@");
    assert_eq!(
        repo.invoke("checkout", &inputs).trim(),
        dest.to_str().unwrap()
    );
    repo.reject("checkout", &inputs);
    assert_eq!(
        fs::read(dest.join(FILE)).unwrap(),
        fs::read(repo.wc.join(FILE)).unwrap()
    );
    repo.reject(
        "checkout",
        &[("url", &trunk), ("parent", parent), ("name", "../outside")],
    );
    repo.reject(
        "checkout",
        &[
            ("url", "https://name:pass@example.org/repo"),
            ("parent", parent),
            ("name", "no"),
        ],
    );
    repo.reject(
        "checkout",
        &[
            ("url", &format!("{}/missing", repo.url)),
            ("parent", parent),
            ("name", "not-created"),
        ],
    );
    assert!(!repo.base.join("not-created").exists());
    assert!(repo.invoke("info-remote", &[]).contains("trunk"));
    repo.invoke("cleanup", &[]);
    repo.invoke("authenticate", &[("url", &trunk)]);
    repo.invoke("check-updates", &[]);
    repo.invoke("lock", &[]);
    repo.invoke("unlock", &[]);
    repo.wc = dest;
    repo.write("other.txt", "中文目录中的修改\n");
    repo.invoke("stage", &[("file", "other.txt")]);
    assert!(
        repo.invoke("preview", &[("scope", "staged")])
            .contains("中文目录中的修改")
    );
    repo.invoke(
        "commit",
        &[("scope", "staged"), ("message", "from Unicode folder")],
    );
    assert!(repo.invoke("status", &[]).is_empty());
}

#[test]
fn rollback_edits_only_the_unsaved_buffer_and_preserves_bom_and_crlf() {
    let repo = Repo::new();
    for (line, before, after) in [
        ("2", "一\n改\n三\n末\n", "一\n二\n三\n末\n"),
        ("1", "加\n一\n二\n三\n四\n", "一\n二\n三\n四\n"),
        ("2", "一\n三\n四\n", "一\n二\n三\n四\n"),
        ("4", "一\n二\n三\n", "一\n二\n三\n四\n"),
        ("2", "一\r\n改\r\n三\r\n四\r\n", "一\r\n二\r\n三\r\n四\r\n"),
        (
            "2",
            "\u{feff}一\r\n改\n三\r\n四\n",
            "\u{feff}一\r\n二\n三\r\n四\n",
        ),
    ] {
        let mut child = repo
            .command("rollback", &[("line", line)])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(before.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success());
        assert_eq!(String::from_utf8(output.stdout).unwrap(), after);
    }
    for bytes in ["一\n二\n三\n改\n".as_bytes(), b"\xff", b"\0"] {
        let mut child = repo
            .command("rollback", &[])
            .stdin(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(bytes).unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(!output.status.success());
        if bytes.len() == 1 {
            assert!(String::from_utf8_lossy(&output.stderr).contains("UTF-8"));
        }
    }
    assert!(repo.invoke("status", &[]).is_empty());
}

#[test]
fn text_history_blame_diff_and_keep_local_delete() {
    let repo = Repo::new();
    repo.write(FILE, "一\nnew\n");
    for cmd in ["diff-file", "diff-all"] {
        assert!(repo.invoke(cmd, &[]).contains("+new"));
    }
    assert!(repo.invoke("history-text", &[]).contains("initial"));
    assert!(
        repo.invoke("log-search-text", &[("search", "init")])
            .contains("initial")
    );
    let blame = repo.invoke("blame", &[]);
    assert!(
        blame
            .lines()
            .any(|l| l.trim_start().starts_with('2') && l.ends_with('一'))
    );
    assert!(
        blame
            .lines()
            .any(|l| l.trim_start().starts_with('-') && l.ends_with("new"))
    );
    assert!(repo.invoke("?revision", &[]).contains("2\tr2"));
    assert!(
        repo.invoke("revision", &[("revision", "2")])
            .contains("initial")
    );
    for rev in ["2", "HEAD"] {
        assert!(
            repo.invoke("revision-diff", &[("revision", rev)])
                .contains("+一")
        );
    }
    assert!(repo.invoke("file-info", &[]).contains(FILE));
    repo.invoke("revert", &[]);
    assert!(repo.invoke("status", &[]).is_empty());
    repo.invoke("delete", &[]);
    assert!(repo.wc.join(FILE).exists());
    assert!(
        repo.invoke("status", &[])
            .contains(&format!("D       {FILE}"))
    );
}

#[test]
fn switch_and_merge_use_only_the_repository_source() {
    let repo = Repo::new();
    repo.write("other.txt", "not in branch\n");
    let branch = "^/branches/test";
    repo.invoke(
        "create-branch",
        &[("branch", branch), ("message", "branch")],
    );
    repo.reject(
        "create-branch",
        &[("branch", branch), ("message", "must not nest")],
    );
    assert!(!repo.svn(&["list", branch]).contains("trunk/"));
    assert!(
        repo.invoke("revision", &[("revision", "HEAD")])
            .contains("initial")
    );
    assert_eq!(repo.svn(&["cat", &format!("{branch}/other.txt")]), "base\n");
    repo.invoke("revert", &[("file", "other.txt")]);
    repo.invoke("switch", &[("branch", branch)]);
    repo.write("other.txt", "feature\n");
    repo.invoke("commit", &[("scope", "all"), ("message", "feature")]);
    repo.invoke("switch", &[("branch", "^/trunk")]);
    repo.invoke("merge-preview", &[("branch", branch)]);
    assert_eq!(fs::read(repo.wc.join("other.txt")).unwrap(), b"base\n");
    repo.invoke("merge-branch", &[("branch", branch)]);
    assert_eq!(fs::read(repo.wc.join("other.txt")).unwrap(), b"feature\n");
    assert!(repo.invoke("status", &[]).contains("other.txt"));
}

#[test]
fn svn_alone_on_path_is_sufficient_to_stage_preview_commit_and_list() {
    let repo = Repo::new();
    repo.write(FILE, "checked\n");
    repo.write("other.txt", "untouched\n");
    for (id, params, expected) in [
        ("stage", vec![], "winc-staged"),
        ("?changed", vec![], "Staged"),
        ("preview", vec![("scope", "staged")], "+checked"),
        (
            "commit",
            vec![("scope", "staged"), ("message", "single native binary")],
            "",
        ),
        ("?revision", vec![], "single native binary"),
    ] {
        let output = repo
            .command(id, &params)
            .env("PATH", &repo.bin)
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{id} {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            String::from_utf8_lossy(&output.stdout).contains(expected),
            "{id}"
        );
    }
    assert_eq!(repo.svn(&["cat", "-r", "HEAD", "other.txt"]), "base\n");
    let error = repo
        .command("?changed", &[])
        .env("PATH", repo.base.join("missing"))
        .output()
        .unwrap();
    assert!(!error.status.success());
    assert!(String::from_utf8_lossy(&error.stderr).contains("on PATH"));
}
