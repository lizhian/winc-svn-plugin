//! Winc's non-window commands and tab-separated discover inputs.
use super::{STAGED, Svn, changes::tracked, t, unquote};
use anyhow::{Context, Result, bail, ensure};
use roxmltree::Document;
use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::AtomicBool;

pub fn dispatch(svn: &Svn, args: &[&str]) -> Result<Vec<u8>> {
    match args {
        ["changes" | "scopes"] => svn.choices(args[0] == "scopes"),
        ["revisions", limit] => svn.revisions(limit.parse()?),
        ["revision" | "revision-diff", revision] => {
            ensure!(
                *revision == "HEAD"
                    || (!revision.is_empty() && revision.bytes().all(|c| c.is_ascii_digit())),
                t("script.invalidRevision")
            );
            let range = if *revision == "HEAD" {
                "HEAD:1"
            } else {
                revision
            };
            let mut cmd = vec!["log"];
            if args[0] == "revision-diff" {
                cmd.extend(["--diff", "--internal-diff"]);
            } else {
                cmd.push("--verbose");
            }
            cmd.extend(["--limit", "1", "-r", range, "--", "."]);
            svn.run(&cmd)
        }
        ["checkout", url, parent, name] => svn.checkout(url, Path::new(parent), name),
        ["branch", destination, message] => svn.branch(destination, message),
        ["commit", scope, message] => svn.commit(svn.scope(scope, &svn.changes(".")?)?, message),
        ["preview", scope] => {
            let scope = svn.scope(scope, &svn.changes(".")?)?;
            svn.diffs(&scope.into_iter().map(|r| r.0).collect::<Vec<_>>(), false)
        }
        ["stage-all"] => svn.stage_all(),
        [op, value, rest @ ..] => {
            let (op, name) = match op.strip_prefix("selected-") {
                Some(action) => (action, svn.selected(value)?),
                None => (*op, svn.local_path(value)?),
            };
            match (op, rest) {
                ("stage", []) => {
                    ensure!(!svn.root.join(&name).is_dir(), t("script.stageFilesOnly"));
                    let row = svn.change(&name)?.context(t("script.modifiedFile"))?;
                    svn.stage(&[row])
                }
                ("unstage", []) => svn.unstage(&[name]),
                ("revert", []) => svn.revert(&name),
                ("rollback", [line]) => {
                    let mut document = Vec::new();
                    io::stdin().read_to_end(&mut document)?;
                    svn.rollback(&name, line.parse()?, &document)
                }
                ("resolve", []) => svn.resolve(&name),
                ("open" | "merge", []) | ("compare", [_]) => {
                    svn.editor(op, &name, rest.first().copied().unwrap_or(""))?
                        .launch()?;
                    Ok(Vec::new())
                }
                _ => bail!(t("script.unknownAction")),
            }
        }
        _ => bail!(t("script.unknownAction")),
    }
}

fn option(out: &mut String, value: &str, label: &str) {
    // Keep Unicode readable, but one field cannot inject another row or tab.
    for (i, ch) in value.char_indices() {
        if ch == '%' || ch.is_ascii_control() || (ch == ' ' && i + 1 == value.len()) {
            write!(out, "%{:02X}", ch as u8).unwrap();
        } else {
            out.push(ch);
        }
    }
    out.push('\t');
    out.push_str(&label.split_whitespace().collect::<Vec<_>>().join(" "));
    out.push('\n');
}

impl Svn {
    fn choices(&self, scopes: bool) -> Result<Vec<u8>> {
        let rows = self.changes(".")?;
        let mut output = String::new();
        if scopes {
            let groups: BTreeSet<_> = rows
                .iter()
                .filter(|r| !r.2.is_empty() && r.2 != STAGED && r.1 != " ")
                .map(|r| &r.2)
                .collect();
            for group in groups {
                option(
                    &mut output,
                    &format!("@{group}"),
                    &t("script.changelist").replace("{name}", group),
                );
            }
        }
        for (path, code, group) in rows {
            if scopes && !tracked(&code) {
                continue;
            }
            let name = Path::new(&path)
                .file_name()
                .and_then(|v| v.to_str())
                .unwrap_or(&path);
            let mut label = format!("{code}  {name}");
            if !group.is_empty() {
                label.push_str(" · ");
                label.push_str(if group == STAGED {
                    t("script.staged")
                } else {
                    &group
                });
            }
            option(&mut output, &format!("./{path}"), &label);
        }
        Ok(output.into_bytes())
    }

    fn revisions(&self, limit: usize) -> Result<Vec<u8>> {
        ensure!((1..=500).contains(&limit), t("script.invalidRevision"));
        let (entries, _) = self.read_log(".", limit, "", None, false, &AtomicBool::new(false))?;
        let mut output = String::new();
        for entry in entries {
            let title: String = entry
                .message
                .lines()
                .next()
                .unwrap_or_default()
                .chars()
                .take(100)
                .collect();
            let date = entry.date.split(' ').next().unwrap_or_default();
            let rev = entry.revision;
            option(
                &mut output,
                &rev.to_string(),
                &format!("r{rev} · {date} · {} · {title}", entry.author),
            );
        }
        Ok(output.into_bytes())
    }

    fn checkout(&self, url: &str, parent: &Path, name: &str) -> Result<Vec<u8>> {
        let (scheme, rest) = url.split_once("://").context(t("url.pattern"))?;
        let authority = rest.split('/').next().unwrap_or_default();
        let valid = match scheme {
            "file" => rest.starts_with('/'),
            "http" | "https" | "svn" | "svn+ssh" => {
                !authority.is_empty()
                    && !authority
                        .rsplit_once('@')
                        .is_some_and(|(user, _)| user.contains([':', '@']))
            }
            _ => false,
        };
        ensure!(
            valid && !url.chars().any(char::is_whitespace),
            t("url.pattern")
        );
        ensure!(
            !name.trim().is_empty()
                && !matches!(name, "." | "..")
                && !name.contains(['/', '\\', ':', '\r', '\n']),
            t("script.folderName")
        );
        let dest = self.root.join(parent).join(name);
        if let Err(e) = fs::create_dir(&dest) {
            if e.kind() == io::ErrorKind::AlreadyExists {
                bail!(t("script.destinationExists"));
            }
            return Err(e.into());
        }
        // Keep Unicode destinations out of Windows SVN's ANSI argv. Roll back only
        // the empty directory we created, never a partially populated checkout.
        if let Err(error) = self.run_in(
            &dest,
            &["checkout", "--quiet", "--", &format!("{url}@"), "."],
            None,
        ) {
            if fs::remove_dir(&dest).is_err() {
                eprintln!(
                    "{}",
                    t("script.checkoutPartial").replace("{path}", &dest.to_string_lossy())
                );
            }
            return Err(error);
        }
        Ok(format!("{}\n", dest.display()).into_bytes())
    }

    fn branch(&self, destination: &str, message: &str) -> Result<Vec<u8>> {
        let dest = destination.trim_end_matches('/');
        let suffix = dest.strip_prefix("^/").context(t("script.branchDetails"))?;
        let path = unquote(suffix)?;
        ensure!(
            !message.trim().is_empty()
                && !suffix.contains('@')
                && !suffix.chars().any(char::is_whitespace)
                && !path.split('/').any(|c| matches!(c, "" | "." | "..")),
            t("script.branchDetails")
        );
        let (parent, name) = dest.rsplit_once('/').unwrap();
        let name = unquote(name)?;
        ensure!(!name.contains('/'), t("script.branchDetails"));
        // svn copy would silently nest the branch if the destination existed.
        let list = self.xml(&["list", "--xml", "--", &format!("{parent}/@HEAD")])?;
        ensure!(
            !Document::parse(&list)?
                .descendants()
                .any(|n| n.has_tag_name("name") && n.text() == Some(&name)),
            t("script.branchExists")
        );
        let url = self.item("url", ".")?;
        self.run_in(
            &self.root,
            &[
                "copy",
                "--encoding",
                "UTF-8",
                "--file",
                "-",
                "--",
                &format!("{url}@HEAD"),
                &format!("{dest}@"),
            ],
            Some(message),
        )
    }
}
