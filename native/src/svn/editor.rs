use super::{Svn, child_text, peg, program, t};
use anyhow::{Context, Result, bail, ensure};
use roxmltree::Document;
use similar::TextDiff;
use std::ffi::OsString;
use std::fs;
use std::path::Path;
use std::process::Stdio;
use tempfile::TempDir;

/// The left side of a diff must stay alive until Winc closes its tab.
pub(super) struct Editor {
    pub args: Vec<OsString>,
    _temporary: Option<TempDir>,
}

impl Editor {
    fn new() -> Self {
        Self {
            args: Vec::new(),
            _temporary: None,
        }
    }

    pub fn launch(self) -> Result<()> {
        let status = program("winc")?
            .args(&self.args)
            .stdout(Stdio::null())
            .status()?;
        ensure!(status.success(), "winc: {status}");
        Ok(())
    }
}

fn readonly(path: &Path, content: &[u8]) -> Result<()> {
    fs::write(path, content)?;
    let mut permissions = path.metadata()?.permissions();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        permissions.set_mode(0o400);
    }
    #[cfg(windows)]
    permissions.set_readonly(true);
    fs::set_permissions(path, permissions)?;
    Ok(())
}

impl Svn {
    pub(super) fn editor(&self, action: &str, name: &str, revision: &str) -> Result<Editor> {
        let path = self.root.join(name);
        let mut editor = Editor::new();
        match action {
            "open" => ensure!(path.is_file(), t("script.missingFile")),
            "compare" => {
                ensure!(
                    matches!(revision, "BASE" | "PREV" | "HEAD")
                        || (!revision.is_empty() && revision.bytes().all(|c| c.is_ascii_digit())),
                    t("script.invalidRevision")
                );
                ensure!(!path.is_dir(), t("script.diffFile"));
                let change = self.change(name)?;
                let code = change.as_ref().map(|r| r.1.as_str());
                let revision = if revision == "PREV"
                    && matches!(code, Some("M" | "A" | "D" | "R" | "C" | "?"))
                {
                    "BASE"
                } else {
                    revision
                };
                let folder = tempfile::tempdir()?;
                let file = path
                    .file_name()
                    .context(t("script.diffFile"))?
                    .to_string_lossy();
                let left = folder.path().join(format!("{revision}-{file}"));
                let base = if revision == "BASE" && matches!(code, Some("A" | "?")) {
                    Vec::new()
                } else {
                    self.run(&["cat", "-r", revision, "--", &peg(name)])?
                };
                readonly(&left, &base)?;
                // A scheduled deletion is empty even when --keep-local left a file.
                let right = if !path.try_exists()? || code == Some("D") {
                    let deleted = folder.path().join(format!("deleted-{file}"));
                    readonly(&deleted, &[])?;
                    deleted
                } else {
                    path
                };
                editor.args = vec!["--wait".into(), "--diff".into(), left.into(), right.into()];
                editor._temporary = Some(folder);
                return Ok(editor);
            }
            "merge" => {
                let xml = self.xml(&["info", "--xml", "--", &peg(name)])?;
                let document = Document::parse(&xml)?;
                let conflict = document
                    .descendants()
                    .find(|n| n.has_tag_name("conflict") && n.attribute("type") == Some("text"))
                    .context(t("script.noConflict"))?;
                editor.args.push("--merge".into());
                for tag in ["prev-wc-file", "cur-base-file", "prev-base-file"] {
                    let local = self.local_path(child_text(conflict, tag))?;
                    let file = self.root.join(local);
                    ensure!(file.is_file(), t("script.missingConflictFiles"));
                    editor.args.push(file.into());
                }
            }
            _ => bail!(t("script.unknownAction")),
        }
        editor.args.push(path.into());
        Ok(editor)
    }

    pub(super) fn resolve(&self, name: &str) -> Result<Vec<u8>> {
        let xml = self.xml(&["info", "--xml", "--", &peg(name)])?;
        let document = Document::parse(&xml)?;
        let conflicts: Vec<_> = document
            .descendants()
            .filter(|n| n.has_tag_name("conflict") || n.has_tag_name("tree-conflict"))
            .collect();
        ensure!(
            conflicts.len() == 1
                && conflicts[0].has_tag_name("conflict")
                && conflicts[0].attribute("type") == Some("text"),
            t("script.textConflictOnly")
        );
        for line in fs::read(self.root.join(name))?.split(|c| *c == b'\n') {
            if matches!(
                line.get(..7),
                Some(b"<<<<<<<" | b">>>>>>>" | b"|||||||" | b"=======")
            ) && line.get(7).is_none_or(u8::is_ascii_whitespace)
            {
                bail!(t("script.conflictMarkers"))
            }
        }
        self.run(&[
            "resolve",
            "--accept",
            "working",
            "--depth",
            "empty",
            "--",
            &peg(name),
        ])
    }

    pub(super) fn rollback(&self, name: &str, line: usize, document: &[u8]) -> Result<Vec<u8>> {
        let base = self.run(&["cat", "-r", "BASE", "--", &peg(name)])?;
        let base = std::str::from_utf8(&base).context(t("script.utf8Only"))?;
        let document = std::str::from_utf8(document).context(t("script.utf8Only"))?;
        Ok(rollback_hunk(base, document, line)?.into_bytes())
    }
}

/// Replace only the hunk under the caret in Winc's unsaved buffer. Preserve
/// unrelated line endings, the BOM and the original final-newline state.
fn rollback_hunk(base: &str, document: &str, line: usize) -> Result<String> {
    ensure!(
        !base.contains('\0') && !document.contains('\0'),
        t("script.utf8Only")
    );
    let cursor = line.checked_sub(1).context(t("script.noChange"))?;
    let bom = if document.starts_with('\u{feff}') {
        "\u{feff}"
    } else {
        ""
    };
    let document = &document[bom.len()..];
    let lines: Vec<_> = document.split_inclusive('\n').collect();
    let base = base
        .strip_prefix('\u{feff}')
        .unwrap_or(base)
        .replace("\r\n", "\n");
    let current = document.replace("\r\n", "\n");
    let original: Vec<_> = base.split_inclusive('\n').collect();
    let current: Vec<_> = current.split_inclusive('\n').collect();
    let diff = TextDiff::from_slices(&original, &current);
    for op in diff.ops() {
        let range = op.new_range();
        if op.tag() == similar::DiffTag::Equal {
            continue;
        }
        // Deletions have no line of their own. Anchor them to the next line or EOF.
        if range.contains(&cursor)
            || (range.is_empty() && cursor == range.start.min(document.matches('\n').count()))
        {
            let nearby = lines.get(range.start).or_else(|| lines.last());
            let eol = if nearby.is_some_and(|s| s.ends_with("\r\n")) {
                "\r\n"
            } else {
                "\n"
            };
            let replacement = original[op.old_range()].concat().replace('\n', eol);
            return Ok(format!(
                "{bom}{}{}{}",
                lines[..range.start].concat(),
                replacement,
                lines[range.end..].concat()
            ));
        }
    }
    bail!(t("script.noChange"))
}
