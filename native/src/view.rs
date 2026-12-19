use crate::{Config, icon};
use cpui::{Appearance, Color, IconName as I, Options, Theme, Ui};
use serde_json::Value;

pub fn options(c: &Config, title: &str) -> Options {
    let mut t = if c.light {
        Theme::light()
    } else {
        Theme::dark()
    }
    .with_font_size(14)
    .with_radius(6);
    let color = |dark, light| Color::hex(if c.light { light } else { dark });
    t.background = color(0x25292f, 0xf7f8fa);
    t.surface = color(0x2c3037, 0xffffff);
    t.foreground = color(0xd2d7df, 0x252b33);
    t.muted = color(0x343b45, 0xe8eef5);
    t.muted_foreground = color(0x9ca7b8, 0x5a6678);
    t.border = color(0x424955, 0xd7dfe9);
    t.border_strong = color(0x626e7f, 0xa5afbf);
    t.success = color(0x67c7ad, 0x16735b);
    t.warning = color(0xe4b77d, 0x92550c);
    t.danger = color(0xef8d88, 0xbd4647);
    t = t.with_accent(color(0x86bcf9, 0x2568ab));
    t.control_height_sm = 26.;
    t.control_height = 32.;
    t.row_height = 29.;
    Options::new(title)
        .theme(t)
        .centered()
        .appearance(if c.light {
            Appearance::Light
        } else {
            Appearance::Dark
        })
}

pub fn ink(t: Theme, code: &str) -> Color {
    match code {
        "?" | "A" => t.success,
        "D" | "C" => t.danger,
        "!" | "R" | "~" => t.warning,
        _ => t.accent,
    }
}

pub fn file_icon(path: &str, folder: bool) -> I {
    if folder {
        return I::Folder;
    }
    match path
        .rsplit('.')
        .next()
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "md" | "mdx" => I::FileMarkdown,
        "json" | "jsonc" => I::FileJson,
        "xml" | "toml" | "yml" | "yaml" | "ini" => I::FileConfig,
        "js" | "ts" | "tsx" | "jsx" | "sh" | "java" | "py" | "c" | "rs" | "go" | "kt" | "cs"
        | "html" | "vue" | "css" | "h" | "cpp" => I::FileCode,
        "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" => I::FileImage,
        "sql" | "xlsx" | "csv" => I::FileData,
        "bat" | "zsh" | "ps1" => I::FileShell,
        "zip" | "gz" | "rar" => I::FileArchive,
        _ => I::FileText,
    }
}

pub enum Confirm {
    Info,
    Discard,
    Request(Value),
}

pub struct Prompt {
    pub title: String,
    pub body: String,
    pub button: String,
    pub danger: bool,
    pub confirm: Confirm,
}

impl Prompt {
    pub fn info(body: String) -> Self {
        Self {
            title: "SVN".into(),
            body,
            button: String::new(),
            danger: false,
            confirm: Confirm::Info,
        }
    }
    pub fn discard(cfg: &Config) -> Self {
        Self {
            title: cfg.t("dialog.commit").into(),
            body: cfg.t("panel.discard").into(),
            button: cfg.t("panel.close").into(),
            danger: true,
            confirm: Confirm::Discard,
        }
    }

    pub fn draw(&self, ui: &mut Ui<'_>, cfg: &Config, busy: bool) -> Option<bool> {
        let key = "svn-action";
        if ui.dialog_dismissed(key) {
            return Some(false);
        }
        if !ui.is_dialog_open(key) {
            ui.open_dialog(key);
        }
        let mut answer = None;
        let height = (ui.window_size().1 - 185.).clamp(90., 345.);
        ui.dialog(key).title(&self.title).children(|ui| {
            ui.scroll().w_fill().max_h(height).children(|ui| {
                ui.text(&self.body).selectable().w_fill();
            });
            ui.row().w_fill().gap(8).justify_end().children(|ui| {
                let info = matches!(self.confirm, Confirm::Info);
                let cancel = ui
                    .button(if info {
                        cfg.t("panel.close")
                    } else {
                        cfg.t("panel.cancel")
                    })
                    .outline()
                    .response();
                ui.focus_on_open(&cancel);
                if cancel.clicked() {
                    answer = Some(false);
                }
                if !info {
                    let ok = ui
                        .button(&self.button)
                        .disabled(busy && matches!(self.confirm, Confirm::Request(_)));
                    if (if self.danger {
                        ok.danger()
                    } else {
                        ok.primary()
                    })
                    .clicked()
                    {
                        answer = Some(true);
                    }
                }
            });
        });
        if answer.is_some() {
            ui.close_dialog(key);
        }
        answer
    }
}

pub struct Diff {
    title: String,
    text: String,
    lines: Vec<std::ops::Range<usize>>,
}

impl Diff {
    pub fn new(title: &str, text: String) -> Self {
        let mut offset = 0;
        let lines = text
            .split_inclusive('\n')
            .map(|line| {
                let start = offset;
                offset += line.len();
                start..offset
            })
            .collect();
        Self {
            title: title.to_owned(),
            text,
            lines,
        }
    }

    pub fn draw(&self, ui: &mut Ui<'_>, c: &Config) {
        let t = ui.theme();
        ui.set_title(&self.title);
        ui.column().fill().children(|ui| {
            ui.row().w_fill().p(12).gap(9).children(|ui| {
                ui.icon(I::FileDiff).text_color(t.accent);
                ui.text(&self.title).font_medium().w_fill().truncate();
                if icon(ui, I::Copy, c.t("ui.copyDiff")).clicked() {
                    ui.copy_text(&self.text);
                }
                if icon(ui, I::Close, c.t("panel.close")).clicked() {
                    ui.close_window();
                }
            });
            ui.separator();
            if self.lines.is_empty() {
                ui.text(c.t("log.noDiff")).muted();
            }
            ui.list(self.lines.len())
                .row_height(23)
                .fill()
                .show(|ui, i| {
                    let line = self.text[self.lines[i].clone()].trim_end_matches(['\n', '\r']);
                    let (ink, tint) = if line.starts_with("Index: ")
                        || line.starts_with("@@")
                        || line.starts_with("+++ ")
                        || line.starts_with("--- ")
                    {
                        (t.accent, 0.08)
                    } else if line.starts_with('+') {
                        (t.success, 0.1)
                    } else if line.starts_with('-') {
                        (t.danger, 0.1)
                    } else {
                        (t.foreground, 0.)
                    };
                    ui.row()
                        .fill()
                        .px(12)
                        .bg(t.background.mix(ink, tint))
                        .children(|ui| {
                            ui.text(line)
                                .mono()
                                .text_sm()
                                .text_color(ink)
                                .w_fill()
                                .truncate()
                                .selectable()
                                .tooltip(line);
                        });
                });
        });
    }
}
