//! Repository information is independent of the editor's focus and caret.
use crate::{Actions, Config, icon, refresh_key};
use cpui::{IconName as I, Key, Ui};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default, Deserialize)]
struct Report {
    text: String,
    url: String,
}

pub struct Info {
    report: Report,
    refresh: bool,
    show_start: bool,
}

impl Info {
    pub fn new() -> Self {
        Self {
            report: Report::default(),
            refresh: true,
            show_start: false,
        }
    }

    pub fn focus(&mut self) {
        self.refresh = true;
    }

    pub fn reply(&mut self, data: Value) -> Result<(), serde_json::Error> {
        let report: Report = serde_json::from_value(data)?;
        self.show_start = report.text != self.report.text;
        self.report = report;
        Ok(())
    }

    pub fn failed(&mut self, error: String) {
        self.report = Report {
            text: error,
            url: String::new(),
        };
        self.refresh = false;
        self.show_start = true;
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, c: &Config, a: &mut Actions) {
        if a.prompt.is_none() && ui.key_pressed(Key::Escape) {
            ui.request_close();
        }
        let t = ui.theme();
        let report = &mut self.report;
        let mut copy = None;
        ui.column().fill().p(14).gap(12).children(|ui| {
            ui.row().w_fill().gap(10).children(|ui| {
                ui.row()
                    .center()
                    .w(32)
                    .h(32)
                    .rounded(7)
                    .bg(t.background.mix(t.accent, 0.16))
                    .children(|ui| {
                        ui.icon(I::GitBranch).size(19).text_color(t.accent);
                    });
                ui.text(&c.project)
                    .w_fill()
                    .font_medium()
                    .text_size(16)
                    .truncate()
                    .tooltip(&c.project);
                if ui
                    .button(c.t("info.copyUrl"))
                    .small()
                    .ghost()
                    .icon(I::Link)
                    .disabled(report.url.is_empty())
                    .clicked()
                {
                    copy = Some(report.url.as_str());
                }
                if icon(ui, I::Refresh, c.t("panel.refresh")).clicked() || refresh_key(ui) {
                    self.refresh = true;
                }
            });

            // Keep a single read-only buffer so selections can span any number of
            // fields, including wrapped paths. The report never goes through Winc's popup.
            let body = ui
                .textarea(&mut report.text)
                .read_only()
                .mono()
                .w_fill()
                .h_fill()
                .autofocus()
                .aria_label(c.t("info.title"))
                .response();
            if self.show_start {
                // CPUI otherwise starts a newly populated text area at its end.
                ui.select_text(&body, 0..0);
                self.show_start = false;
            }
            let selection = ui
                .text_selection(&body)
                .map(|s| s.range())
                .unwrap_or_default();
            ui.row().w_fill().gap(8).children(|ui| {
                if ui
                    .button(c.t("info.copyAll"))
                    .icon(I::Copy)
                    .primary()
                    .disabled(report.text.is_empty())
                    .clicked()
                {
                    copy = Some(report.text.as_str());
                }
                if ui
                    .button(c.t("info.copySelected"))
                    .outline()
                    .disabled(selection.is_empty())
                    .clicked()
                {
                    copy = Some(&report.text[selection]);
                }
                if a.busy.is_some() || a.offline {
                    ui.text(a.status(c)).text_sm().muted().truncate();
                }
                ui.spacer();
                if ui.button(c.t("panel.close")).clicked() {
                    ui.request_close();
                }
            });
        });
        if let Some(text) = copy {
            ui.copy_text(text);
            ui.toast(c.t("info.copied")).success();
        }
        if self.refresh && a.idle() {
            self.refresh = false;
            a.send(json!({"op":"info"}));
        }
    }
}
