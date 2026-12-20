//! All write tests use a private file:// repository, never the developer's WC.
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, utf8_percent_encode};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use tempfile::TempDir;

pub const FILE: &str = if cfg!(windows) {
    "-test file@3.txt"
} else {
    "-测试 文档@3.txt"
};

pub struct Repo {
    _temp: TempDir,
    pub base: PathBuf,
    pub wc: PathBuf,
    pub bin: PathBuf,
    pub url: String,
}

pub fn run(command: &mut Command) -> String {
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{command:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

pub fn create_repo(folder: &Path) -> String {
    run(Command::new("svnadmin").arg("create").arg(folder));
    const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
        .remove(b'/')
        .remove(b':')
        .remove(b'.')
        .remove(b'-')
        .remove(b'_');
    let path = folder.to_str().unwrap().replace('\\', "/");
    format!(
        "file:///{}",
        utf8_percent_encode(path.trim_start_matches('/'), ESCAPE)
    )
}

impl Repo {
    pub fn new() -> Self {
        let temp = tempfile::Builder::new()
            .prefix("winc svn @ ")
            .tempdir()
            .unwrap();
        let base = temp.path().to_path_buf();
        #[cfg(unix)]
        let base = base.canonicalize().unwrap();
        let url = create_repo(&base.join("repository"));
        let wc = base.join(if cfg!(windows) {
            "work copy"
        } else {
            "工作副本"
        });
        let repo = Self {
            _temp: temp,
            bin: svn_dir(&base),
            base,
            url,
            wc,
        };
        repo.svn_at(
            &repo.base,
            &[
                "mkdir",
                "-m",
                "init",
                &format!("{}/trunk", repo.url),
                &format!("{}/branches", repo.url),
            ],
        );
        repo.svn_at(
            &repo.base,
            &[
                "checkout",
                &format!("{}/trunk", repo.url),
                repo.wc.file_name().unwrap().to_str().unwrap(),
            ],
        );
        repo.write(FILE, "一\n二\n三\n四\n");
        repo.write("other.txt", "base\n");
        repo.svn(&["add", "--", &format!("{FILE}@"), "other.txt"]);
        repo.svn(&["commit", "-m", "initial"]);
        repo.svn(&["update"]);
        repo
    }

    pub fn write(&self, path: &str, content: &str) {
        fs::write(self.wc.join(path), content).unwrap();
    }

    pub fn svn_at(&self, folder: &Path, args: &[&str]) -> String {
        run(Command::new("svn")
            .current_dir(folder)
            .env("PATH", &self.bin)
            .arg("--non-interactive")
            .args(args))
    }

    pub fn svn(&self, args: &[&str]) -> String {
        self.svn_at(&self.wc, args)
    }
}

/// Limit test PATH to SVN and its installation directory on Windows (for DLLs).
fn svn_dir(_base: &Path) -> PathBuf {
    let binary = format!("svn{}", std::env::consts::EXE_SUFFIX);
    let svn = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .map(|dir| dir.join(&binary))
        .find(|path| path.is_file())
        .unwrap();
    #[cfg(unix)]
    {
        let bin = _base.join("only-svn");
        fs::create_dir(&bin).unwrap();
        std::os::unix::fs::symlink(svn, bin.join(binary)).unwrap();
        bin
    }
    #[cfg(windows)]
    {
        svn.parent().unwrap().to_path_buf()
    }
}
