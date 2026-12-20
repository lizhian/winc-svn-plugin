use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

static MANIFEST: LazyLock<Value> = LazyLock::new(|| {
    serde_json::from_str(include_str!("../../plugins/winc-svn-plugin/plugin.json")).unwrap()
});

fn items<'a>(record: &'a Value, key: &str) -> &'a [Value] {
    record[key].as_array().unwrap()
}

fn field<'a>(record: &'a Value, key: &str) -> &'a str {
    record[key].as_str().unwrap()
}

#[test]
fn translations_and_ui_references() {
    let english: BTreeMap<String, String> = serde_json::from_str(include_str!(
        "../../plugins/winc-svn-plugin/locales/en-US.json"
    ))
    .unwrap();
    let chinese: BTreeMap<String, String> = serde_json::from_str(include_str!(
        "../../plugins/winc-svn-plugin/locales/zh-CN.json"
    ))
    .unwrap();
    assert!(english.keys().eq(chinese.keys()));
    let fields = |s: &str| {
        s.split('{')
            .skip(1)
            .filter_map(|s| s.split_once('}').map(|(k, _)| k.to_owned()))
            .collect::<BTreeSet<_>>()
    };
    for (key, label) in &english {
        assert!(!label.is_empty() && !chinese[key].is_empty(), "{key}");
        assert_eq!(fields(label), fields(&chinese[key]), "{key}");
    }
    for key in MANIFEST
        .to_string()
        .split('"')
        .filter_map(|s| s.strip_prefix('%')?.strip_suffix('%'))
    {
        assert!(english.contains_key(key), "{key}");
    }
    let ui = &MANIFEST["contributes"];
    let commands: BTreeMap<_, _> = items(ui, "commands")
        .iter()
        .map(|c| (field(c, "id"), c))
        .collect();
    assert_eq!(commands.len(), items(ui, "commands").len());
    let mut targets: BTreeSet<String> = commands.keys().map(|s| s.to_string()).collect();
    let inputs: BTreeSet<_> = items(ui, "inputs")
        .iter()
        .map(|i| field(i, "key"))
        .collect();
    for d in items(ui, "dialogs") {
        targets.insert(format!("dialog:lizhian.svn.{}", field(d, "id")));
        let values: BTreeSet<_> = items(d, "fields")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        assert!(values.is_subset(&inputs));
        let buttons = items(d, "fields")
            .iter()
            .filter(|f| f.is_object())
            .chain(d["footer"].get("left"))
            .chain(items(&d["footer"], "right"));
        for button in buttons {
            let c = commands[field(button, "command")];
            for input in fields(&c.to_string())
                .iter()
                .filter_map(|s| s.strip_prefix("input:"))
            {
                assert!(values.contains(input), "{input}");
            }
        }
    }
    for section in ["buttons", "menus", "keybindings"] {
        for item in items(ui, section) {
            assert!(targets.contains(field(item, "command")));
        }
    }
}

#[test]
fn scoped_process_permissions_and_command_safety() {
    assert_eq!(MANIFEST["version"], env!("CARGO_PKG_VERSION"));
    assert_eq!(
        MANIFEST["permissions"],
        json!([
            {"kind":"process","command":"winc-svn-ui","args":["svn"]},
            {"kind":"process","command":"svn"}
        ])
    );
    assert_eq!(MANIFEST["requires"][1]["program"], "winc-svn-ui");
    assert!(
        field(&MANIFEST["requires"][1], "url")
            .ends_with(&format!("/releases/tag/v{}", env!("CARGO_PKG_VERSION")))
    );
    let ui = &MANIFEST["contributes"];
    let commands = items(ui, "commands");
    let find = |id: &str| commands.iter().find(|v| v["id"] == id).unwrap();
    let inputs = items(ui, "inputs");
    let discover = inputs
        .iter()
        .filter_map(|i| i.get("discover").map(|d| &d["command"]));
    assert_eq!(discover.clone().count(), 3);
    for cmd in commands.iter().chain(discover) {
        assert_eq!(cmd["shell"], false);
        assert!(!items(cmd, "args").contains(&json!("--force")));
        if cmd["command"] == "winc-svn-ui" {
            assert_eq!(cmd["args"][0], "svn");
            assert_eq!(
                cmd["env"]["SVN_PLUGIN_LANGUAGE"],
                "${setting:messageLanguage}"
            );
        } else {
            assert_eq!(cmd["command"], "svn");
        }
        if let Some(id) = cmd["id"].as_str()
            && !matches!(id, "authenticate" | "checkout")
        {
            assert_eq!(cmd["when"]["projectFiles"], json!([".svn"]));
        }
    }
    for id in [
        "commit",
        "delete",
        "revert",
        "revert-selected",
        "rollback",
        "resolve",
        "create-branch",
        "switch",
        "merge-branch",
    ] {
        assert!(!field(find(id), "confirm").is_empty(), "{id}");
    }
    assert_eq!(find("rollback")["stdin"], "document");
    assert_eq!(find("rollback")["output"], "replaceDocument");
    assert_eq!(
        inputs.iter().find(|i| i["key"] == "message").unwrap()["remember"],
        false
    );
    for id in [
        "open-panel",
        "focus-commit",
        "log",
        "log-search",
        "history",
        "info",
    ] {
        let cmd = find(id);
        assert_eq!(cmd["command"], "winc-svn-ui");
        assert_eq!(cmd["args"][1], "panel");
        assert_eq!(cmd["when"]["remote"], false);
        assert_eq!(cmd["in"], "background");
        assert_eq!(cmd["output"], json!({"to":"notify","title":false}));
    }
    let buttons = items(ui, "buttons");
    let status: Vec<_> = buttons
        .iter()
        .filter(|b| b["where"] == "statusBar")
        .map(|b| (b["when"]["remote"].as_bool().unwrap(), field(b, "command")))
        .collect();
    assert_eq!(status, [(false, "info"), (true, "info-remote")]);
    assert_eq!(find("info")["args"][2], "info");
    assert_eq!(find("info")["save"], "none");
    assert_eq!(find("info-remote")["output"], "newDocument");
    assert_eq!(find("info-remote")["when"]["remote"], true);
    for bar in ["toolbar", "tabBar", "statusBar"] {
        assert!(buttons.iter().filter(|b| b["where"] == bar).count() <= 4);
    }
}

#[test]
fn keys_follow_git_on_each_platform_and_fall_back_to_dialogs() {
    let ui = &MANIFEST["contributes"];
    let bindings = items(ui, "keybindings");
    for item in bindings.iter().chain(items(ui, "buttons")) {
        assert_eq!(item["when"]["projectFiles"], json!([".svn"]));
    }
    for (system, cmd, alt) in [
        ("macos", "cmd", "cmd"),
        ("linux", "ctrl", "alt"),
        ("windows", "ctrl", "alt"),
    ] {
        for panels in [true, false] {
            let mut keys = BTreeMap::new();
            for b in bindings {
                let settings = &b["when"]["settings"];
                if items(b, "platforms").contains(&json!(system))
                    && settings["panelShortcuts"].as_bool().unwrap_or(panels) == panels
                {
                    assert_eq!(settings["gitKeys"], true);
                    assert!(keys.insert(field(b, "key"), field(b, "command")).is_none());
                }
            }
            let key = |k: String| keys.get(k.as_str()).copied().unwrap_or("");
            assert_eq!(
                key(format!("{alt}+0")),
                if panels {
                    "open-panel"
                } else {
                    "dialog:lizhian.svn.changes"
                }
            );
            assert_eq!(
                key(format!("{alt}+9")),
                if panels {
                    "log"
                } else {
                    "dialog:lizhian.svn.log"
                }
            );
            assert_eq!(
                key(format!("{cmd}+k")),
                if panels {
                    "focus-commit"
                } else {
                    "dialog:lizhian.svn.commit"
                }
            );
            assert_eq!(key(format!("{cmd}+shift+k")), "dialog:lizhian.svn.commit");
            assert_eq!(key(format!("{cmd}+t")), "update");
            assert_eq!(key(format!("{cmd}+alt+z")), "rollback");
            for k in ["d", "r"] {
                assert_eq!(key(format!("{cmd}+{k}")), "");
            }
        }
    }
}
