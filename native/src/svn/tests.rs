use super::*;
use crate::bridge::{Bridge, Session};
use serde_json::{Value, json};
use std::fs;
use std::sync::atomic::AtomicBool;
use std::time::Duration;

#[path = "../../tests/support/mod.rs"]
mod support;
use support::{FILE, Repo, create_repo};

impl Repo {
    fn client(&self) -> Svn {
        Svn::new(self.wc.clone())
    }

    fn backend(&self) -> Backend {
        Backend::new(self.client(), ".".into(), 1)
    }
}

impl Backend {
    fn request(&mut self, value: Value) -> Value {
        self.handle(value, &AtomicBool::new(false)).unwrap()
    }

    fn reject(&mut self, value: Value) {
        self.handle(value, &AtomicBool::new(false)).unwrap_err();
    }

    fn refresh_data(&mut self) -> Value {
        self.request(json!({"op":"refresh"}))
    }

    fn check(&mut self, rows: Value) -> Value {
        self.request(json!({"op":"set","rows":rows,"checked":true}))
    }

    fn prepare(&mut self, message: &str) -> Value {
        self.request(json!({"op":"prepare","message":message}))
    }
}

fn files(data: &Value) -> impl Iterator<Item = &Value> {
    data["groups"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|g| g["files"].as_array().unwrap())
}

fn file<'a>(data: &'a Value, name: &str) -> &'a Value {
    files(data)
        .find(|f| f["row"][0] == name)
        .unwrap_or_else(|| panic!("{name} missing from {data}"))
}

#[test]
fn chinese_in_localized_urls_preserves_ascii_escapes_and_non_urls() {
    let local = "工作副本根目录： /tmp/%E4%B8%AD\n最后修改的作者： %E4%B8%AD\n";
    let suffix = "/%20%23%2F%25%0A%FF+%25E4%25B8%25AD?x=%E4%B8%AD";
    for prefix in [
        "URL: https://example.org/",
        "相对 URL： ^/",
        "版本库根: svn+ssh://host/",
        "Repository Root: file:///",
        "Relative URL: ^/",
    ] {
        let report = format!("{local}{prefix}%e4%b8%ad%E6%96%87{suffix}\n\n");
        assert_eq!(
            log::display_info(&report),
            format!("{local}{prefix}中文{suffix}\n\n")
        );
    }
    let unsafe_chars = "URL: https://host/%E2%80%AE/%C0%AF/%F0%9F/%E5ZZ%AD\n";
    assert_eq!(log::display_info(unsafe_chars), unsafe_chars);
}

#[test]
fn info_keeps_all_fields_and_original_url_after_switch() {
    let repo = Repo::new();
    let mut backend = repo.backend();
    let info = backend.request(json!({"op":"info"}));
    assert_eq!(info["text"], repo.svn(&["info", "--", "."]));
    let branch = "中文文档-研发中心";
    const ENCODE: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC.remove(b'-');
    let encoded = percent_encoding::utf8_percent_encode(branch, ENCODE).to_string();
    let target = format!("{}/branches/{encoded}", repo.url);
    repo.svn(&[
        "copy",
        &format!("{}/trunk", repo.url),
        &target,
        "-m",
        "branch",
    ]);
    repo.svn(&["switch", &target]);
    let info = backend.request(json!({"op":"info"}));
    let url = repo.svn(&["info", "--show-item", "url", "--", "."]);
    assert_eq!(info["url"], url.trim());
    let text = info["text"].as_str().unwrap();
    assert!(text.contains(&url.trim().replace(&encoded, branch)));
    assert!(text.contains(&format!("^/branches/{branch}")));
    assert!(!text.contains(&encoded));
}

#[test]
fn focus_is_scoped_by_root_screen_and_target() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path();
    let mut stage = Session::open(path, "files", ".").unwrap().unwrap();
    let mut log = Session::open(path, "log", ".").unwrap().unwrap();
    let mut info = Session::open(path, "info", ".").unwrap().unwrap();
    let _file = Session::open(path, "history", "a").unwrap().unwrap();
    let _other = Session::open(&path.join("other"), "files", ".")
        .unwrap()
        .unwrap();
    for focus in ["commit", "search", "info"] {
        assert!(Session::open(path, focus, ".").unwrap().is_none());
    }
    assert_eq!(stage.focus().unwrap(), Some(true));
    assert_eq!(log.focus().unwrap(), Some(true));
    assert_eq!(info.focus().unwrap(), Some(false));
    assert_eq!(stage.focus().unwrap(), None);
    drop(stage);
    assert!(Session::open(path, "commit", ".").unwrap().is_some());
}

#[test]
fn worker_refreshes_reuses_and_handles_errors_without_a_subprocess() {
    let repo = Repo::new();
    let (cfg, mut b) = Bridge::start(repo.client(), &repo.wc, &["files"], false)
        .unwrap()
        .unwrap();
    assert_eq!(cfg.project, repo.wc.file_name().unwrap().to_str().unwrap());
    assert_eq!(cfg.focus, "files");
    b.listen(cpui::Waker::new(|| {}));
    let receive = || b.events.recv_timeout(Duration::from_secs(10)).unwrap();
    b.send.send(json!({"op":"refresh"})).unwrap();
    let reply = receive();
    assert_eq!(reply.data["groups"], json!([]), "{:?}", reply.error);
    assert!(
        Bridge::start(repo.client(), &repo.wc, &["commit"], false)
            .unwrap()
            .is_none()
    );
    let focus = receive();
    assert_eq!(focus.op, "focus");
    assert_eq!(focus.data, true);
    b.send.send(json!({"op":"commit"})).unwrap();
    assert!(receive().error.is_some());
    b.send.send(json!({"op":"info"})).unwrap();
    assert!(receive().data["url"].as_str().unwrap().ends_with("/trunk"));
}

#[test]
fn preview_and_commit_consume_exactly_one_approval() {
    let repo = Repo::new();
    repo.write(FILE, "selected\n");
    repo.write("other.txt", "private\n");
    let mut panel = repo.backend();
    let snapshot = panel.refresh_data();
    assert_eq!(file(&snapshot, FILE)["checkable"], true);
    panel.check(json!([file(&snapshot, FILE)["row"]]));
    let preview = panel.request(json!({"op":"preview"}));
    let patch = preview.as_str().unwrap();
    assert!(patch.contains("+selected") && !patch.contains("private"));
    panel.reject(json!({"op":"commit"}));
    let message = "调整界面\n\n第二行 \"UTF-8\"";
    assert_eq!(panel.prepare(message), json!([[FILE, "M"]]));
    repo.svn(&["changelist", "winc-staged", "other.txt"]);
    panel.reject(json!({"op":"commit"}));
    repo.svn(&["changelist", "--remove", "other.txt"]);
    panel.reject(json!({"op":"commit"}));
    panel.prepare(message);
    panel.request(json!({"op":"commit"}));
    assert_eq!(
        panel.request(json!({"op":"log","query":""}))["entries"][0]["message"],
        message
    );
    assert_eq!(repo.svn(&["cat", "-r", "HEAD", "other.txt"]), "base\n");
}

#[test]
fn stale_and_foreign_selections_cannot_change_the_commit_or_revert() {
    let repo = Repo::new();
    repo.write(FILE, "mine");
    repo.write("other.txt", "private");
    let mut panel = repo.backend();
    let snapshot = panel.refresh_data();
    let other = &file(&snapshot, "other.txt")["row"];
    repo.svn(&["changelist", "review", "other.txt"]);
    panel.reject(json!({"op":"revert","row":other}));
    panel.reject(json!({"op":"set","rows":[other],"checked":true}));
    let now = panel.refresh_data();
    assert_eq!(file(&now, "other.txt")["checkable"], false);
    panel.reject(json!({"op":"set","rows":[file(&now,"other.txt")["row"]],"checked":true}));
    assert_eq!(fs::read(repo.wc.join("other.txt")).unwrap(), b"private");
    repo.svn(&["changelist", "winc-staged", "--", &format!("{FILE}@")]);
    panel.reject(json!({"op":"prepare","message":"stale"}));
    panel.refresh_data();
    panel.prepare("ok");
    repo.svn(&["changelist", "winc-staged", "other.txt"]);
    panel.reject(json!({"op":"commit"}));
    assert_eq!(
        repo.svn(&["info", "--show-item", "revision", "-r", "HEAD", "."])
            .trim(),
        "2"
    );
    assert_eq!(repo.svn(&["cat", "-r", "HEAD", "other.txt"]), "base\n");
}

#[test]
fn scan_counts_groups_and_stages_only_chosen_files() {
    let repo = Repo::new();
    repo.write(FILE, "一\n++new\n--literal\n四\n");
    repo.write("other.txt", "private");
    repo.svn(&["changelist", "team", "other.txt"]);
    repo.write("new @file%1.txt", "one\r\ntwo");
    repo.write("bin", "\0hello");
    fs::create_dir(repo.wc.join("dir")).unwrap();
    repo.write("dir/hidden", "never add the tree");
    let mut panel = repo.backend();
    let snapshot = panel.refresh_data();
    assert!(snapshot["location"].as_str().unwrap().contains("trunk"));
    assert_eq!(snapshot["groups"].as_array().unwrap().len(), 3);
    assert_eq!(file(&snapshot, FILE)["counts"], json!([2, 2]));
    assert_eq!(file(&snapshot, "new @file%1.txt")["counts"], json!([2, 0]));
    assert!(file(&snapshot, "bin")["counts"].is_null());
    assert_eq!(file(&snapshot, "dir")["folder"], true);
    assert_eq!(file(&snapshot, "dir")["checkable"], false);
    panel.reject(json!({"op":"set","checked":true,"rows":[file(&snapshot,"dir")["row"]]}));
    let rows: Vec<_> = files(&snapshot)
        .filter(|f| f["checkable"] == true && f["row"][0] != "bin")
        .map(|f| &f["row"])
        .collect();
    assert_eq!(rows.len(), 2);
    panel.check(json!(rows));
    let approved = panel.prepare("two files\n\n中文正文");
    assert_eq!(approved, json!([[FILE, "M"], ["new @file%1.txt", "A"]]));
    panel.request(json!({"op":"commit"}));
    assert!(repo.svn(&["status"]).contains("team"));
    assert!(!repo.svn(&["list", "-r", "HEAD"]).contains("dir"));
    assert_eq!(
        repo.client()
            .run(&["cat", "-r", "HEAD", "--", "new @file%1.txt@"])
            .unwrap(),
        b"one\r\ntwo"
    );
}

#[test]
fn missing_file_and_added_parent_do_not_include_siblings() {
    let repo = Repo::new();
    fs::remove_file(repo.wc.join(FILE)).unwrap();
    fs::create_dir(repo.wc.join("new")).unwrap();
    repo.write("new/a", "include");
    repo.write("new/b", "exclude");
    repo.svn(&["add", "new"]);
    let mut panel = repo.backend();
    let snapshot = panel.refresh_data();
    let name = Path::new("new").join("a");
    let name = name.to_str().unwrap();
    assert_eq!(file(&snapshot, "new")["file"], false);
    panel.check(json!([
        file(&snapshot, FILE)["row"],
        file(&snapshot, name)["row"]
    ]));
    assert_eq!(
        panel.prepare("add one and delete"),
        json!([[FILE, "D"], ["new", "A"], [name, "A"]])
    );
    panel.request(json!({"op":"commit"}));
    assert_eq!(repo.svn(&["list", "-r", "HEAD", "new"]), "a\n");
    assert!(!repo.svn(&["list", "-r", "HEAD"]).contains(FILE));
}

#[test]
fn add_folder_is_non_recursive_then_pick_one_child() {
    let repo = Repo::new();
    fs::create_dir(repo.wc.join("docs @")).unwrap();
    repo.write("docs @/keep.md", "private");
    repo.write("docs @/include.md", "include");
    let mut panel = repo.backend();
    let before = panel.refresh_data();
    let children = panel.request(json!({"op":"folder","row":file(&before,"docs @")["row"]}));
    assert_eq!(files(&children).filter(|f| f["row"][1] == "?").count(), 2);
    let name = Path::new("docs @").join("include.md");
    let name = name.to_str().unwrap();
    panel.check(json!([file(&children, name)["row"]]));
    assert_eq!(
        panel.prepare("one child"),
        json!([["docs @", "A"], [name, "A"]])
    );
    panel.request(json!({"op":"commit"}));
    assert_eq!(
        repo.svn(&["list", "-r", "HEAD", "--", "docs @@"]),
        "include.md\n"
    );
    assert_eq!(
        fs::read(repo.wc.join("docs @/keep.md")).unwrap(),
        b"private"
    );
}

#[test]
fn empty_and_absent_revisions_are_distinct_from_authentication_failures() {
    let repo = Repo::new();
    let url = create_repo(&repo.base.join("empty"));
    repo.svn_at(&repo.base, &["checkout", &url, "empty-wc"]);
    let svn = Svn::new(repo.base.join("empty-wc"));
    for q in ["", "r999"] {
        let (page, more) = svn
            .read_log(".", 10, q, None, true, &AtomicBool::new(false))
            .unwrap();
        assert!(page.is_empty() && !more);
    }
    assert!(!log::missing_revision(
        "svn: E170001: authentication failed"
    ));
}

#[test]
fn search_and_page_across_unrelated_revisions_and_utf8_messages() {
    let repo = Repo::new();
    let svn = repo.client();
    let message = "调整 <UI> & config\n\n第二行\n末行";
    repo.write(FILE, "changed lines\n");
    dispatch(&svn, &["commit", "all", message]).unwrap();
    repo.write("other.txt", "only the other file\n");
    repo.svn(&["commit", "-m", "other file"]);
    repo.svn(&[
        "mkdir",
        "-m",
        "unrelated",
        &format!("{}/branches/elsewhere", repo.url),
    ]);
    let mut panel = Backend::new(svn, ".".into(), 2);
    let first = panel.request(json!({"op":"log","query":""}));
    assert_eq!(first["more"], true);
    assert_eq!(first["entries"][0]["revision"], 4);
    let entry = &first["entries"][1];
    assert_eq!(entry["revision"], 3);
    assert_eq!(entry["message"], message);
    assert_eq!(
        entry["paths"],
        json!([["M", format!("/trunk/{FILE}"), "", ""]])
    );
    chrono::NaiveDateTime::parse_from_str(entry["date"].as_str().unwrap(), "%Y-%m-%d %H:%M:%S")
        .unwrap();
    let second = panel.request(json!({"op":"log","query":"","before":3}));
    assert_eq!(second["more"], false);
    assert_eq!(second["entries"][0]["revision"], 2);
    assert_eq!(second["entries"][1]["revision"], 1);
    for query in ["r3", "R3", "第二行", "<UI>"] {
        assert_eq!(
            panel.request(json!({"op":"log","query":query}))["entries"],
            json!([entry])
        );
    }
    assert_eq!(
        panel.request(json!({"op":"log","query":"never matched"}))["entries"],
        json!([])
    );
    assert_eq!(
        panel.request(json!({"op":"log","query":"other.txt"}))["entries"][0]["revision"],
        4
    );
    let (hits, more) = repo
        .client()
        .filtered_log(".", 2, "第二行", None, &AtomicBool::new(false))
        .unwrap();
    assert!(!more);
    assert_eq!(hits[0].revision, 3);
    assert!(
        repo.client()
            .filtered_log(".", 2, "", None, &AtomicBool::new(true))
            .unwrap()
            .0
            .is_empty()
    );
}

#[test]
fn history_selects_the_requested_path_in_a_multi_file_commit() {
    let repo = Repo::new();
    repo.write(FILE, "file change\n");
    repo.write("other.txt", "separate change\n");
    dispatch(&repo.client(), &["commit", "all", "改动\n\n第二行"]).unwrap();
    repo.svn(&["update"]);
    let mut panel = Backend::new(repo.client(), FILE.into(), 1);
    let page = panel.request(json!({"op":"log","query":""}));
    let entry = &page["entries"][0];
    assert_eq!(page["more"], true);
    assert_eq!(
        entry["paths"][entry["selected"].as_u64().unwrap() as usize][1],
        format!("/trunk/{FILE}")
    );
    let diff = panel.request(json!({"op":"diff","revision":3,"index":entry["selected"]}));
    let text = diff.as_str().unwrap();
    assert!(text.contains("+file change") && !text.contains("separate change"));
    assert!(
        panel
            .request(json!({"op":"diff","revision":3,"index":null}))
            .as_str()
            .unwrap()
            .contains("+separate change")
    );
    let older = panel.request(json!({"op":"log","query":"","before":3}));
    assert_eq!(older["entries"][0]["revision"], 2);
    assert_eq!(older["more"], false);
    assert_eq!(
        panel.request(json!({"op":"log","query":"第二行"}))["entries"],
        json!([entry])
    );
    panel.reject(json!({"op":"diff","revision":2,"index":0}));
    panel.reject(json!({"op":"diff","revision":3,"index":123}));
}

#[test]
fn file_history_follows_move_and_deletion_and_rejects_traversal() {
    let repo = Repo::new();
    let new = "new file@name #100%.txt";
    repo.svn(&["move", "--", "other.txt", new]);
    repo.svn(&["commit", "-m", "move file"]);
    repo.write(new, "changed after move\n");
    repo.svn(&["commit", "-m", "update file"]);
    repo.svn(&["update"]);
    let mut panel = Backend::new(repo.client(), new.into(), 2);
    let page = panel.request(json!({"op":"log","query":""}));
    let moved = &page["entries"][1];
    assert_eq!(
        moved["paths"][moved["selected"].as_u64().unwrap() as usize],
        json!(["A", format!("/trunk/{new}"), "/trunk/other.txt", "2"])
    );
    assert!(
        panel
            .request(json!({"op":"diff","revision":4,"index":0}))
            .as_str()
            .unwrap()
            .contains("+changed after move")
    );
    let old = panel.request(json!({"op":"log","query":"","before":3}));
    let entry = &old["entries"][0];
    assert_eq!(
        entry["paths"][entry["selected"].as_u64().unwrap() as usize][1],
        "/trunk/other.txt"
    );
    repo.svn(&["delete", "--", &format!("{new}@")]);
    repo.svn(&["commit", "-m", "remove"]);
    let mut panel = repo.backend();
    let last = panel.request(json!({"op":"log","query":""}));
    assert_eq!(last["entries"][0]["paths"][0][0], "D");
    assert!(
        panel
            .request(json!({"op":"diff","revision":5,"index":0}))
            .as_str()
            .unwrap()
            .contains("-changed after move")
    );
    assert!(
        repo.client()
            .log_diff(
                4,
                Some(&("M".into(), "/trunk/../other".into(), "".into(), "".into()))
            )
            .is_err()
    );
}

#[test]
fn patch_counts_include_changes_that_resemble_headers() {
    let patch=b"Index: doc.txt\n===\n--- doc.txt\t(revision 2)\n+++ doc.txt\t(working copy)\n@@ -1,2 +1 @@\n--- removed\n-x\n+++ added\n@@ -400 +400 @@\n-before\n+after\n\\ No newline at end of file\nIndex: new\n===\n--- new\t(revision 0)\n+++ new\t(working copy)\n@@ -0,0 +1 @@\n+data\n";
    assert_eq!(
        panel::patch_counts(patch),
        HashMap::from([("doc.txt".into(), (2, 3)), ("new".into(), (1, 0))])
    );
}

#[test]
fn a_long_selection_is_previewed_in_batches_but_committed_as_one_revision() {
    let repo = Repo::new();
    for i in 0..245 {
        repo.write(
            &format!("item {i:03} @{}.txt", "ab".repeat(66)),
            &format!("chosen {i:03}\n"),
        );
    }
    repo.write(FILE, "not selected");
    let mut panel = repo.backend();
    let data = panel.refresh_data();
    let rows: Vec<_> = files(&data)
        .filter(|f| f["row"][1] == "?")
        .map(|f| &f["row"])
        .collect();
    panel.check(json!(rows));
    let preview = panel.request(json!({"op":"preview"}));
    let text = preview.as_str().unwrap();
    assert_eq!(text.matches("+chosen ").count(), 245);
    assert!(!text.contains("not selected"));
    let scope = panel.prepare("one transaction");
    assert!(
        scope
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r[0].as_str().unwrap().len())
            .sum::<usize>()
            > 32767
    );
    panel.request(json!({"op":"commit"}));
    assert_eq!(
        repo.svn(&["info", "--show-item", "revision", "-r", "HEAD", "."])
            .trim(),
        "3"
    );
    assert_eq!(
        repo.svn(&["list", "-r", "HEAD"]).matches("item ").count(),
        245
    );
    assert_eq!(
        repo.client().changes(".").unwrap(),
        vec![(FILE.into(), "M".into(), "".into())]
    );
}

#[test]
fn cache_invalidates_and_large_selection_can_be_unstaged() {
    let repo = Repo::new();
    for i in 0..250 {
        repo.write(&format!("new-{i}.txt"), "line\n");
    }
    repo.write(FILE, "edit");
    let mut panel = repo.backend();
    let first = panel.refresh_data();
    assert_eq!(files(&first).count(), 251);
    assert_eq!(panel.refresh_data(), first);
    repo.write("new-123.txt", "one\ntwo\n");
    assert_eq!(
        file(&panel.refresh_data(), "new-123.txt")["counts"],
        json!([2, 0])
    );
    let rows: Vec<_> = files(&first)
        .filter(|f| f["row"][1] == "?")
        .map(|f| &f["row"])
        .collect();
    let checked = panel.check(json!(rows));
    let staged: Vec<_> = files(&checked)
        .filter(|f| f["row"][2] == STAGED)
        .map(|f| &f["row"])
        .collect();
    assert_eq!(staged.len(), 250);
    panel.request(json!({"op":"set","rows":staged,"checked":false}));
    assert!(
        repo.client()
            .changes(".")
            .unwrap()
            .iter()
            .all(|r| r.2.is_empty())
    );
}

#[test]
fn compare_uses_readonly_base_and_empty_side_for_deleted_or_added_files() {
    let repo = Repo::new();
    let svn = repo.client();
    repo.write(FILE, "changed\n");
    for rev in ["BASE", "PREV", "2"] {
        let view = svn.editor("compare", FILE, rev).unwrap();
        assert_eq!(view.args[..2], ["--wait", "--diff"]);
        let left = PathBuf::from(&view.args[2]);
        assert_eq!(fs::read_to_string(&left).unwrap(), "一\n二\n三\n四\n");
        assert!(left.metadata().unwrap().permissions().readonly());
        assert_eq!(Path::new(&view.args[3]), repo.wc.join(FILE));
        drop(view);
        assert!(!left.exists());
    }
    assert!(svn.editor("compare", FILE, "--bad").is_err());
    repo.write("%20 @.txt", "new contents\n");
    let name = svn.selected("./%2520 @.txt").unwrap();
    let view = svn.editor("compare", &name, "BASE").unwrap();
    assert!(fs::read(&view.args[2]).unwrap().is_empty());
    assert_eq!(fs::read(&view.args[3]).unwrap(), b"new contents\n");
    repo.svn(&["revert", "--", &peg(FILE)]);
    repo.svn(&["delete", "--keep-local", "--", &peg(FILE)]);
    let deleted = svn.editor("compare", FILE, "BASE").unwrap();
    assert!(fs::read(&deleted.args[3]).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(repo.wc.join(FILE)).unwrap(),
        "一\n二\n三\n四\n"
    );
}

#[test]
fn conflict_merges_in_order_and_requires_markers_removed() {
    let repo = Repo::new();
    let svn = repo.client();
    repo.svn_at(
        &repo.base,
        &["checkout", &format!("{}/trunk", repo.url), "second"],
    );
    let other = repo.base.join("second");
    fs::write(other.join(FILE), "incoming\n").unwrap();
    repo.svn_at(&other, &["commit", "-m", "remote"]);
    repo.write(FILE, "mine\n");
    repo.svn(&["update", "--accept", "postpone"]);
    let view = svn.editor("merge", FILE, "").unwrap();
    assert_eq!(view.args[0], "--merge");
    assert_eq!(Path::new(&view.args[4]), repo.wc.join(FILE));
    for (arg, content) in view.args[1..4]
        .iter()
        .zip(["mine\n", "incoming\n", "一\n二\n三\n四\n"])
    {
        assert_eq!(fs::read_to_string(arg).unwrap(), content);
    }
    assert!(dispatch(&svn, &["commit", "all", "must fail"]).is_err());
    assert!(svn.resolve(FILE).is_err());
    repo.write(FILE, "merged\n");
    svn.resolve(FILE).unwrap();
    dispatch(&svn, &["commit", "all", "fixed"]).unwrap();
    repo.svn(&["update", "--", &peg(FILE)]);
    assert!(repo.svn(&["status"]).is_empty());
    assert!(svn.resolve(FILE).is_err());
}

#[test]
fn unicode_and_percent_in_file_choices_are_decoded_once_for_winc() {
    let repo = Repo::new();
    let svn = repo.client();
    let name = "中文 & 100% @2.txt";
    repo.write(name, "内容\n");
    let value = "./中文 & 100%25 @2.txt";
    let choices = String::from_utf8(dispatch(&svn, &["changes"]).unwrap()).unwrap();
    assert!(choices.contains(&format!("{value}\t")));
    let view = svn
        .editor("open", &svn.selected(value).unwrap(), "")
        .unwrap();
    assert_eq!(view.args, [repo.wc.join(name).into_os_string()]);
    assert_eq!(fs::read_to_string(&view.args[0]).unwrap(), "内容\n");
    let staged = dispatch(&svn, &["selected-stage", value]);
    #[cfg(windows)]
    if windows::encode(name).is_none() {
        let error = staged.unwrap_err().to_string();
        assert!(error.contains("E721113") && error.contains(t("script.windowsEncoding")));
        return;
    }
    staged.unwrap();
    assert!(
        String::from_utf8(dispatch(&svn, &["changes"]).unwrap())
            .unwrap()
            .contains(&format!("{value}\tA"))
    );
}

#[test]
fn reject_paths_outside_the_working_copy_and_metadata() {
    let repo = Repo::new();
    let svn = repo.client();
    for path in [
        "../other",
        ".svn/wc.db",
        "nested/../other",
        "dir/.svn/secret",
    ] {
        assert!(svn.local_path(path).is_err());
    }
    assert!(svn.local_path(repo.base.to_str().unwrap()).is_err());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&repo.base, repo.wc.join("link")).unwrap();
        assert!(svn.local_path("link").is_err());
        assert!(svn.local_path("link/repo").is_err());
    }
}
