//! Only the bundled Python adapter talks to SVN. Each line is one UTF-8 JSON message.
use cpui::Waker;
use serde::Deserialize;
use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::io::{self, BufRead, BufReader, Write};
use std::path::Path;
use std::process::{ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, Receiver, Sender};
use std::thread;

#[derive(Default, Deserialize)]
#[serde(default)]
pub struct Config {
    pub reuse: bool,
    pub project: String,
    pub focus: String,
    pub target: String,
    pub light: bool,
    pub strings: HashMap<String, String>,
}

impl Config {
    pub fn t(&self, key: &'static str) -> &str {
        self.strings.get(key).map(String::as_str).unwrap_or(key)
    }
    pub fn count(&self, key: &'static str, n: usize) -> String {
        self.t(key).replace("{count}", &n.to_string())
    }
    pub fn is_log(&self) -> bool {
        matches!(self.focus.as_str(), "log" | "search" | "history")
    }
}

#[derive(Deserialize)]
pub struct Reply {
    pub op: String,
    #[serde(default)]
    pub data: Value,
    pub error: Option<String>,
}

pub struct Bridge {
    pub send: Sender<Value>,
    pub events: Receiver<Reply>,
    reader: Option<BufReader<ChildStdout>>,
    inbox: Sender<Reply>,
    standalone: bool,
}

fn python() -> io::Result<Command> {
    #[cfg(not(windows))]
    return Ok(Command::new("python3"));
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Never search the open working copy for python.exe.
        let program = env::split_paths(&env::var_os("PATH").unwrap_or_default())
            .filter(|p| p.is_absolute())
            .map(|p| p.join("python.exe"))
            .find(|p| p.is_file())
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "python.exe"))?;
        let mut cmd = Command::new(program);
        cmd.creation_flags(0x08000000); // CREATE_NO_WINDOW
        Ok(cmd)
    }
}

impl Bridge {
    #[cfg(test)]
    pub fn simulated() -> (Self, Receiver<Value>) {
        let (send, requests) = mpsc::channel();
        let (inbox, events) = mpsc::channel();
        (
            Self {
                send,
                inbox,
                events,
                reader: None,
                standalone: false,
            },
            requests,
        )
    }

    pub fn start() -> io::Result<Option<(Config, Self)>> {
        let mut args = env::args_os().skip(1).peekable();
        let standalone = args.next_if(|s| s == "--info-window").is_some();
        let script = args
            .next()
            .ok_or_else(|| io::Error::other("Missing svn_ui.py"))?;
        if !Path::new(&script).is_absolute()
            || Path::new(&script).file_name() != Some("svn_ui.py".as_ref())
            || args.next().as_deref() != Some("panel".as_ref())
        {
            return Err(io::Error::other("Invalid Winc SVN command"));
        }
        if !standalone && args.peek().is_some_and(|s| s == "info") {
            launch_info()?;
            return Ok(None);
        }
        let mut child = python()?
            .args(["-I", "-B", "-X", "utf8"])
            .arg(script)
            .arg("panel")
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        let mut reader = BufReader::new(child.stdout.take().unwrap());
        let mut hello = String::new();
        if reader.read_line(&mut hello)? == 0 {
            return Err(io::Error::other(format!("SVN backend: {}", child.wait()?)));
        }
        let config: Config = serde_json::from_str(&hello)?;
        if config.reuse {
            child.wait()?;
            return Ok(None);
        }
        let mut writer = child.stdin.take().unwrap();
        let (send, requests) = mpsc::channel::<Value>();
        thread::spawn(move || {
            for request in requests {
                if writeln!(writer, "{request}").is_err() {
                    break;
                }
            }
            drop(writer);
            let _ = child.wait();
        });
        let (inbox, events) = mpsc::channel();
        Ok(Some((
            config,
            Bridge {
                send,
                events,
                reader: Some(reader),
                inbox,
                standalone,
            },
        )))
    }

    pub fn listen(&mut self, wake: Waker) {
        let Some(reader) = self.reader.take() else {
            return;
        };
        if self.standalone {
            // The backend responded and CPUI has opened the main window.
            let _ = writeln!(io::stdout(), "ready");
        }
        let inbox = self.inbox.clone();
        thread::spawn(move || {
            for line in reader.lines() {
                let Ok(line) = line else {
                    break;
                };
                let Ok(reply) = serde_json::from_str(&line) else {
                    break;
                };
                if inbox.send(reply).is_err() {
                    return;
                }
                wake.wake();
            }
            let _ = inbox.send(Reply {
                op: "offline".into(),
                data: Value::Null,
                error: None,
            });
            wake.wake();
        });
    }
}

/// Winc treats another click on a running status button as Stop. Finish the
/// launcher once the window is ready, or once an existing window was signalled.
fn launch_info() -> io::Result<()> {
    let mut window = Command::new(env::current_exe()?)
        .arg("--info-window")
        .args(env::args_os().skip(1))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut ready = String::new();
    BufReader::new(window.stdout.take().unwrap()).read_line(&mut ready)?;
    if ready.trim() == "ready" || window.wait()?.success() {
        return Ok(());
    }
    Err(io::Error::other(
        "Could not open SVN information. Check Python and the graphical desktop.",
    ))
}

/// A log window has its own lifetime and can be focused again by Winc.
pub fn history(target: Option<&str>) -> io::Result<()> {
    let mut cmd = Command::new(env::current_exe()?);
    let mut args = env::args_os().skip(1);
    cmd.args(args.by_ref().take(2));
    args.next(); // replace the staging window's focus argument
    if let Some(path) = target {
        cmd.args(["history", path]);
    } else {
        cmd.arg("log");
    }
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
