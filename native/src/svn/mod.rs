//! Operations shared by Winc commands and the CPUI worker.
mod changes;
mod commands;
mod editor;
mod log;
mod panel;
#[cfg(test)]
mod tests;
#[cfg(windows)]
mod windows;

pub use changes::{Row, STAGED};
pub use commands::dispatch;
pub use log::Entry;
pub use panel::Backend;

use anyhow::{Context, Result, bail, ensure};
use percent_encoding::percent_decode_str;
use roxmltree::Node;
use std::collections::HashMap;
use std::env;
use std::io::Write;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

pub static STRINGS: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
    let language = env::var("SVN_PLUGIN_LANGUAGE").unwrap_or_else(|_| "auto".into());
    let locale = if language == "auto" {
        ["LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .filter_map(|name| env::var(name).ok())
            .find(|s| !s.is_empty())
            .or_else(sys_locale::get_locale)
            .unwrap_or_default()
    } else {
        language
    };
    let locale = locale.to_ascii_lowercase();
    let data = if locale.starts_with("zh") || locale.starts_with("chinese") {
        include_str!("../../../plugins/winc-svn-plugin/locales/zh-CN.json")
    } else {
        include_str!("../../../plugins/winc-svn-plugin/locales/en-US.json")
    };
    serde_json::from_str(data).expect("invalid bundled translations")
});

fn t(key: &'static str) -> &'static str {
    &STRINGS[key]
}

// A desktop can pass a locale that isn't installed on a minimal Linux system.
// In that case SVN falls back to ASCII and cannot even open a Unicode WC.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
static MISSING_LOCALE: LazyLock<bool> = LazyLock::new(|| {
    // SAFETY: the empty C string requests the environment's locale. The new
    // locale is private, never activated, and freed here on success.
    unsafe {
        let locale = libc::newlocale(libc::LC_ALL_MASK, c"".as_ptr(), std::ptr::null_mut());
        if locale.is_null() {
            return true;
        }
        libc::freelocale(locale);
        false
    }
});

fn program(name: &str) -> Result<Command> {
    let path = crate::tools::executable(name).with_context(|| {
        t("script.toolMissing").replace("{program}", &format!("{name}{}", env::consts::EXE_SUFFIX))
    })?;
    let mut command = Command::new(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000); // CREATE_NO_WINDOW
    }
    command.stdin(Stdio::null());
    Ok(command)
}

pub struct Svn {
    root: PathBuf,
}

impl Svn {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    fn run(&self, args: &[&str]) -> Result<Vec<u8>> {
        self.run_in(&self.root, args, None)
    }

    fn run_in(&self, cwd: &Path, args: &[&str], input: Option<&str>) -> Result<Vec<u8>> {
        let mut cmd = program("svn")?;
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        if *MISSING_LOCALE {
            cmd.env("LC_ALL", "C.UTF-8");
        }
        cmd.current_dir(cwd).arg("--non-interactive").args(args);
        let result = if let Some(message) = input {
            let mut child = cmd
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()?;
            let mut stdin = child.stdin.take().unwrap();
            // Drain both output pipes while sending a potentially long commit message.
            std::thread::scope(|scope| -> Result<_> {
                let writer = scope.spawn(move || stdin.write_all(message.as_bytes()));
                let output = child.wait_with_output()?;
                let written = writer.join().unwrap();
                if output.status.success() {
                    written?;
                }
                Ok(output)
            })?
        } else {
            cmd.output()?
        };
        let stderr = decode(&result.stderr);
        let error = stderr.trim();
        if !result.status.success() {
            if error.contains("E721113") {
                bail!("{}\n{error}", t("script.windowsEncoding"))
            }
            if error.is_empty() {
                bail!("svn {}: {}", args[0], result.status)
            }
            bail!("{error}")
        }
        if !error.is_empty() {
            eprintln!("{error}");
        }
        Ok(result.stdout)
    }

    fn xml(&self, args: &[&str]) -> Result<String> {
        Ok(String::from_utf8(self.run(args)?)?)
    }

    fn item(&self, field: &str, name: &str) -> Result<String> {
        let value = self.run(&["info", "--show-item", field, "--", &peg(name)])?;
        Ok(decode(&value).trim_end_matches(['\r', '\n']).into())
    }

    /// Validate user-supplied paths before they become SVN targets or editor arguments.
    pub fn local_path(&self, name: &str) -> Result<String> {
        let path = Path::new(name);
        let relative = if path.is_absolute() {
            path.strip_prefix(&self.root)
                .map_err(|_| anyhow::anyhow!(t("script.outsideProject")))?
        } else {
            path
        };
        let mut checked = self.root.clone();
        let mut local = PathBuf::new();
        for component in relative.components() {
            match component {
                Component::CurDir => continue,
                Component::Normal(part) => {
                    ensure!(!part.eq_ignore_ascii_case(".svn"), t("script.regularFile"));
                    checked.push(part);
                    ensure!(!checked.is_symlink(), t("script.regularFile"));
                    local.push(part);
                }
                _ => bail!(t("script.outsideProject")),
            }
        }
        if local.as_os_str().is_empty() {
            return Ok(".".into());
        }
        #[cfg(windows)]
        if let Some(parent) = checked.parent()
            && parent.exists()
        {
            // Directory junctions can point out of the working copy.
            ensure!(
                parent
                    .canonicalize()?
                    .starts_with(self.root.canonicalize()?),
                t("script.outsideProject")
            );
        }
        Ok(local.to_str().context(t("script.utf8Only"))?.to_owned())
    }
}

fn peg(name: &str) -> String {
    format!("./{name}@")
}

fn unquote(value: &str) -> Result<String> {
    Ok(percent_decode_str(value).decode_utf8()?.into_owned())
}

fn decode(bytes: &[u8]) -> String {
    #[cfg(windows)]
    if std::str::from_utf8(bytes).is_err()
        && let Some(text) = windows::decode(bytes)
    {
        return text;
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn child_text<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.children()
        .find(|c| c.has_tag_name(name))
        .and_then(|c| c.text())
        .unwrap_or("")
}
