use super::{Svn, child_text, decode, peg, t, unquote};
use anyhow::{Context, Result, ensure};
use chrono::{DateTime, Local};
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use roxmltree::Document;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::atomic::AtomicBool;
#[cfg(any(windows, test))]
use std::sync::atomic::Ordering;

/// Action, repository path, copy source, source revision.
pub type Change = (String, String, String, String);

#[derive(Deserialize, Serialize)]
pub struct Entry {
    pub revision: u64,
    pub author: String,
    pub date: String,
    pub message: String,
    pub paths: Vec<Change>,
    pub selected: Option<usize>,
}

impl Entry {
    pub fn matches(&self, query: &str) -> bool {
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

#[derive(Default)]
pub(super) struct Log {
    relative: Option<String>,
    paths: HashMap<u64, Vec<Change>>,
}

impl Log {
    pub fn page(
        &mut self,
        svn: &Svn,
        target: &str,
        limit: usize,
        request: &Value,
        cancel: &AtomicBool,
    ) -> Result<Value> {
        let before = request["before"].as_u64();
        let query = request["query"].as_str().unwrap();
        let (mut entries, more) = svn.read_log(target, limit, query, before, true, cancel)?;
        if before.is_none() {
            self.paths.clear();
            self.relative = if target != "." && !entries.is_empty() {
                let url = svn.item("relative-url", target)?;
                Some(unquote(url.trim_start_matches('^'))?)
            } else {
                None
            };
        }
        for entry in &mut entries {
            entry.selected = entry
                .paths
                .iter()
                .position(|p| Some(&p.1) == self.relative.as_ref());
            if let Some(i) = entry.selected
                && !entry.paths[i].2.is_empty()
            {
                self.relative = Some(entry.paths[i].2.clone());
            }
            self.paths.insert(entry.revision, entry.paths.clone());
        }
        Ok(json!({"entries": entries, "more": more}))
    }

    pub fn diff(&self, svn: &Svn, request: &Value) -> Result<Value> {
        let rev = request["revision"].as_u64().unwrap();
        let paths = self.paths.get(&rev).context(t("script.invalidRevision"))?;
        let change = request["index"]
            .as_u64()
            .map(|index| {
                paths
                    .get(index as usize)
                    .context(t("script.invalidLogPath"))
            })
            .transpose()?;
        let data = svn.log_diff(rev, change)?;
        Ok(if data.is_empty() {
            t("log.noDiff").into()
        } else {
            decode(&data).into()
        })
    }
}

impl Svn {
    pub(super) fn read_log(
        &self,
        target: &str,
        limit: usize,
        query: &str,
        before: Option<u64>,
        verbose: bool,
        _cancel: &AtomicBool,
    ) -> Result<(Vec<Entry>, bool)> {
        // A Windows client may convert argv to its ANSI code page. For those
        // queries match UTF-8 XML pages without ever putting the query on argv.
        #[cfg(windows)]
        if !query.is_empty() && super::windows::encode(query).is_none() {
            return self.filtered_log(target, limit, query, before, _cancel);
        }
        let exact = query.strip_prefix(['r', 'R']).filter(|n| {
            !n.is_empty() && !n.starts_with('0') && n.bytes().all(|b| b.is_ascii_digit())
        });
        let range = match (exact, before) {
            (Some(n), _) => n.into(),
            (None, Some(rev)) => format!("{}:0", rev.saturating_sub(1)),
            _ => "HEAD:0".to_owned(),
        };
        let mut args = vec!["log", "--xml"];
        if verbose {
            args.push("--verbose");
        }
        let pattern = format!("*{query}*");
        if !query.is_empty() && exact.is_none() {
            args.extend(["--search", &pattern]);
        }
        let count = (limit + 1).to_string();
        let path = if target == "." {
            ".".into()
        } else {
            peg(target)
        };
        args.extend(["-r", &range, "--limit", &count, "--", &path]);
        let xml = match self.xml(&args) {
            Err(error) if exact.is_some() && missing_revision(&error.to_string()) => {
                return Ok((Vec::new(), false));
            }
            other => other?,
        };
        let document = Document::parse(&xml)?;
        let mut entries = Vec::new();
        for node in document
            .root_element()
            .children()
            .filter(|n| n.has_tag_name("logentry"))
        {
            if entries.len() == limit {
                return Ok((entries, true));
            }
            let date = child_text(node, "date");
            let date = if date.is_empty() {
                String::new()
            } else {
                DateTime::parse_from_rfc3339(date)?
                    .with_timezone(&Local)
                    .format("%Y-%m-%d %H:%M:%S")
                    .to_string()
            };
            let paths = node
                .descendants()
                .filter(|n| n.has_tag_name("path"))
                .map(|p| {
                    (
                        p.attribute("action").unwrap_or_default().into(),
                        p.text().unwrap_or_default().into(),
                        p.attribute("copyfrom-path").unwrap_or_default().into(),
                        p.attribute("copyfrom-rev").unwrap_or_default().into(),
                    )
                })
                .collect();
            entries.push(Entry {
                revision: node
                    .attribute("revision")
                    .context(t("script.invalidRevision"))?
                    .parse()?,
                author: child_text(node, "author").into(),
                message: child_text(node, "msg").into(),
                date,
                paths,
                selected: None,
            });
        }
        Ok((entries, false))
    }

    #[cfg(any(windows, test))]
    pub(super) fn filtered_log(
        &self,
        target: &str,
        limit: usize,
        query: &str,
        mut before: Option<u64>,
        cancel: &AtomicBool,
    ) -> Result<(Vec<Entry>, bool)> {
        let needle = query.to_lowercase();
        let mut entries = Vec::new();
        while entries.len() <= limit && !cancel.load(Ordering::Relaxed) {
            let (page, more) = self.read_log(target, limit.max(200), "", before, true, cancel)?;
            before = page.last().map(|e| e.revision);
            entries.extend(page.into_iter().filter(|e| e.matches(&needle)));
            if !more {
                break;
            }
        }
        let more = entries.len() > limit;
        entries.truncate(limit);
        Ok((entries, more))
    }

    pub(super) fn log_diff(&self, rev: u64, change: Option<&Change>) -> Result<Vec<u8>> {
        const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
            .remove(b'/')
            .remove(b'-')
            .remove(b'_')
            .remove(b'.')
            .remove(b'~');
        let target = if let Some((action, path, _, _)) = change {
            ensure!(
                path.starts_with('/') && !path.split('/').any(|p| p == ".."),
                t("script.invalidLogPath")
            );
            let peg_rev = if action == "D" {
                rev.checked_sub(1).context(t("script.invalidRevision"))?
            } else {
                rev
            };
            format!("^{}@{peg_rev}", utf8_percent_encode(path, ESCAPE))
        } else {
            ".".into()
        };
        self.run(&[
            "diff",
            "--internal-diff",
            "--change",
            &rev.to_string(),
            "--",
            &target,
        ])
    }

    pub(super) fn report(&self) -> Result<Value> {
        let report = decode(&self.run(&["info", "--", "."])?).replace("\r\n", "\n");
        // Clients without --show-item can still display the complete report.
        let url = self.item("url", ".").unwrap_or_default();
        Ok(json!({"text": display_info(&report), "url": url}))
    }
}

pub(super) fn missing_revision(error: &str) -> bool {
    error.contains("E160006") || error.contains("E195012")
}

/// Only decode printable multibyte UTF-8 in URL paths. Keep %23, %2F, %25,
/// invalid sequences, query strings and localized non-URL fields verbatim.
pub(super) fn display_info(report: &str) -> String {
    let mut result = String::with_capacity(report.len());
    for line in report.split_inclusive('\n') {
        if let Some((start, path)) = url_path(line) {
            result.push_str(&line[..start]);
            let mut remaining = path;
            while let Some(pos) = remaining.find('%') {
                result.push_str(&remaining[..pos]);
                remaining = &remaining[pos..];
                if let Some((letter, bytes)) = encoded_letter(remaining) {
                    result.push(letter);
                    remaining = &remaining[bytes..];
                } else {
                    result.push('%');
                    remaining = &remaining[1..];
                }
            }
            result.push_str(remaining);
            result.push_str(&line[start + path.len()..]);
        } else {
            result.push_str(line);
        }
    }
    result
}

fn url_path(line: &str) -> Option<(usize, &str)> {
    let (_, value) = line.split_once([':', '：'])?;
    let value = value.trim_start_matches([' ', '\t']);
    let path = if value.starts_with("^/") {
        &value[1..]
    } else {
        let (scheme, host) = value.split_once("://")?;
        let scheme = scheme.to_ascii_lowercase();
        if !matches!(scheme.as_str(), "https" | "http" | "svn" | "file")
            && !scheme.starts_with("svn+")
        {
            return None;
        }
        let separator = host.find(['/', '?', '#', ' ', '\t'])?;
        let path = &host[separator..];
        if !path.starts_with('/') {
            return None;
        }
        path
    };
    let end = path
        .find(|c: char| c.is_whitespace() || matches!(c, '?' | '#'))
        .unwrap_or(path.len());
    Some((line.len() - path.len(), &path[..end]))
}

fn encoded_letter(path: &str) -> Option<(char, usize)> {
    let size = match u8::from_str_radix(path.get(1..3)?, 16).ok()? {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return None,
    } * 3;
    let bytes = path.get(..size)?;
    if !bytes.as_bytes().chunks(3).all(|b| b[0] == b'%') {
        return None;
    }
    let text = percent_encoding::percent_decode_str(bytes)
        .decode_utf8()
        .ok()?;
    let c = text.chars().next()?;
    (text.len() == size / 3 && !c.is_ascii() && c.escape_debug().count() == 1).then_some((c, size))
}
