//! The CPUI worker owns the last displayed snapshot and the pending approval.
//! SVN writes are serialized here, independently of window drawing.
use super::changes::{Scope, batches, tracked};
use super::log::Log;
use super::{Row, STAGED, Svn, child_text, decode, t, unquote};
use anyhow::{Context, Result, bail, ensure};
use roxmltree::Document;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

type Counts = (usize, usize);

#[derive(PartialEq)]
struct Stamp {
    size: u64,
    modified: SystemTime,
    #[cfg(unix)]
    changed: (i64, i64),
    revision: String,
    code: String,
}

impl Stamp {
    fn new(meta: &fs::Metadata, revision: &str, code: &str) -> Option<Self> {
        #[cfg(unix)]
        use std::os::unix::fs::MetadataExt;
        Some(Self {
            size: meta.len(),
            modified: meta.modified().ok()?,
            #[cfg(unix)]
            changed: (meta.ctime(), meta.ctime_nsec()),
            revision: revision.into(),
            code: code.into(),
        })
    }
}

pub struct Backend {
    svn: Svn,
    target: String,
    limit: usize,
    log: Log,
    rows: Vec<Row>,
    cache: HashMap<String, (Stamp, Option<Counts>)>,
    approval: Option<(Scope, String)>,
}

impl Backend {
    pub fn new(svn: Svn, target: String, limit: usize) -> Self {
        Self {
            svn,
            target,
            limit,
            log: Log::default(),
            rows: Vec::new(),
            cache: HashMap::new(),
            approval: None,
        }
    }

    pub fn handle(&mut self, request: Value, cancel: &AtomicBool) -> Result<Value> {
        let op = request["op"].as_str().unwrap();
        let svn = &self.svn;
        match op {
            "info" => return svn.report(),
            "log" => {
                return self
                    .log
                    .page(svn, &self.target, self.limit, &request, cancel);
            }
            "diff" => return self.log.diff(svn, &request),
            "refresh" => {
                if request["force"] == true {
                    self.cache.clear();
                }
            }
            "set" => {
                let rows: Vec<Row> = serde_json::from_value(request["rows"].clone())?;
                svn.set_checked(&rows, request["checked"].as_bool().unwrap())?;
            }
            "folder" => svn.add_folder(&serde_json::from_value(request["row"].clone())?)?,
            "revert" => {
                let row: Row = serde_json::from_value(request["row"].clone())?;
                let name = svn.local_path(&row.0)?;
                ensure!(svn.change(&name)? == Some(row), t("panel.stale"));
                svn.revert(&name)?;
            }
            "prepare" | "preview" => {
                self.approval = None;
                let scope = svn.scope("staged", &self.rows)?;
                ensure!(
                    scope == svn.scope("staged", &svn.changes(".")?)?,
                    t("panel.stale")
                );
                if op == "preview" {
                    let paths: Vec<_> = scope.into_iter().map(|r| r.0).collect();
                    return Ok(decode(&svn.diffs(&paths, false)?).into());
                }
                let message = request["message"].as_str().unwrap();
                ensure!(!message.trim().is_empty(), t("message.empty"));
                let reply = json!(scope);
                self.approval = Some((scope, message.into()));
                return Ok(reply);
            }
            "commit" => {
                // Consume the confirmation once, even if another client changed
                // the WC while the user was reading the list of paths.
                let (approved, message) = self.approval.take().context(t("panel.stale"))?;
                ensure!(
                    approved == svn.scope("staged", &svn.changes(".")?)?,
                    t("panel.stale")
                );
                return Ok(decode(&svn.commit(approved, &message)?).trim().into());
            }
            _ => bail!(t("script.unknownAction")),
        }
        self.approval = None;
        self.refresh()
    }

    fn refresh(&mut self) -> Result<Value> {
        let svn = &self.svn;
        let xml = svn.xml(&["info", "--xml", "--", "."])?;
        let info = Document::parse(&xml)?;
        let entry = info
            .descendants()
            .find(|n| n.has_tag_name("entry"))
            .context("Missing SVN info entry")?;
        let revision = entry.attribute("revision").unwrap_or("?");
        let url = child_text(entry, "relative-url");
        let location = format!("{}  ·  r{revision}", unquote(url)?);
        let mut rows = svn.changes(".")?;
        rows.sort_by_cached_key(|(path, code, _)| (code == "?", path.to_lowercase()));
        let mut kinds = Vec::new();
        let mut counts = HashMap::new();
        let mut stamps = Vec::new();
        let mut changed = Vec::new();
        for (name, code, _) in &rows {
            let path = svn.root.join(name);
            let meta = match path.symlink_metadata() {
                Ok(meta) => Some(meta),
                Err(e) if e.kind() == ErrorKind::NotFound => None,
                Err(e) => return Err(e.into()),
            };
            let file = match &meta {
                Some(m) => m.is_file(),
                None => matches!(code.as_str(), "D" | "!") && svn.item("kind", name)? == "file",
            };
            kinds.push((file, meta.as_ref().is_some_and(fs::Metadata::is_dir)));
            if !file
                || (!tracked(code) && code != "?")
                || meta.as_ref().is_some_and(|m| m.len() > 2 * 1024 * 1024)
            {
                continue;
            }
            if let Some(stamp) = meta.as_ref().and_then(|m| Stamp::new(m, revision, code)) {
                let cached = self.cache.get(name).filter(|(old, _)| *old == stamp);
                stamps.push((name.clone(), stamp));
                if let Some((_, value)) = cached {
                    if let Some(count) = value {
                        counts.insert(name.clone(), *count);
                    }
                    continue;
                }
            }
            if code == "?" {
                if let Ok(bytes) = fs::read(path)
                    && !bytes.contains(&0)
                {
                    let lines = bytes.split_inclusive(|b| *b == b'\n').count();
                    counts.insert(name.clone(), (lines, 0));
                }
            } else {
                changed.push(name.clone());
            }
        }
        for batch in batches(&changed) {
            // Statistics are optional. A native client may reject a filename.
            if let Ok(patch) = svn.diffs(batch, true) {
                counts.extend(patch_counts(&patch));
            }
        }
        self.cache = stamps
            .into_iter()
            .map(|(key, stamp)| {
                let count = counts.get(&key).copied();
                (key, (stamp, count))
            })
            .collect();
        let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
        for (row, (file, folder)) in rows.iter().zip(kinds) {
            let (name, code, group) = row;
            let title = if code == "C" {
                t("panel.conflicts").into()
            } else if !group.is_empty() && group != STAGED {
                t("script.changelist").replace("{name}", group)
            } else if code == "?" {
                t("panel.untracked").into()
            } else {
                t("panel.changes").into()
            };
            let index = groups.iter().position(|g| g.0 == title).unwrap_or_else(|| {
                groups.push((title, Vec::new()));
                groups.len() - 1
            });
            let checkable = file
                && (group == STAGED
                    || (group.is_empty() && (tracked(code) || matches!(code.as_str(), "?" | "!"))));
            groups[index].1.push(json!({"row":row, "file":file, "folder":folder, "checkable":checkable, "counts":counts.get(name)}));
        }
        self.rows = rows;
        let groups: Vec<_> = groups
            .into_iter()
            .map(|(title, files)| json!({"title":title,"files":files}))
            .collect();
        Ok(json!({"location":location,"groups":groups}))
    }
}

/// Only count hunk bodies. A changed line can itself start with +++ or ---.
pub(super) fn patch_counts(patch: &[u8]) -> HashMap<String, Counts> {
    let mut counts = HashMap::new();
    let mut header = None;
    let mut hunk = false;
    for line in patch.split(|b| *b == b'\n') {
        if line.starts_with(b"@@ ") {
            hunk = header.is_some();
        } else if hunk && matches!(line.first(), Some(b'+' | b'-')) {
            let path: &String = header.as_ref().unwrap();
            let count = counts.entry(path.clone()).or_insert((0, 0));
            if line[0] == b'+' {
                count.0 += 1;
            } else {
                count.1 += 1;
            }
        } else if let Some(rest) = line.strip_prefix(b"--- ") {
            let name = decode(rest.split(|b| *b == b'\t').next().unwrap());
            let path: PathBuf = Path::new(&name).components().collect();
            header = Some(path.to_string_lossy().into_owned());
        } else if !matches!(line.first(), Some(b' ' | b'\\')) {
            hunk = false;
            if !line.starts_with(b"+++ ") {
                header = None;
            }
        }
    }
    counts
}
