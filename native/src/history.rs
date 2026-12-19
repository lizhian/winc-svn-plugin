use crate::view::{file_icon, ink};
use crate::{Actions, Config, icon, refresh_key};
use cpui::{Font, IconName as I, Key, Scrollbar, Shortcut, TableColumn as Col, Ui};
use serde::Deserialize;
use serde_json::{Value, json};

type Change = (String, String, String, String);

#[derive(Deserialize)]
struct Entry {
    revision: u64,
    author: String,
    date: String,
    message: String,
    paths: Vec<Change>,
    selected: Option<usize>,
}

impl Entry {
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || format!("r{}", self.revision).contains(query)
            || self.author.to_lowercase().contains(query)
            || self.message.to_lowercase().contains(query)
            || self
                .paths
                .iter()
                .any(|p| p.1.to_lowercase().contains(query))
    }
}

#[derive(Deserialize)]
struct Page {
    entries: Vec<Entry>,
    more: bool,
}

pub struct History {
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selection: Option<usize>,
    path: Option<usize>,
    widths: Vec<f32>,
    term: String,
    query: String,
    loading: Option<(String, bool)>,
    fetch: bool,
    more: bool,
    focus: Option<bool>,
    split_y: f32,
    split_x: f32,
    pub failed: bool,
    pub diff_title: String,
}

impl History {
    pub fn new(c: &Config) -> Self {
        Self {
            entries: Vec::new(),
            visible: Vec::new(),
            selection: None,
            path: None,
            widths: Vec::new(),
            term: String::new(),
            query: String::new(),
            loading: None,
            fetch: true,
            more: false,
            focus: Some(c.focus == "search"),
            split_y: 244.,
            split_x: 425.,
            failed: false,
            diff_title: String::new(),
        }
    }

    pub fn focus(&mut self, search: bool) {
        self.focus = Some(search);
        self.fetch = true;
    }

    fn selected(&self) -> Option<&Entry> {
        self.selection
            .and_then(|i| self.visible.get(i))
            .map(|&i| &self.entries[i])
    }

    fn reset_path(&mut self) {
        self.path = self.selected().and_then(|e| {
            if e.paths.is_empty() {
                None
            } else {
                e.selected.or(Some(0))
            }
        });
    }

    fn filter(&mut self, keep: Option<u64>) {
        let needle = if self.query == self.term.trim() {
            String::new()
        } else {
            self.term.trim().to_lowercase()
        };
        self.visible.clear();
        self.visible.extend(
            self.entries
                .iter()
                .enumerate()
                .filter(|(_, e)| e.matches(&needle))
                .map(|(i, _)| i),
        );
        self.selection = self
            .visible
            .iter()
            .position(|&i| Some(self.entries[i].revision) == keep)
            .or_else(|| (!self.visible.is_empty()).then_some(0));
        self.reset_path();
    }

    fn load(&mut self, a: &mut Actions, append: bool) {
        if !a.idle() {
            self.fetch = true;
            if a.busy.as_deref() == Some("log") {
                a.send(json!({"op":"cancel"}));
            }
            return;
        }
        let query = if append {
            self.query.clone()
        } else {
            self.term.trim().to_string()
        };
        let before = if append {
            self.entries.last().map(|e| e.revision)
        } else {
            None
        };
        a.send(json!({"op":"log","query":query,"before":before}));
        self.loading = Some((query, append));
        self.fetch = false;
        self.failed = false;
    }

    pub fn reply(&mut self, data: Value) -> Result<(), serde_json::Error> {
        let page: Page = serde_json::from_value(data)?;
        let (query, append) = self.loading.take().unwrap();
        let keep = self.selected().map(|r| r.revision);
        if !append {
            self.entries.clear();
        }
        self.entries.extend(page.entries);
        self.query = query;
        self.more = page.more;
        self.filter(keep);
        Ok(())
    }

    fn diff(&mut self, c: &Config, a: &mut Actions, file: bool) {
        if !a.idle() {
            return;
        }
        let Some(entry) = self.selected() else {
            return;
        };
        let index = if file { self.path } else { None };
        let label = match index {
            Some(i) => entry.paths[i].1.as_str(),
            None => c.t("action.revision-diff"),
        };
        a.send(json!({"op":"diff","revision":entry.revision,"index":index}));
        self.diff_title = format!("r{} · {label}", entry.revision);
    }

    fn toolbar(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let t = ui.theme();
        let find = ui.shortcut_pressed(Shortcut::command('f')) || self.focus == Some(true);
        let mut search = refresh_key(ui);
        let mut changed = false;
        let label = if c.target == "." {
            &c.project
        } else {
            &c.target
        };
        ui.row().w_fill().h(54).px(14).gap(8).children(|ui| {
            ui.row()
                .bg(t.background.mix(t.accent, 0.16))
                .rounded(6)
                .px(9)
                .h(26)
                .center()
                .children(|ui| {
                    ui.text("SVN")
                        .font_semibold()
                        .text_sm()
                        .text_color(t.accent);
                });
            ui.text(label)
                .font_medium()
                .text_size(15)
                .w_fill()
                .truncate()
                .tooltip(label);
            let width = (ui.window_size().0 * 0.35).clamp(225., 400.);
            let field = ui
                .text_input(&mut self.term)
                .icon(I::Search)
                .clearable()
                .placeholder(c.t("log.hint"))
                .w(width)
                .aria_label(c.t("log.search"))
                .response();
            if find {
                ui.focus(&field);
                ui.select_text(&field, 0..self.term.len());
                self.focus = None;
            }
            if field.focused() && ui.key_pressed(Key::Down) {
                self.focus = Some(false);
            }
            changed = field.changed();
            search |= field.submitted();
            search |= ui.button(c.t("log.search")).primary().clicked();
            search |= icon(ui, I::Refresh, c.t("panel.refresh")).clicked();
        });
        if ui.key_pressed(Key::Escape) && a.prompt.is_none() {
            if self.term.is_empty() {
                ui.request_close();
            } else {
                self.term.clear();
                changed = true;
            }
        }
        if changed {
            self.filter(self.selected().map(|r| r.revision));
            if self.term.trim().is_empty() && (!self.query.is_empty() || self.loading.is_some()) {
                search = true;
            }
        }
        if search || (self.fetch && a.idle()) {
            self.load(a, false);
        }
    }

    fn table(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let t = ui.theme();
        let cols = [
            Col::new(c.t("log.revision")).w(94).resizable(),
            Col::new(c.t("log.summary")).w_fill(),
            Col::new(c.t("log.author")).w(144).resizable(),
            Col::new(c.t("log.date")).w(183).resizable(),
        ];
        ui.column().fill().children(|ui| {
            if self.visible.is_empty() {
                ui.column().fill().center().gap(9).children(|ui| {
                    if a.busy.is_some() {
                        ui.spinner();
                    } else {
                        ui.icon(I::History).size(28).text_color(t.muted_foreground);
                    }
                    ui.text(if self.failed {
                        c.t("log.failed")
                    } else if a.busy.is_some() {
                        c.t("log.loading")
                    } else {
                        c.t("log.empty")
                    })
                    .muted();
                });
            } else {
                let previous = self.selection;
                let table = ui
                    .table(&cols, self.visible.len())
                    .row_height(30)
                    .h_fill()
                    .column_widths(&mut self.widths)
                    .selected(&mut self.selection)
                    .show(|row, i| {
                        let e = &self.entries[self.visible[i]];
                        row.text(format_args!("r{}", e.revision))
                            .text_color(t.accent)
                            .tabular_nums(true);
                        row.text(
                            e.message
                                .trim()
                                .lines()
                                .next()
                                .unwrap_or(c.t("log.noMessage")),
                        );
                        row.text(if e.author.is_empty() {
                            "—"
                        } else {
                            &e.author
                        })
                        .muted();
                        row.text(&e.date).muted().text_sm().tabular_nums(true);
                        row.tooltip(&e.message);
                    });
                let response = table.response();
                if self.focus == Some(false) {
                    ui.focus(&response);
                    self.focus = None;
                }
                if self.selection != previous {
                    self.reset_path();
                }
                let mut diff = table.activated().is_some();
                let mut copy = response.focused() && ui.input().keys.contains(&Key::Copy);
                ui.context_menu(&response).children(|ui| {
                    diff |= ui
                        .menu_item(c.t("action.revision-diff"))
                        .icon(I::FileDiff)
                        .clicked();
                    copy |= ui.menu_item(c.t("log.copyRev")).icon(I::Copy).clicked();
                });
                if copy && let Some(e) = self.selected() {
                    ui.copy_text(e.revision);
                }
                if diff {
                    self.diff(c, a, false);
                }
            }
            ui.row().w_fill().h(40).px(13).gap(9).children(|ui| {
                if a.busy.is_some() || a.offline {
                    ui.text(a.status(c)).text_sm().muted();
                } else {
                    ui.text(c.count("log.count", self.visible.len()))
                        .text_sm()
                        .muted();
                    if self.term.trim() != self.query {
                        ui.text(c.t("log.enter")).text_sm().text_color(t.accent);
                    }
                }
                ui.spacer();
                if ui
                    .button(c.t("log.older"))
                    .small()
                    .icon(I::ChevronDown)
                    .disabled(!self.more || !a.idle())
                    .clicked()
                {
                    self.load(a, true);
                }
            });
        });
    }

    fn details(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let Some(entry) = self.selected() else {
            return;
        };
        let t = ui.theme();
        let mut diff = false;
        ui.column().fill().p(14).gap(10).children(|ui| {
            ui.row().w_fill().gap(8).children(|ui| {
                ui.icon(I::GitCommit).size(16).text_color(t.accent);
                ui.text(format_args!("r{}", entry.revision))
                    .text_color(t.accent)
                    .font_medium();
                ui.text(&entry.author).truncate();
                ui.spacer();
                ui.text(&entry.date).text_sm().muted().truncate();
            });
            ui.key(entry.revision, |ui| {
                ui.scroll().fill().children(|ui| {
                    ui.text(if entry.message.is_empty() {
                        c.t("log.noMessage")
                    } else {
                        &entry.message
                    })
                    .w_fill()
                    .selectable();
                })
            });
            ui.row().w_fill().gap(8).children(|ui| {
                diff = ui
                    .button(c.t("action.revision-diff"))
                    .icon(I::FileDiff)
                    .small()
                    .primary()
                    .disabled(!a.idle())
                    .clicked();
                if ui
                    .button(c.t("log.copyRev"))
                    .icon(I::Copy)
                    .small()
                    .clicked()
                {
                    ui.copy_text(entry.revision);
                }
            });
        });
        if diff {
            self.diff(c, a, false);
        }
    }

    fn paths(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let Some(entry) = self.selected() else {
            return;
        };
        let mut path = self.path;
        let mut diff = false;
        let t = ui.theme();
        ui.column().fill().px(7).py(8).gap(4).children(|ui| {
            ui.row().w_fill().h(23).px(5).children(|ui| {
                ui.text(c.count("log.paths", entry.paths.len()))
                    .muted()
                    .text_sm()
                    .font_medium();
            });
            let table = ui.key(entry.revision, |ui| {
                const ICON: f32 = 15.;
                const BRANCH: f32 = 14.;
                const GAP: f32 = 6.;
                // CPUI scrolls the table when its columns exceed the viewport.
                // Measure all paths once per revision, including rows outside the virtual list.
                let fonts = ui.font_system().clone();
                let width = ui.local((fonts.revision(), t.font_size.to_bits()), || {
                    let font = Font::ui(t.font_size);
                    entry
                        .paths
                        .iter()
                        .map(|(_, name, source, _)| {
                            let copy = if source.is_empty() { 0. } else { GAP + BRANCH };
                            ICON + GAP + fonts.measure(font, name).ceil() + copy
                        })
                        .fold(66., f32::max)
                });
                let cols = [
                    Col::new(c.t("ui.status")).w(66),
                    Col::new(c.t("ui.path")).w(width),
                ];
                ui.table(&cols, entry.paths.len())
                    .row_height(28)
                    .scrollbar(Scrollbar::Auto)
                    .scrollbar_gutter()
                    .h_fill()
                    .selected(&mut path)
                    .show(|row, i| {
                        let (action, name, source, rev) = &entry.paths[i];
                        let color = ink(t, action);
                        row.text(action).text_color(color).font_medium();
                        row.cell(|ui| {
                            ui.row().w_fill().gap(GAP).children(|ui| {
                                ui.icon(file_icon(name, false)).size(ICON).text_color(color);
                                ui.text(name).w_fill();
                                if !source.is_empty() {
                                    ui.icon(I::GitBranch)
                                        .size(BRANCH)
                                        .text_color(t.muted_foreground);
                                }
                            })
                        });
                        if source.is_empty() {
                            row.tooltip(name);
                        } else {
                            row.tooltip(format_args!("{name}  ←  {source}@{rev}"));
                        }
                    })
            });
            let response = table.response();
            diff = table.activated().is_some();
            let mut copy = response.focused() && ui.input().keys.contains(&Key::Copy);
            ui.context_menu(&response).children(|ui| {
                diff |= ui
                    .menu_item(c.t("action.revision-diff"))
                    .icon(I::FileDiff)
                    .clicked();
                copy |= ui.menu_item(c.t("panel.copy")).icon(I::Copy).clicked();
            });
            if copy && let Some(i) = path {
                ui.copy_text(&entry.paths[i].1);
            }
        });
        self.path = path;
        if diff && path.is_some() {
            self.diff(c, a, true);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        let (mut x, mut y) = (self.split_x, self.split_y);
        ui.column().fill().children(|ui| {
            self.toolbar(ui, c, a);
            let split = ui
                .resizable(&mut y)
                .vertical()
                .size_second()
                .min(154)
                .min_rest(148);
            split.first(|ui| self.table(ui, c, a)).second(|ui| {
                let lower = ui.resizable(&mut x).min(262).min_rest(240);
                lower
                    .first(|ui| self.details(ui, c, a))
                    .second(|ui| self.paths(ui, c, a));
            });
        });
        self.split_x = x;
        self.split_y = y;
    }
}
