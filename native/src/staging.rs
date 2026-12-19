use crate::bridge;
use crate::view::{Confirm, Prompt, file_icon, ink};
use crate::{Actions, Config, icon, nav_key, refresh_key};
use cpui::{IconName as I, Key, Shortcut, Ui};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::time::{Duration, Instant};

const STAGED: &str = "winc-staged";
type Row = (String, String, String);

#[derive(Deserialize)]
struct File {
    row: Row,
    file: bool,
    folder: bool,
    checkable: bool,
    counts: Option<(usize, usize)>,
}

impl File {
    fn name(&self) -> &str {
        &self.row.0
    }
    fn code(&self) -> &str {
        &self.row.1
    }
    fn checked(&self) -> bool {
        self.row.2 == STAGED
    }
    fn tracked(&self) -> bool {
        matches!(self.code(), "M" | "A" | "R" | "D")
    }
}

#[derive(Deserialize)]
struct Group {
    title: String,
    files: Vec<File>,
}

#[derive(Default, Deserialize)]
struct Snapshot {
    location: String,
    groups: Vec<Group>,
}

#[derive(Clone, Copy, PartialEq)]
struct Line(usize, Option<usize>);

enum Act {
    Toggle(Line, Option<bool>),
    Select(Line, bool, bool, bool),
    Collapse(usize),
    File(Line, &'static str),
}

pub struct Stage {
    data: Snapshot,
    ready: bool,
    collapsed: HashSet<String>,
    lines: Vec<Line>,
    selected: HashSet<String>,
    cursor: usize,
    anchor: usize,
    hover: Option<usize>,
    pub message: String,
    focus: Option<bool>,
    edit: bool,
    last_focus: bool,
    last_scan: Option<Instant>,
    refresh: bool,
    preview: Option<(Instant, String)>,
    pending: BTreeMap<String, (Row, bool)>,
    in_flight: Vec<(String, bool)>,
    waiting: Option<&'static str>,
}

impl Stage {
    pub fn new(cfg: &Config) -> Self {
        Self {
            data: Snapshot::default(),
            ready: false,
            collapsed: HashSet::new(),
            lines: Vec::new(),
            selected: HashSet::new(),
            cursor: 0,
            anchor: 0,
            hover: None,
            message: String::new(),
            focus: Some(cfg.focus == "commit"),
            edit: false,
            last_focus: false,
            last_scan: None,
            refresh: true,
            preview: None,
            pending: BTreeMap::new(),
            in_flight: Vec::new(),
            waiting: None,
        }
    }

    fn files(&self) -> impl Iterator<Item = &File> {
        self.data.groups.iter().flat_map(|g| &g.files)
    }
    fn file(&self, line: Line) -> Option<&File> {
        line.1.map(|i| &self.data.groups[line.0].files[i])
    }
    pub fn focus(&mut self, message: bool) {
        self.focus = Some(message);
        self.refresh = true;
    }
    fn checked(&self, file: &File) -> bool {
        self.pending
            .get(file.name())
            .map(|x| x.1)
            .unwrap_or_else(|| file.checked())
    }
    pub fn writing(&self, a: &Actions) -> bool {
        !self.pending.is_empty()
            || matches!(
                a.busy.as_deref(),
                Some("set" | "folder" | "revert" | "commit")
            )
    }

    fn rebuild(&mut self, cursor: Option<&str>) {
        self.lines.clear();
        for (g, group) in self.data.groups.iter().enumerate() {
            self.lines.push(Line(g, None));
            if !self.collapsed.contains(&group.title) {
                self.lines
                    .extend((0..group.files.len()).map(|i| Line(g, Some(i))));
            }
        }
        if let Some(path) = cursor
            && let Some(i) = self
                .lines
                .iter()
                .position(|l| self.file(*l).is_some_and(|f| f.name() == path))
        {
            self.cursor = i;
        }
        self.cursor = self.cursor.min(self.lines.len().saturating_sub(1));
        self.anchor = self.cursor;
        self.hover = None;
        let groups = &self.data.groups;
        self.selected.retain(|p| {
            groups.iter().any(|g| {
                !self.collapsed.contains(&g.title) && g.files.iter().any(|f| f.name() == p)
            })
        });
    }

    pub fn failed(&mut self, op: &str) {
        self.pending.clear();
        self.in_flight.clear();
        self.waiting = None;
        self.refresh = op != "refresh";
        if !self.refresh {
            self.ready = false;
        }
    }

    pub fn reply(
        &mut self,
        c: &Config,
        a: &mut Actions,
        op: &str,
        data: Value,
    ) -> Result<(), serde_json::Error> {
        match op {
            "prepare" => {
                let approved: Vec<(String, String)> = serde_json::from_value(data)?;
                let mut body = c.count("panel.confirm", approved.len());
                body.push_str(&format!("\n\n{}\n", self.message));
                for (name, code) in approved {
                    body.push_str(&format!("\n{code}   {name}"));
                }
                a.prompt = Some(Prompt {
                    title: c.t("dialog.commit").into(),
                    body,
                    button: c.t("action.commit").into(),
                    danger: false,
                    confirm: Confirm::Request(json!({"op":"commit"})),
                });
            }
            "commit" => {
                self.message.clear();
                self.refresh = true;
                a.prompt = Some(Prompt::info(serde_json::from_value(data)?));
            }
            _ => {
                let path = self
                    .lines
                    .get(self.cursor)
                    .and_then(|l| self.file(*l))
                    .map(|f| f.name().to_owned());
                self.data = serde_json::from_value(data)?;
                self.ready = true;
                self.last_scan = Some(Instant::now());
                for (name, sent) in self.in_flight.drain(..) {
                    let Some((original, wanted)) = self.pending.remove(&name) else {
                        continue;
                    };
                    let latest = self
                        .data
                        .groups
                        .iter()
                        .flat_map(|g| &g.files)
                        .find(|r| r.name() == name);
                    if let Some(f) = latest
                        && wanted != f.checked()
                    {
                        if wanted != sent && (!wanted || original.1 == f.row.1) {
                            self.pending.insert(name, (f.row.clone(), wanted));
                        } else {
                            a.error(c.t("panel.stale").to_owned());
                        }
                    }
                }
                self.rebuild(path.as_deref());
            }
        }
        Ok(())
    }

    fn dispatch(&mut self, ui: &mut Ui<'_>, a: &mut Actions) {
        if !a.idle() {
            return;
        }
        if let Some((_, on)) = self.pending.values().next() {
            let on = *on;
            let batch: Vec<_> = self
                .pending
                .values()
                .filter(|(_, v)| *v == on)
                .map(|(r, _)| r)
                .collect();
            self.in_flight = batch.iter().map(|row| (row.0.clone(), on)).collect();
            a.send(json!({"op":"set", "rows":batch, "checked":on}));
        } else if let Some(op) = self.waiting.take() {
            a.send(json!({"op":op, "message":self.message}));
        } else {
            let due = self
                .last_scan
                .map(|x| Duration::from_secs(6).saturating_sub(x.elapsed()));
            if self.refresh || (self.last_focus && due == Some(Duration::ZERO)) {
                a.send(json!({"op":"refresh", "force":self.refresh}));
                self.refresh = false;
            } else if self.last_focus
                && let Some(delay) = due
            {
                ui.request_repaint_after(delay);
            }
        }
    }

    fn toggle(&mut self, rows: Vec<Row>, on: Option<bool>, c: &Config, a: &mut Actions) {
        if a.prompt.is_some()
            || a.offline
            || matches!(
                a.busy.as_deref(),
                Some("prepare" | "commit" | "revert" | "folder")
            )
        {
            return;
        }
        let checked = |r: &Row| self.pending.get(&r.0).map(|v| v.1).unwrap_or(r.2 == STAGED);
        let on = on.unwrap_or_else(|| !rows.iter().all(checked));
        let rows: Vec<_> = rows.into_iter().filter(|r| checked(r) != on).collect();
        if rows.is_empty() {
            return;
        }
        let missing = on && rows.iter().any(|r| r.1 == "!");
        let new = on && rows.iter().filter(|r| r.1 == "?").count() > 1;
        if missing || new {
            if self.writing(a) {
                return;
            }
            let mut body = String::new();
            if missing {
                body.push_str(c.t("panel.delete"));
                body.push('\n');
            }
            if new {
                body.push_str(c.t("panel.add"));
                body.push('\n');
            }
            for (name, code, _) in &rows {
                body.push_str(&format!("\n{code}   {name}"));
            }
            a.prompt = Some(Prompt {
                title: c.t("dialog.changes").into(),
                body,
                button: c.t("action.stage-selected").into(),
                danger: missing,
                confirm: Confirm::Request(json!({"op":"set", "rows":rows, "checked":true})),
            });
            return;
        }
        for row in rows {
            let name = row.0.clone();
            if (row.2 == STAGED) == on && !self.in_flight.iter().any(|(p, _)| p == &name) {
                self.pending.remove(&name);
            } else {
                self.pending.insert(name, (row, on));
            }
        }
    }

    fn handle(&mut self, action: Act, c: &Config, a: &mut Actions) {
        self.preview = None;
        match action {
            Act::Collapse(g) => {
                let title = &self.data.groups[g].title;
                if !self.collapsed.remove(title) {
                    self.collapsed.insert(title.clone());
                }
                self.rebuild(None);
            }
            Act::Toggle(line, on) => {
                let rows = if let Some(file) = self.file(line) {
                    if self.selected.contains(file.name()) && self.selected.len() > 1 {
                        self.files()
                            .filter(|f| f.checkable && self.selected.contains(f.name()))
                            .map(|f| f.row.clone())
                            .collect()
                    } else if file.checkable {
                        vec![file.row.clone()]
                    } else {
                        Vec::new()
                    }
                } else {
                    self.data.groups[line.0]
                        .files
                        .iter()
                        .filter(|f| f.checkable)
                        .map(|f| f.row.clone())
                        .collect()
                };
                self.toggle(rows, on, c, a);
            }
            Act::Select(line, shift, extra, double) => {
                let row = self.file(line).unwrap();
                let name = row.name().to_owned();
                let folder = row.folder && row.code() == "?";
                let file = row.file;
                if shift {
                    let range = self.cursor.min(self.anchor)..=self.cursor.max(self.anchor);
                    self.selected = self.lines[range]
                        .iter()
                        .filter_map(|l| self.file(*l))
                        .map(|f| f.name().to_owned())
                        .collect();
                } else {
                    self.anchor = self.cursor;
                    if !extra {
                        self.selected.clear();
                    }
                    if !self.selected.remove(&name) {
                        self.selected.insert(name.clone());
                    }
                    if !extra && folder {
                        self.handle(Act::File(line, "folder"), c, a);
                    } else if !extra && file {
                        if double {
                            a.send(json!({"op":"open","path":name}));
                        } else {
                            self.preview = Some((Instant::now(), name));
                        }
                    }
                }
            }
            Act::File(line, op) => {
                let f = self.file(line).unwrap();
                match op {
                    "folder" | "revert" if !self.writing(a) => {
                        let folder = op == "folder";
                        let label = if folder {
                            c.t("panel.folder")
                        } else {
                            c.t("action.revert-selected")
                        };
                        let warning = if folder {
                            c.t("panel.folderConfirm")
                        } else {
                            c.t("confirm.revert-selected")
                        };
                        a.prompt = Some(Prompt {
                            title: label.into(),
                            body: format!("{warning}\n\n{}", f.name()),
                            button: label.into(),
                            danger: !folder,
                            confirm: Confirm::Request(json!({"op":op,"row":f.row})),
                        });
                    }
                    "history" => {
                        if let Err(e) = bridge::history(Some(f.name())) {
                            a.error(e.to_string());
                        }
                    }
                    "open" | "compare" | "merge" if f.file => {
                        a.send(json!({"op":op,"path": f.name()}))
                    }
                    _ => {}
                }
            }
        }
    }

    fn header(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let t = ui.theme();
        let mut log = ui.shortcut_pressed(nav_key('9'));
        let mut fold = false;
        let mut all = None;
        ui.row().w_fill().h(36).gap(8).children(|ui| {
            ui.row()
                .w(28)
                .h(28)
                .center()
                .rounded(8)
                .bg(t.accent)
                .children(|ui| {
                    ui.text(c.project.chars().take(2).collect::<String>().to_uppercase())
                        .text_sm()
                        .font_medium()
                        .text_color(t.accent_foreground);
                });
            ui.text(&c.project)
                .font_medium()
                .text_size(16)
                .w_fill()
                .truncate()
                .tooltip(&c.project);
            log |= icon(ui, I::History, c.t("button.log")).clicked();
            if icon(ui, I::Refresh, c.t("panel.refresh")).clicked() {
                self.refresh = true;
            }
            let (symbol, label) = if self.collapsed.is_empty() {
                (I::CollapseAll, c.t("panel.collapse"))
            } else {
                (I::ExpandAll, c.t("panel.expand"))
            };
            fold = icon(ui, symbol, label).clicked();
            let menu = icon(ui, I::More, c.t("ui.more"));
            ui.dropdown_menu(&menu).children(|ui| {
                if ui.menu_item(c.t("cmd.stage-all")).icon(I::Plus).clicked() {
                    all = Some(true);
                }
                if ui
                    .menu_item(c.t("cmd.unstage-all"))
                    .icon(I::Minus)
                    .clicked()
                {
                    all = Some(false);
                }
                ui.menu_separator();
                if ui.menu_item(c.t("button.log")).icon(I::History).clicked() {
                    log = true;
                }
                if ui
                    .menu_item(c.t("panel.refresh"))
                    .icon(I::Refresh)
                    .clicked()
                {
                    self.refresh = true;
                }
            });
        });
        ui.row().w_fill().h(30).px(5).gap(10).children(|ui| {
            ui.icon(I::GitBranch)
                .size(16)
                .text_color(t.muted_foreground);
            ui.text(&self.data.location)
                .w_fill()
                .truncate()
                .tooltip(&self.data.location);
            ui.text("SVN").muted().text_sm().font_medium();
        });
        if fold {
            if self.collapsed.is_empty() {
                self.collapsed
                    .extend(self.data.groups.iter().map(|g| g.title.clone()));
            } else {
                self.collapsed.clear();
            }
            self.rebuild(None);
        }
        if let Some(on) = all {
            let rows = self
                .files()
                .filter(|f| {
                    f.checkable
                        && if on {
                            f.tracked() && f.row.2.is_empty()
                        } else {
                            self.checked(f)
                        }
                })
                .map(|f| f.row.clone())
                .collect();
            self.toggle(rows, Some(on), c, a);
        }
        if log && let Err(e) = bridge::history(None) {
            a.error(e.to_string());
        }
    }

    fn keys(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) -> bool {
        if a.prompt.is_some() {
            return false;
        }
        if refresh_key(ui) {
            self.refresh = true;
        }
        if ui.shortcut_pressed(Shortcut::command('k')) {
            self.focus = Some(true);
        }
        if ui.shortcut_pressed(nav_key('0')) || (self.edit && ui.key_pressed(Key::Escape)) {
            self.focus = Some(false);
        }
        if self.focus == Some(false) {
            ui.clear_focus();
            self.edit = false;
            self.focus = None;
        }
        if self.edit || self.lines.is_empty() {
            return false;
        }
        let line = self.lines[self.cursor];
        if ui.shortcut_pressed(Shortcut::command('a')) || ui.key_pressed(Key::SelectAll) {
            self.selected = self
                .lines
                .iter()
                .filter_map(|l| self.file(*l))
                .map(|f| f.name().to_owned())
                .collect();
        }
        if ui.key_pressed(Key::Space) {
            self.handle(Act::Toggle(line, None), c, a);
        }
        let enter = ui.key_pressed(Key::Enter);
        if let Some(f) = self.file(line) {
            if enter || ui.shortcut_pressed(Shortcut::command('o')) {
                let op = if f.folder && f.code() == "?" {
                    "folder"
                } else if enter {
                    "compare"
                } else {
                    "open"
                };
                self.handle(Act::File(line, op), c, a);
            }
        } else {
            let collapsed = self.collapsed.contains(&self.data.groups[line.0].title);
            if enter
                || (ui.key_pressed(Key::Left) && !collapsed)
                || (ui.key_pressed(Key::Right) && collapsed)
            {
                self.handle(Act::Collapse(line.0), c, a);
            }
        }
        let last = self.lines.len() - 1;
        let to = if ui.key_pressed(Key::Up) {
            self.cursor.saturating_sub(1)
        } else if ui.key_pressed(Key::Down) {
            (self.cursor + 1).min(last)
        } else if ui.key_pressed(Key::Home) {
            0
        } else if ui.key_pressed(Key::End) {
            last
        } else if ui.key_pressed(Key::PageUp) {
            self.cursor.saturating_sub(10)
        } else if ui.key_pressed(Key::PageDown) {
            (self.cursor + 10).min(last)
        } else {
            return false;
        };
        self.cursor = to;
        if !ui.input().shift {
            self.anchor = to;
        }
        let range = self.cursor.min(self.anchor)..=self.cursor.max(self.anchor);
        self.selected = self.lines[range]
            .iter()
            .filter_map(|l| self.file(*l))
            .map(|f| f.name().to_owned())
            .collect();
        true
    }

    fn list(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions, jump: bool) {
        if self.lines.is_empty() {
            ui.column().fill().gap(12).center().children(|ui| {
                let muted = ui.theme().muted_foreground;
                ui.icon(if self.ready {
                    I::ClipboardCheck
                } else {
                    I::List
                })
                .size(30)
                .text_color(muted);
                ui.text(if self.ready {
                    c.t("panel.clean")
                } else if a.busy.is_some() {
                    c.t("panel.loading")
                } else {
                    c.t("panel.failed")
                })
                .muted();
            });
            return;
        }
        let mut event = None;
        let mut hover = None;
        let t = ui.theme();
        let list = ui
            .list(self.lines.len())
            .fill()
            .row_height(29)
            .scrollbar_gutter()
            .row_key(|i| {
                let line = self.lines[i];
                (
                    line.1.is_some(),
                    self.file(line)
                        .map(|f| f.name())
                        .unwrap_or(&self.data.groups[line.0].title),
                )
            })
            .show(|ui, i| {
                let line = self.lines[i];
                let group = &self.data.groups[line.0];
                let file = self.file(line);
                let highlighted = file.is_some_and(|f| self.selected.contains(f.name()));
                let hot = self.hover == Some(i);
                let bg = if highlighted {
                    t.background.mix(t.accent, 0.23)
                } else if hot {
                    t.muted
                } else {
                    t.background
                };
                let frame = ui.row().fill().rounded(5).px(4).gap(6).bg(bg);
                let frame = if self.cursor == i && !self.edit && !highlighted {
                    frame.border(1, t.border)
                } else {
                    frame
                };
                let (_, area) = frame.children_with_response(|ui| {
                    if let Some(f) = file {
                        ui.row().w(12).children(|_| {});
                        let mut on = self.checked(f);
                        if ui
                            .checkbox(&mut on, "")
                            .tab_stop(false)
                            .aria_label(f.name())
                            .disabled(!f.checkable || !self.ready)
                            .changed()
                        {
                            event = Some((i, Act::Toggle(line, None)));
                        }
                        let path = Path::new(f.name());
                        let label = path.file_name().unwrap_or_default().to_string_lossy();
                        let dir = path.parent().unwrap_or(Path::new("")).to_string_lossy();
                        let glyph = file_icon(f.name(), f.folder);
                        ui.icon(glyph).size(16).text_color(match glyph {
                            I::FileJson | I::Folder | I::FileConfig => t.warning,
                            I::FileData | I::FileShell => t.success,
                            I::File => t.muted_foreground,
                            _ => t.accent,
                        });
                        ui.row().w_fill().gap(7).children(|ui| {
                            ui.text(if label.is_empty() { f.name() } else { &label })
                                .truncate()
                                .tooltip(f.name());
                            if !dir.is_empty() {
                                ui.text(&dir).muted().text_sm().truncate();
                            }
                        });
                        if hot && f.file {
                            if !matches!(f.code(), "D" | "!" | "?" | "~" | " ")
                                && icon(ui, I::Undo, c.t("action.revert-selected")).clicked()
                            {
                                event = Some((i, Act::File(line, "revert")));
                            }
                            if !matches!(f.code(), "!" | "D")
                                && icon(ui, I::ArrowUpRight, c.t("action.open-selected")).clicked()
                            {
                                event = Some((i, Act::File(line, "open")));
                            }
                            if f.checkable
                                && icon(
                                    ui,
                                    if on { I::Minus } else { I::Plus },
                                    if on {
                                        c.t("action.unstage-selected")
                                    } else {
                                        c.t("action.stage-selected")
                                    },
                                )
                                .clicked()
                            {
                                event = Some((i, Act::Toggle(line, None)));
                            }
                        } else if let Some(n) = f.counts {
                            stats(ui, n);
                        }
                        ui.text(f.code())
                            .text_color(ink(t, f.code()))
                            .font_medium()
                            .w(15);
                    } else {
                        let folded = self.collapsed.contains(&group.title);
                        ui.icon(if folded {
                            I::ChevronRight
                        } else {
                            I::ChevronDown
                        })
                        .size(12)
                        .text_color(t.muted_foreground);
                        let (mut total, mut count, mut lines) = (0, 0, (0, 0));
                        for file in &group.files {
                            if file.checkable {
                                total += 1;
                                count += usize::from(self.checked(file));
                            }
                            if let Some((added, removed)) = file.counts {
                                lines.0 += added;
                                lines.1 += removed;
                            }
                        }
                        let mut all = total > 0 && total == count;
                        if ui
                            .checkbox(&mut all, "")
                            .aria_label(&group.title)
                            .tab_stop(false)
                            .indeterminate(count > 0 && count < total)
                            .disabled(total == 0 || !self.ready)
                            .changed()
                        {
                            event = Some((i, Act::Toggle(line, Some(all))));
                        }
                        ui.text(&group.title)
                            .muted()
                            .font_medium()
                            .w_fill()
                            .truncate();
                        stats(ui, lines);
                        ui.text(group.files.len()).tabular_nums(true).muted();
                    }
                });
                if area.hovered() {
                    hover = Some(i);
                }
                if area.clicked() && event.is_none() {
                    let act = if file.is_none() {
                        Act::Collapse(line.0)
                    } else {
                        Act::Select(
                            line,
                            ui.input().shift,
                            ui.input().command,
                            area.double_clicked(),
                        )
                    };
                    event = Some((i, act));
                }
                ui.context_menu(&area).children(|ui| {
                    if file.is_none_or(|f| f.checkable) {
                        for (label, on) in [
                            (c.t("action.stage-selected"), true),
                            (c.t("action.unstage-selected"), false),
                        ] {
                            if ui
                                .menu_item(label)
                                .icon(if on { I::Plus } else { I::Minus })
                                .clicked()
                            {
                                event = Some((i, Act::Toggle(line, Some(on))));
                            }
                        }
                    }
                    if let Some(f) = file {
                        let mut item = |label: &str, icon, op| {
                            if ui.menu_item(label).icon(icon).clicked() {
                                event = Some((i, Act::File(line, op)));
                            }
                        };
                        if f.file {
                            item(c.t("action.diff-selected"), I::FileDiff, "compare");
                            if !matches!(f.code(), "!" | "D") {
                                item(c.t("action.open-selected"), I::FileOpen, "open");
                            }
                            if !matches!(f.code(), "?" | "A") {
                                item(c.t("cmd.history"), I::History, "history");
                            }
                            if f.code() == "C" {
                                item(c.t("cmd.merge"), I::GitMerge, "merge");
                            }
                            if !matches!(f.code(), "?" | "~" | " ") {
                                item(c.t("action.revert-selected"), I::Undo, "revert");
                            }
                        } else if f.folder && f.code() == "?" {
                            item(c.t("panel.folder"), I::FolderPlus, "folder");
                        }
                        if ui.menu_item(c.t("panel.copy")).icon(I::Copy).clicked() {
                            ui.copy_text(f.name());
                        }
                    }
                });
            });
        if jump {
            ui.scroll_to_row(&list, self.cursor);
        }
        if self.hover != hover {
            self.hover = hover;
            ui.request_repaint();
        }
        if let Some((index, act)) = event {
            self.cursor = index;
            self.focus = Some(false);
            self.handle(act, c, a);
            ui.request_repaint();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let focused = ui.window_focused();
        if focused
            && !self.last_focus
            && self
                .last_scan
                .is_some_and(|s| s.elapsed() > Duration::from_secs(1))
        {
            self.refresh = true;
        }
        self.last_focus = focused;
        // CPUI's multiline editor claims Enter even with Command/Ctrl held.
        // Consume this chord before the editor can insert a newline.
        let submit = a.prompt.is_none()
            && ui.input().preedit.is_empty()
            && ui
                .input()
                .shortcuts
                .contains(&Shortcut::command(Key::Enter));
        if submit {
            ui.take_key(Key::Enter);
        }
        let jump = self.keys(ui, c, a);
        let theme = ui.theme();
        ui.column().fill().p(12).gap(4).children(|ui| {
            self.header(ui, c, a);
            // Loading, empty and populated lists must not change the editor's identity.
            ui.key("files", |ui| self.list(ui, c, a, jump));
            let count = self
                .files()
                .filter(|f| {
                    self.checked(f) && matches!(f.code(), "M" | "A" | "D" | "R" | "?" | "!")
                })
                .count();
            let total = self.files().count();
            let available = self.ready
                && count > 0
                && !self.writing(a)
                && !a.offline
                && matches!(a.busy.as_deref(), None | Some("refresh"))
                && a.prompt.is_none();
            let border = if self.edit {
                theme.accent
            } else {
                theme.border_strong
            };
            ui.column()
                .w_fill()
                .rounded(8)
                .border(1, border)
                .p(9)
                .gap(5)
                .children(|ui| {
                    ui.row().w_fill().gap(6).children(|ui| {
                        ui.icon(I::Checklist)
                            .size(15)
                            .text_color(theme.muted_foreground);
                        ui.text(
                            c.count("panel.selection", count)
                                .replace("{total}", &total.to_string()),
                        )
                        .text_sm()
                        .muted();
                    });
                    let placeholder = c.t("panel.placeholder").replace(
                        "{shortcut}",
                        if cfg!(target_os = "macos") {
                            "⌘↩"
                        } else {
                            "Ctrl+Enter"
                        },
                    );
                    let input = ui
                        .text_input(&mut self.message)
                        .multiline(3)
                        .unframed()
                        .w_fill()
                        .placeholder(placeholder)
                        .aria_label(c.t("input.message"))
                        .disabled(matches!(a.busy.as_deref(), Some("commit" | "prepare")))
                        .response();
                    self.edit = input.focused();
                    if self.focus == Some(true) {
                        ui.focus(&input);
                        self.focus = None;
                        self.edit = true;
                    }
                    ui.row().w_fill().gap(8).children(|ui| {
                        let ok = available && !self.message.trim().is_empty();
                        if ui
                            .button(c.t("action.commit"))
                            .icon(I::GitCommit)
                            .primary()
                            .small()
                            .disabled(!ok)
                            .clicked()
                            || (submit && ok)
                        {
                            self.waiting = Some("prepare");
                        }
                        if ui
                            .button(c.t("action.preview"))
                            .icon(I::FileDiff)
                            .small()
                            .disabled(!available)
                            .clicked()
                        {
                            self.waiting = Some("preview");
                        }
                        ui.spacer();
                        ui.text(a.status(c)).text_sm().muted().truncate();
                    });
                });
        });
        if let Some((since, path)) = &self.preview {
            let left = Duration::from_millis(300).saturating_sub(since.elapsed());
            if left.is_zero() {
                a.send(json!({"op":"compare","path":path}));
                self.preview = None;
            } else {
                ui.request_repaint_after(left);
            }
        }
        self.dispatch(ui, a);
    }
}

fn stats(ui: &mut Ui<'_>, (added, removed): (usize, usize)) {
    let t = ui.theme();
    if added > 0 {
        ui.text(format_args!("+{added}"))
            .text_color(t.success)
            .text_sm()
            .tabular_nums(true);
    }
    if removed > 0 {
        ui.text(format_args!("−{removed}"))
            .text_color(t.danger)
            .text_sm()
            .tabular_nums(true);
    }
}
