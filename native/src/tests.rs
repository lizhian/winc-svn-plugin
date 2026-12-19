//! Drive the same CPUI widgets as the desktop without needing a window server.
use super::*;
use cpui::{Context, Offscreen, accesskit::Role};
use serde_json::json;
use std::sync::mpsc::Receiver;

struct Driver {
    app: Desktop,
    ctx: Context,
    surface: Offscreen,
    requests: Receiver<Value>,
}

impl Driver {
    fn new(focus: &str) -> Self {
        let cfg = Config {
            focus: focus.into(),
            target: ".".into(),
            project: "demo".into(),
            strings: serde_json::from_str(include_str!(
                "../../plugins/winc-svn-plugin/locales/en-US.json"
            ))
            .unwrap(),
            ..Config::default()
        };
        let (bridge, requests) = Bridge::simulated();
        let (screen, w, h) = if cfg.is_log() {
            (Screen::History(History::new(&cfg)), 958., 670.)
        } else {
            (Screen::Stage(Stage::new(&cfg)), 574., 770.)
        };
        let mut me = Self {
            ctx: Context::new(options(&cfg, "SVN").themes.1),
            surface: Offscreen::new(w, h, 1.).unwrap(),
            app: Desktop {
                actions: Actions::new(bridge.send.clone()),
                cfg,
                bridge,
                screen,
                preview: None,
            },
            requests,
        };
        me.frame();
        assert_eq!(
            me.next()["op"],
            if me.app.cfg.is_log() {
                "log"
            } else {
                "refresh"
            }
        );
        me
    }

    #[track_caller]
    fn next(&mut self) -> Value {
        self.requests.try_recv().expect("missing request from CPUI")
    }
    fn frame(&mut self) {
        self.ctx.frame(&mut self.surface, &mut self.app);
    }
    fn reply(&mut self, data: Value) {
        let a = &mut self.app.actions;
        let op = a.busy.take().expect("no request pending");
        match &mut self.app.screen {
            Screen::Stage(s) => s.reply(&self.app.cfg, a, &op, data).unwrap(),
            Screen::History(h) => h.reply(data).unwrap(),
        }
        self.frame();
        self.frame();
    }
    fn key(&mut self, key: Key) {
        self.ctx.input.push_key(key);
        self.frame();
    }
    fn shortcut(&mut self, shortcut: Shortcut) {
        self.ctx.input.push_shortcut(shortcut);
        self.frame();
    }
    fn center(&self, role: Role, label: &str) -> (f32, f32) {
        let tree = self.ctx.accessibility();
        let bounds = tree
            .nodes
            .iter()
            .find(|(_, n)| n.role() == role && n.label() == Some(label))
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("missing {role:?} {label}"));
        (
            (bounds.x0 + bounds.x1) as f32 / 2.,
            (bounds.y0 + bounds.y1) as f32 / 2.,
        )
    }
    fn click(&mut self, role: Role, label: &str) {
        self.ctx.input.pointer = Some(self.center(role, label));
        self.frame();
        self.press();
    }
    fn press(&mut self) {
        self.ctx.input.down = true;
        self.ctx.input.pressed = true;
        self.frame();
        self.ctx.input.down = false;
        self.ctx.input.released = true;
        self.frame();
    }
}

#[test]
fn hover_buttons_stay_clickable_and_revert_can_be_cancelled() {
    let mut d = Driver::new("files");
    d.reply(snapshot(""));
    let (x, y) = d.center(Role::CheckBox, "a.txt");
    d.ctx.input.pointer = Some((x + 115., y));
    d.frame();
    d.frame();
    d.click(Role::Button, "Revert…");
    assert!(
        d.app
            .actions
            .prompt
            .as_ref()
            .is_some_and(|p| p.body.contains("a.txt"))
    );
    d.frame();
    d.click(Role::Button, "Cancel");
    assert!(d.app.actions.prompt.is_none());
    assert!(d.requests.try_recv().is_err());
}

#[test]
fn repeated_focus_preserves_message_and_keyboard_compare_uses_current_file() {
    let mut d = Driver::new("commit");
    d.reply(snapshot("winc-staged"));
    d.ctx.input.text = "unfinished".into();
    d.frame();
    let Screen::Stage(stage) = &mut d.app.screen else {
        unreachable!()
    };
    stage.focus(false);
    d.frame();
    assert_eq!(d.next()["op"], "refresh");
    d.reply(snapshot("winc-staged"));
    d.key(Key::Down);
    d.key(Key::Enter);
    assert_eq!(d.next(), json!({"op":"compare","path":"a.txt"}));
    d.shortcut(Shortcut::command('o'));
    assert_eq!(d.next(), json!({"op":"open","path":"a.txt"}));
    d.click(Role::Button, "Preview diff");
    assert_eq!(d.next()["op"], "preview");
    let Screen::Stage(stage) = &d.app.screen else {
        unreachable!()
    };
    assert_eq!(stage.message, "unfinished");
}

fn snapshot(group: &str) -> Value {
    json!({"location":"^/trunk · r10","groups":[{"title":"Changes","files":[
        {"row":["a.txt","M",group],"file":true,"folder":false,"checkable":true,"counts":[3,1]},
        {"row":["b.txt","M",""],"file":true,"folder":false,"checkable":true,"counts":null}
    ]}]})
}

#[test]
fn checkbox_keeps_latest_intent_while_svn_is_busy() {
    let mut d = Driver::new("files");
    d.reply(snapshot(""));
    d.click(Role::CheckBox, "a.txt");
    assert_eq!(
        d.next(),
        json!({"op":"set","rows":[["a.txt","M",""]],"checked":true})
    );
    d.click(Role::CheckBox, "a.txt");
    assert!(d.requests.try_recv().is_err());
    d.reply(snapshot("winc-staged"));
    assert_eq!(
        d.next(),
        json!({"op":"set","rows":[["a.txt","M","winc-staged"]],"checked":false})
    );
    d.reply(snapshot(""));
    assert!(d.app.close_requested(Window::MAIN));
}

#[test]
fn keyboard_group_selection_and_multiselect() {
    let mut d = Driver::new("files");
    d.reply(snapshot(""));
    d.key(Key::Left);
    assert!(
        !d.ctx
            .accessibility()
            .nodes
            .iter()
            .any(|(_, n)| n.label() == Some("a.txt"))
    );
    d.key(Key::Right);
    d.key(Key::Down);
    d.ctx.input.shift = true;
    d.key(Key::Down);
    d.ctx.input.shift = false;
    d.key(Key::Space);
    assert_eq!(
        d.next(),
        json!({"op":"set","rows":[["a.txt","M",""],["b.txt","M",""]],"checked":true})
    );
    assert!(!d.app.close_requested(Window::MAIN));
}

#[test]
fn commit_shortcut_requires_explicit_confirmation_and_preserves_draft() {
    let mut d = Driver::new("files");
    d.reply(snapshot("winc-staged"));
    d.shortcut(Shortcut::command('k'));
    d.frame();
    d.ctx.input.text = "提交说明".into();
    d.frame();
    d.shortcut(Shortcut::command(Key::Enter));
    assert_eq!(d.next(), json!({"op":"prepare","message":"提交说明"}));
    d.reply(json!([["a.txt", "M"]]));
    assert!(
        d.app
            .actions
            .prompt
            .as_ref()
            .unwrap()
            .body
            .contains("a.txt")
    );
    d.click(Role::Button, "Cancel");
    assert!(d.app.actions.prompt.is_none());
    assert!(d.requests.try_recv().is_err());
    assert!(!d.app.close_requested(Window::MAIN));
    d.frame();
    d.frame();
    d.click(Role::Button, "Cancel");
    d.frame();
    d.shortcut(Shortcut::command(Key::Enter));
    assert_eq!(d.next()["message"], "提交说明");
    d.reply(json!([["a.txt", "M"]]));
    d.click(Role::Button, "Commit");
    assert_eq!(d.next(), json!({"op":"commit"}));
}

#[test]
fn log_selection_diff_and_search() {
    let mut d = Driver::new("log");
    d.reply(json!({"entries":[
        {"revision":10,"author":"a","date":"2026-12-19","message":"最新","paths":[["M","/trunk/a","",""]]},
        {"revision":9,"author":"b","date":"2026-12-18","message":"前一条","paths":[["A","/trunk/b","",""]]}
    ],"more":true}));
    d.key(Key::Down);
    d.key(Key::Enter);
    assert_eq!(d.next(), json!({"op":"diff","revision":9,"index":null}));
    d.app.actions.busy = None;
    d.shortcut(Shortcut::command('f'));
    d.frame();
    d.ctx.input.text = "前一条".into();
    d.frame();
    d.key(Key::Enter);
    assert_eq!(d.next(), json!({"op":"log","query":"前一条","before":null}));
}

#[test]
fn diff_wraps_long_lines_at_the_minimum_window_width() {
    struct Preview(Diff, Config);
    impl App for Preview {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            self.0.draw(ui, &self.1);
        }
    }
    let config = Config {
        light: true,
        ..Config::default()
    };
    let mut ctx = Context::new(options(&config, "SVN").themes.0);
    let text = format!(
        "Index: a.txt\n@@ -1 +1 @@\n-old\n+{}\n",
        "added text ".repeat(16)
    );
    let mut app = Preview(Diff::new("SVN", text), config);
    let mut surface = Offscreen::new(420., 260., 1.).unwrap();
    ctx.frame(&mut surface, &mut app);
    ctx.frame(&mut surface, &mut app);
    let tree = ctx.accessibility();
    let height = |prefix: &str| {
        let b = tree
            .nodes
            .iter()
            .find(|(_, n)| {
                n.value()
                    .or(n.label())
                    .is_some_and(|s| s.starts_with(prefix))
            })
            .and_then(|(_, n)| n.bounds())
            .unwrap_or_else(|| panic!("missing {prefix}"));
        b.y1 - b.y0
    };
    assert!(height("+added") > height("-old") * 2.);
}

#[test]
fn missing_file_is_never_deleted_by_a_checkbox_alone() {
    let mut d = Driver::new("files");
    let mut data = snapshot("");
    data["groups"][0]["files"][0]["row"][1] = json!("!");
    d.reply(data);
    d.click(Role::CheckBox, "a.txt");
    d.frame();
    assert!(d.app.actions.prompt.as_ref().is_some_and(|p| p.danger));
    assert!(d.requests.try_recv().is_err());
    d.click(Role::Button, "Cancel");
    assert!(d.app.actions.prompt.is_none());
    assert!(d.requests.try_recv().is_err());
}
