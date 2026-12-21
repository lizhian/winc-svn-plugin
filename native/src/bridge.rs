//! CPUI communicates with the SVN worker through in-process channels.
use crate::svn::{Backend, STRINGS, Svn};
use anyhow::{Result, bail, ensure};
use cpui::Waker;
use serde_json::Value;
use std::collections::HashMap;
use std::env;
use std::fs::{self, File, OpenOptions};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::thread;
use std::time::Duration;

#[derive(Default)]
pub struct Config {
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

pub struct Reply {
    pub op: String,
    pub data: Value,
    pub error: Option<String>,
}

#[derive(Clone)]
struct Replies {
    inbox: Sender<Reply>,
    wake: Waker,
}

impl Replies {
    fn send(&self, op: &str, result: Result<Value>) {
        let (data, error) = match result {
            Ok(value) => (value, None),
            Err(error) => (Value::Null, Some(error.to_string())),
        };
        if self
            .inbox
            .send(Reply {
                op: op.into(),
                data,
                error,
            })
            .is_ok()
        {
            self.wake.wake();
        }
    }
}

/// One owner per working copy, screen and history target. Windows locks the
/// entire file, so keep the single-byte focus signal separate from the lock.
pub(super) struct Session {
    lock: File,
    signal: File,
}

impl Drop for Session {
    fn drop(&mut self) {
        // A concurrent fork may briefly keep a copy of the descriptor until exec.
        // Release ownership now rather than waiting for the last descriptor to close.
        let _ = self.lock.unlock();
    }
}

impl Session {
    pub(super) fn open(root: &Path, focus: &str, target: &str) -> Result<Option<Self>> {
        let builder = fs::DirBuilder::new();
        #[cfg(unix)]
        let (builder, folder) = {
            use std::os::unix::fs::DirBuilderExt;
            let mut builder = builder;
            builder.mode(0o700);
            // SAFETY: getuid has no preconditions.
            (
                builder,
                env::temp_dir().join(format!("winc-svn-panel-{}", unsafe { libc::getuid() })),
            )
        };
        #[cfg(windows)]
        let folder = env::temp_dir().join("winc-svn-panel-local");
        if let Err(e) = builder.create(&folder)
            && e.kind() != io::ErrorKind::AlreadyExists
        {
            return Err(e.into());
        }
        let meta = folder.symlink_metadata()?;
        ensure!(meta.is_dir(), "Invalid window lock directory");
        let mut options = OpenOptions::new();
        options.read(true).write(true).create(true).truncate(false);
        #[cfg(unix)]
        {
            use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
            // SAFETY: getuid has no preconditions.
            ensure!(
                meta.uid() == unsafe { libc::getuid() } && meta.mode() & 0o077 == 0,
                "Unsafe window lock directory"
            );
            options.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let kind = match focus {
            "info" => "info",
            "log" | "search" | "history" => "log",
            _ => "stage",
        };
        let mut key = DefaultHasher::new();
        let root = root.to_string_lossy();
        if cfg!(windows) {
            (root.to_lowercase(), kind, target.to_lowercase()).hash(&mut key);
        } else {
            (root, kind, target).hash(&mut key);
        }
        let path = folder.join(format!("{:016x}", key.finish()));
        let lock = options.open(path.with_extension("lock"))?;
        let mut signal = options.open(path.with_extension("focus"))?;
        match lock.try_lock() {
            Ok(()) => {
                signal.set_len(0)?;
                Ok(Some(Self { lock, signal }))
            }
            Err(fs::TryLockError::WouldBlock) => {
                signal.write_all(if matches!(focus, "commit" | "search") {
                    b"K"
                } else {
                    b"0"
                })?;
                Ok(None)
            }
            Err(fs::TryLockError::Error(e)) => Err(e.into()),
        }
    }

    pub(super) fn focus(&mut self) -> io::Result<Option<bool>> {
        self.signal.rewind()?;
        let mut key = [0];
        if self.signal.read(&mut key)? == 0 {
            return Ok(None);
        }
        self.signal.set_len(0)?;
        Ok(Some(key[0] == b'K'))
    }
}

struct Worker {
    backend: Backend,
    session: Session,
    requests: Receiver<Value>,
    inbox: Sender<Reply>,
}

pub struct Bridge {
    pub send: Sender<Value>,
    pub events: Receiver<Reply>,
    worker: Option<Worker>,
}

impl Bridge {
    #[cfg(test)]
    pub fn simulated() -> (Self, Receiver<Value>) {
        let (send, requests) = mpsc::channel();
        let (_, events) = mpsc::channel();
        (
            Self {
                send,
                events,
                worker: None,
            },
            requests,
        )
    }

    pub fn start(
        svn: Svn,
        root: &Path,
        args: &[&str],
        standalone: bool,
    ) -> Result<Option<(Config, Self)>> {
        let (focus, target) = match args {
            [focus @ ("info" | "log" | "search" | "files" | "commit")] => (*focus, ".".into()),
            ["history", file] => ("history", svn.local_path(file)?),
            _ => bail!("Invalid SVN window"),
        };
        if !standalone {
            launch_window(args)?;
            return Ok(None);
        }
        let Some(session) = Session::open(root, focus, &target)? else {
            return Ok(None);
        };
        let cfg = Config {
            project: root
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            focus: focus.into(),
            target: target.clone(),
            light: env::var("SVN_PANEL_THEME").as_deref() == Ok("light"),
            strings: STRINGS.clone(),
        };
        let limit = env::var("SVN_PANEL_LOG_LIMIT")
            .ok()
            .and_then(|n| n.parse().ok())
            .unwrap_or(50usize)
            .clamp(1, 500);
        let (send, requests) = mpsc::channel();
        let (inbox, events) = mpsc::channel();
        let worker = Worker {
            backend: Backend::new(svn, target, limit),
            session,
            requests,
            inbox,
        };
        Ok(Some((
            cfg,
            Self {
                send,
                events,
                worker: Some(worker),
            },
        )))
    }

    pub fn listen(&mut self, wake: Waker) {
        let Some(worker) = self.worker.take() else {
            return;
        };
        // CPUI has opened the main window. The launcher can now return to Winc.
        let _ = writeln!(io::stdout(), "ready");
        thread::spawn(move || worker.listen(wake));
    }
}

impl Worker {
    fn listen(self, wake: Waker) {
        let Self {
            mut backend,
            mut session,
            requests,
            inbox,
            ..
        } = self;
        let replies = Replies { inbox, wake };
        let events = replies.clone();
        let (jobs, queue) = mpsc::channel::<(Value, Arc<AtomicBool>)>();
        thread::spawn(move || {
            for (request, cancel) in queue {
                let op = request["op"].as_str().unwrap().to_owned();
                events.send(&op, backend.handle(request, &cancel));
            }
        });
        let mut cancel = Arc::new(AtomicBool::new(false));
        loop {
            match requests.recv_timeout(Duration::from_millis(200)) {
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    if let Ok(Some(edit)) = session.focus() {
                        replies.send("focus", Ok(edit.into()));
                    }
                }
                Ok(request) => match request["op"].as_str().unwrap() {
                    "cancel" => cancel.store(true, Ordering::Relaxed),
                    "open" | "compare" | "merge" => {
                        let replies = replies.clone();
                        thread::spawn(move || {
                            let op = request["op"].as_str().unwrap();
                            replies.send(op, editor(op, request["path"].as_str().unwrap()));
                        });
                    }
                    op => {
                        if op == "log" {
                            cancel = Arc::new(AtomicBool::new(false));
                        }
                        if jobs.send((request, cancel.clone())).is_err() {
                            replies.send("offline", Ok(Value::Null));
                            break;
                        }
                    }
                },
            }
        }
        cancel.store(true, Ordering::Relaxed);
    }
}

/// Run editor actions independently so the temporary diff can outlive the panel.
fn editor(op: &str, path: &str) -> Result<Value> {
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(["svn", op, path]);
    if op == "compare" {
        cmd.arg("BASE");
    }
    let result = cmd.output()?;
    ensure!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr).trim()
    );
    Ok(Value::Null)
}

#[cfg(windows)]
fn prevent_stdio_inheritance() -> io::Result<()> {
    use windows_sys::Win32::{
        Foundation::{HANDLE_FLAG_INHERIT, INVALID_HANDLE_VALUE, SetHandleInformation},
        System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE},
    };
    // Redirecting the child's stdio alone still lets CreateProcess inherit
    // Winc's original pipe handles alongside the private readiness pipe.
    for stream in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // SAFETY: these are borrowed process handles. Leave absent streams alone.
        let handle = unsafe { GetStdHandle(stream) };
        if handle.is_null() || handle == INVALID_HANDLE_VALUE {
            continue;
        }
        // SAFETY: only clear the inheritance flag, without closing the stream.
        if unsafe { SetHandleInformation(handle, HANDLE_FLAG_INHERIT, 0) } == 0 {
            return Err(io::Error::last_os_error());
        }
    }
    Ok(())
}

fn window_command() -> io::Result<Command> {
    #[cfg(windows)]
    prevent_stdio_inheritance()?;
    let mut cmd = Command::new(env::current_exe()?);
    cmd.args(["--window", "svn", "panel"]).stdin(Stdio::null());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // The host may clean up its command's entire process group on exit.
        cmd.process_group(0);
    }
    Ok(cmd)
}

/// Winc stops a running command on a second click or timeout. Only the
/// short-lived launcher owns Winc's pipes, never the window or its SVN jobs.
fn launch_window(args: &[&str]) -> io::Result<()> {
    let mut window = window_command()?
        .args(args)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let mut pipe = BufReader::new(window.stdout.take().unwrap());
    let mut reply = String::new();
    pipe.read_line(&mut reply)?;
    if reply.trim_end() == "ready" {
        return Ok(());
    }
    // A reused window exits successfully without writing a readiness message.
    // Drain any multiline startup error before waiting for the child to exit.
    pipe.read_to_string(&mut reply)?;
    let status = window.wait()?;
    if status.success() {
        return Ok(());
    }
    let reason = reply
        .strip_prefix("error ")
        .map_or_else(|| status.to_string(), |s| s.trim_end().to_owned());
    Err(io::Error::other(format!(
        "{} {reason}",
        STRINGS["ui.launchFailed"]
    )))
}

pub fn history(target: Option<&str>) -> io::Result<()> {
    let mut cmd = window_command()?;
    if let Some(path) = target {
        cmd.args(["history", path]);
    } else {
        cmd.arg("log");
    }
    let mut child = cmd.stdout(Stdio::null()).spawn()?;
    thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}
