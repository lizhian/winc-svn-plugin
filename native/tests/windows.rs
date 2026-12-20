//! Run with --ignored after building the plugin ZIP on a graphical desktop.
mod support;
use serde_json::{Value, json};
use std::env;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};
use support::{FILE, Repo};
use zip::ZipArchive;

struct Window(Child);

impl Drop for Window {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct Installed {
    repo: Repo,
    plugin: PathBuf,
    manifest: Value,
    tools: std::ffi::OsString,
}

impl Installed {
    fn new(registry: bool) -> Self {
        let repo = Repo::new();
        let dist = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("dist");
        let prefix = format!(
            "winc-svn-plugin-{}-{}-",
            env!("CARGO_PKG_VERSION"),
            env::consts::OS
        );
        let package = dist
            .read_dir()
            .unwrap()
            .map(|p| p.unwrap().path())
            .filter(|p| {
                let name = p.file_name().unwrap().to_str().unwrap();
                name.starts_with(&prefix) && name.ends_with(".zip")
            })
            .max_by_key(|p| p.metadata().unwrap().modified().unwrap())
            .expect("build a package first");
        let mut archive = ZipArchive::new(File::open(package).unwrap()).unwrap();
        let plugin = repo.base.join("installed plugin");
        archive.extract(&plugin).unwrap();
        let mut dirs = vec![repo.bin.clone()];
        if registry {
            dirs.push(plugin.join("bin"));
        }
        let tools = env::join_paths(dirs).unwrap();
        let bundled: Value =
            serde_json::from_slice(&fs::read(plugin.join("plugin.json")).unwrap()).unwrap();
        let source: Value =
            serde_json::from_str(include_str!("../../plugins/winc-svn-plugin/plugin.json"))
                .unwrap();
        let native = format!("${{plugin:dir}}/bin/winc-svn-ui{}", env::consts::EXE_SUFFIX);
        assert_eq!(
            bundled["permissions"],
            json!([{"kind":"process","command":native,"args":["svn"]},{"kind":"process","command":"svn"}])
        );
        assert_eq!(bundled["requires"], json!([source["requires"][0]]));
        assert_eq!(bundled["platforms"], json!([env::consts::OS]));
        let mut ui = source["contributes"].clone();
        for cmd in ui["commands"].as_array_mut().unwrap() {
            if cmd["command"] == "winc-svn-ui" {
                cmd["command"] = json!(native);
            }
        }
        for input in ui["inputs"].as_array_mut().unwrap() {
            if let Some(d) = input.get_mut("discover") {
                d["command"]["command"] = json!(native);
            }
        }
        ui["keybindings"].as_array_mut().unwrap().retain_mut(|b| {
            let keep = b["platforms"]
                .as_array()
                .unwrap()
                .contains(&json!(env::consts::OS));
            b.as_object_mut().unwrap().remove("platforms");
            keep
        });
        assert_eq!(ui, bundled["contributes"]);
        assert!(
            fs::read_to_string(plugin.join("LICENSE"))
                .unwrap()
                .contains("cpui 0.4.0")
        );
        let (plugin, manifest) = if registry {
            (
                Path::new(env!("CARGO_MANIFEST_DIR")).join("../plugins/winc-svn-plugin"),
                source,
            )
        } else {
            (plugin, bundled)
        };
        Self {
            repo,
            plugin,
            manifest,
            tools,
        }
    }

    fn command(&self, id: &str, temp: &Path, standalone: bool) -> Command {
        let spec = self.manifest["contributes"]["commands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == id)
            .unwrap();
        let expand = |arg: &Value| {
            arg.as_str()
                .unwrap()
                .replace("${plugin:dir}", self.plugin.to_str().unwrap())
                .replace("${file:path}", self.repo.wc.join(FILE).to_str().unwrap())
        };
        let mut cmd = Command::new(expand(&spec["command"]));
        if standalone {
            cmd.arg("--window");
        }
        cmd.current_dir(&self.repo.wc)
            .args(spec["args"].as_array().unwrap().iter().map(expand))
            .env("SVN_PLUGIN_LANGUAGE", "zh-CN")
            .env("SVN_PANEL_THEME", "dark")
            .env("PATH", &self.tools)
            .env("TMPDIR", temp)
            .env("TMP", temp)
            .env("TEMP", temp)
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        cmd
    }

    fn check(&self, id: &str, second: &str) {
        let tmp = self.repo.base.join(id);
        fs::create_dir(&tmp).unwrap();
        // Own the long-lived process so the test can close it. Both repeated
        // clicks and focus shortcuts must go through the real Winc launcher.
        let mut main = Window(self.command(id, &tmp, true).spawn().unwrap());
        let deadline = Instant::now() + Duration::from_secs(20);
        while !lock_exists(&tmp) {
            assert!(
                main.0.try_wait().unwrap().is_none(),
                "window failed to start: {id}"
            );
            assert!(Instant::now() < deadline, "window timed out: {id}");
            thread::sleep(Duration::from_millis(80));
        }
        for action in [id, second] {
            let mut focus = Window(self.command(action, &tmp, false).spawn().unwrap());
            loop {
                if let Some(status) = focus.0.try_wait().unwrap() {
                    assert!(status.success(), "failed to focus {action}");
                    break;
                }
                assert!(
                    Instant::now() < deadline,
                    "launcher did not return for {action}"
                );
                thread::sleep(Duration::from_millis(80));
            }
        }
        thread::sleep(Duration::from_millis(750));
        assert!(
            main.0.try_wait().unwrap().is_none(),
            "window exited early: {id}"
        );
        let mut output = main.0.stdout.take().unwrap();
        drop(main);
        let mut ready = String::new();
        output.read_to_string(&mut ready).unwrap();
        assert_eq!(ready.trim(), "ready", "{id} did not signal startup");
    }
}

fn lock_exists(tmp: &Path) -> bool {
    tmp.read_dir().unwrap().flatten().any(|entry| {
        entry
            .file_name()
            .to_string_lossy()
            .starts_with("winc-svn-panel-")
            && entry
                .path()
                .read_dir()
                .unwrap()
                .flatten()
                .any(|file| file.path().extension().is_some_and(|ext| ext == "lock"))
    })
}

#[test]
#[ignore = "requires a packaged plugin and a display"]
fn packaged_windows() {
    let plugin = Installed::new(false);
    plugin.repo.write(FILE, "modified\n");
    plugin.repo.write("untracked.txt", "untracked\n");
    plugin.check("open-panel", "focus-commit");
    plugin.check("focus-commit", "open-panel");
    plugin.check("log", "log-search");
    plugin.check("log-search", "log");
    plugin.check("history", "history");
    plugin.check("info", "info");
}

#[test]
#[ignore = "requires a packaged plugin and a display"]
fn registry_with_helper_on_path() {
    let plugin = Installed::new(true);
    plugin.check("info", "info");
}
