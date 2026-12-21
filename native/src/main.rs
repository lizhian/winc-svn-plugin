#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

mod bridge;
mod history;
mod info;
mod staging;
mod svn;
#[cfg(test)]
mod tests;
mod tools;
mod view;

use bridge::{Bridge, Config, Reply};
use cpui::{App, AppControl, IconName, Key, Shortcut, Ui, Window};
use history::History;
use info::Info;
use serde_json::Value;
use staging::Stage;
use std::io::Write;
use std::sync::mpsc::Sender;
use view::{Diff, Prompt, options};

enum Screen {
    Stage(Stage),
    History(History),
    Info(Info),
}

/// UI events produce requests. The worker never accesses a CPUI widget.
struct Actions {
    sender: Sender<Value>,
    busy: Option<String>,
    offline: bool,
    prompt: Option<Prompt>,
    notice: String,
}

impl Actions {
    fn new(sender: Sender<Value>) -> Self {
        Self {
            sender,
            busy: None,
            offline: false,
            prompt: None,
            notice: String::new(),
        }
    }
    fn idle(&self) -> bool {
        self.busy.is_none() && !self.offline && self.prompt.is_none()
    }
    fn send(&mut self, request: Value) {
        if self.offline {
            return;
        }
        let op = request["op"].as_str().unwrap();
        if !matches!(op, "open" | "compare" | "merge" | "cancel") {
            debug_assert!(self.busy.is_none());
            self.busy = Some(op.to_owned());
        }
        if self.sender.send(request).is_err() {
            self.offline = true;
        }
    }
    fn error(&mut self, error: String) {
        self.prompt = Some(Prompt::info(error));
    }
    fn status<'a>(&'a self, c: &'a Config) -> &'a str {
        if self.offline {
            return c.t("ui.offline");
        }
        match self.busy.as_deref() {
            Some("commit") => c.t("panel.committing"),
            Some("log") => c.t("log.loading"),
            Some("info") => c.t("info.loading"),
            Some("diff" | "preview") => c.t("ui.loadingDiff"),
            Some("refresh") => c.t("panel.loading"),
            Some(_) => c.t("panel.saving"),
            None => &self.notice,
        }
    }
}

struct Desktop {
    cfg: Config,
    bridge: Bridge,
    actions: Actions,
    screen: Screen,
    preview: Option<Diff>,
}

fn preview_window() -> Window {
    Window::named("svn-diff")
}

impl Desktop {
    fn reply(&mut self, message: Reply, app: &mut AppControl<'_>) -> Result<(), serde_json::Error> {
        let (cfg, a) = (&self.cfg, &mut self.actions);
        let op = message.op.as_str();
        if op == "offline" {
            a.busy = None;
            a.offline = true;
            a.error(cfg.t("ui.offline").into());
            return Ok(());
        }
        if op == "focus" {
            app.focus_window(Window::MAIN);
            let edit = message.data == true;
            match &mut self.screen {
                Screen::Stage(s) => s.focus(edit),
                Screen::History(h) => h.focus(edit),
                Screen::Info(i) => i.focus(),
            }
            return Ok(());
        }
        let editor = matches!(op, "open" | "compare" | "merge");
        if !editor {
            a.busy = None;
        }
        if let Some(error) = message.error {
            if !editor {
                match &mut self.screen {
                    Screen::Stage(s) => s.failed(op),
                    Screen::History(h) => h.failed = true,
                    Screen::Info(i) => {
                        i.failed(error);
                        return Ok(());
                    }
                }
            }
            a.error(error);
        } else if matches!(op, "preview" | "diff") {
            let title = match &self.screen {
                Screen::History(h) => h.diff_title.clone(),
                _ => cfg.t("action.preview").to_owned(),
            };
            let content: String = serde_json::from_value(message.data)?;
            self.preview = Some(Diff::new(&title, content));
            app.open_window(
                preview_window(),
                options(cfg, &title).size(900, 640).min_size(420, 260),
            );
            app.focus_window(preview_window());
        } else if !editor {
            match &mut self.screen {
                Screen::Stage(s) => s.reply(cfg, a, op, message.data)?,
                Screen::History(h) => h.reply(message.data)?,
                Screen::Info(i) => i.reply(message.data)?,
            }
        }
        Ok(())
    }
}

impl App for Desktop {
    fn update(&mut self, app: &mut AppControl<'_>) {
        if !app.windows().contains(&Window::MAIN) {
            app.quit();
            return;
        }
        self.bridge.listen(app.waker());
        while let Ok(message) = self.bridge.events.try_recv() {
            if let Err(error) = self.reply(message, app) {
                self.actions.error(error.to_string());
            }
        }
    }

    fn close_requested(&mut self, win: Window) -> bool {
        if win != Window::MAIN {
            return true;
        }
        if let Screen::Stage(stage) = &self.screen {
            if stage.writing(&self.actions) {
                return false;
            }
            if !stage.message.trim().is_empty() {
                self.actions.prompt = Some(Prompt::discard(&self.cfg));
                return false;
            }
        }
        true
    }

    fn ui(&mut self, ui: &mut Ui<'_>) {
        if ui.window() == preview_window() {
            if let Some(diff) = &self.preview {
                diff.draw(ui, &self.cfg);
            }
            if ui.key_pressed(Key::Escape) || ui.shortcut_pressed(Shortcut::command('w')) {
                ui.close_window();
            }
            return;
        }
        let cfg = &self.cfg;
        let a = &mut self.actions;
        if ui.shortcut_pressed(Shortcut::command('w')) {
            ui.request_close();
        }
        match &mut self.screen {
            Screen::Stage(s) => s.ui(ui, cfg, a),
            Screen::History(h) => h.ui(ui, cfg, a),
            Screen::Info(i) => i.ui(ui, cfg, a),
        }
        if let Some(prompt) = &a.prompt
            && let Some(answer) = prompt.draw(ui, cfg, a.busy.is_some() || a.offline)
        {
            let prompt = a.prompt.take().unwrap();
            if answer {
                match prompt.confirm {
                    view::Confirm::Discard => ui.quit(),
                    view::Confirm::Request(request) => a.send(request),
                    view::Confirm::Info => {}
                }
            }
        }
    }
}

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let args: Vec<_> = args.iter().map(String::as_str).collect();
    if let Err(error) = run(&args) {
        if args.first() == Some(&"--window") {
            // The launcher reads startup failures on the private ready pipe.
            let _ = writeln!(std::io::stdout(), "error {error}");
        } else {
            eprintln!("{error}");
        }
        std::process::exit(1);
    }
}

fn run(args: &[&str]) -> anyhow::Result<()> {
    let root = std::env::current_dir()?;
    let svn = svn::Svn::new(root.clone());
    let (panel, standalone) = match args {
        ["--window", "svn", "panel", rest @ ..] => (rest, true),
        ["svn", "panel", rest @ ..] => (rest, false),
        ["svn", rest @ ..] => {
            std::io::stdout().write_all(&svn::dispatch(&svn, rest)?)?;
            return Ok(());
        }
        ["--version"] => {
            println!("winc-svn-ui {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        _ => anyhow::bail!("Invalid Winc SVN command"),
    };
    let Some((cfg, bridge)) = Bridge::start(svn, &root, panel, standalone)? else {
        return Ok(());
    };
    let actions = Actions::new(bridge.send.clone());
    let (screen, options) = if cfg.focus == "info" {
        let title = format!("{} · {}", cfg.t("info.title"), cfg.project);
        (
            Screen::Info(Info::new()),
            options(&cfg, &title).size(760, 508).min_size(470, 270),
        )
    } else if cfg.is_log() {
        let label = if cfg.target == "." {
            &cfg.project
        } else {
            &cfg.target
        };
        let title = format!("{} · {label}", cfg.t("button.log"));
        (
            Screen::History(History::new(&cfg)),
            options(&cfg, &title).size(958, 670).min_size(660, 420),
        )
    } else {
        let title = format!("SVN · {}", cfg.project);
        (
            Screen::Stage(Stage::new(&cfg)),
            options(&cfg, &title).size(574, 770).min_size(410, 360),
        )
    };
    cpui::run(
        options,
        Desktop {
            cfg,
            bridge,
            actions,
            screen,
            preview: None,
        },
    )
    .map_err(|e| anyhow::anyhow!(e.to_string()))?;
    Ok(())
}

fn icon(ui: &mut Ui<'_>, name: IconName, label: &str) -> cpui::Response {
    ui.button(label)
        .small()
        .ghost()
        .icon(name)
        .icon_only()
        .tooltip(label)
        .response()
}

fn refresh_key(ui: &Ui<'_>) -> bool {
    ui.key_pressed(Key::F5) || ui.shortcut_pressed(Shortcut::command('r'))
}

fn nav_key(key: char) -> Shortcut {
    if cfg!(target_os = "macos") {
        Shortcut::command(key)
    } else {
        Shortcut::new(key).alt()
    }
}
