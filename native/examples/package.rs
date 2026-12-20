//! Build the native helper, pin Winc's permissions to it and verify the final archive.
#[path = "../src/tools.rs"]
mod tools;

use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use zip::ZipArchive;

const PROGRAM: &str = env!("CARGO_PKG_NAME");
const VERSION: &str = env!("CARGO_PKG_VERSION");
const SYSTEM: &str = env::consts::OS;

fn run(cmd: &mut Command) -> Result<()> {
    let status = cmd.status().with_context(|| format!("Starting {cmd:?}"))?;
    ensure!(status.success(), "{cmd:?}: {status}");
    Ok(())
}

fn manifest(mut plugin: Value, binary: &str) -> Value {
    assert_eq!(plugin["version"], VERSION);
    plugin["platforms"] = json!([SYSTEM]);
    plugin["requires"]
        .as_array_mut()
        .unwrap()
        .retain(|r| r["program"] != PROGRAM);
    let pinned = format!("${{plugin:dir}}/bin/{binary}");
    let pin = |item: &mut Value| {
        if item["command"] == PROGRAM {
            item["command"] = json!(pinned);
        }
    };
    for permission in plugin["permissions"].as_array_mut().unwrap() {
        pin(permission);
    }
    let ui = &mut plugin["contributes"];
    for input in ui["inputs"].as_array_mut().unwrap() {
        if let Some(discover) = input.get_mut("discover") {
            pin(&mut discover["command"]);
        }
    }
    for command in ui["commands"].as_array_mut().unwrap() {
        pin(command);
    }
    ui["keybindings"]
        .as_array_mut()
        .unwrap()
        .retain_mut(|binding| {
            let systems = binding
                .as_object_mut()
                .unwrap()
                .remove("platforms")
                .unwrap();
            systems.as_array().unwrap().contains(&json!(SYSTEM))
        });
    plugin
}

fn notices(packages: BTreeMap<String, Value>, file: &Path) -> Result<()> {
    let mut license = File::options().append(true).open(file)?;
    writeln!(license, "\nThird-party components of {PROGRAM}\n")?;
    let mut texts: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for (label, package) in packages {
        let authors = package["authors"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        writeln!(
            license,
            "{label} ({})  {authors}",
            package["license"].as_str().unwrap_or_default()
        )?;
        let directory = Path::new(package["manifest_path"].as_str().unwrap())
            .parent()
            .unwrap();
        for path in directory.read_dir()? {
            let path = path?.path();
            let name = path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_ascii_uppercase();
            if path.is_file()
                && ["LICENSE", "LICENCE", "NOTICE", "COPYING"]
                    .iter()
                    .any(|p| name.starts_with(p))
            {
                let body = fs::read_to_string(path)?;
                texts
                    .entry(body.trim().to_owned())
                    .or_default()
                    .insert(label.clone());
            }
        }
    }
    for (text, labels) in texts {
        writeln!(
            license,
            "\n{}\n\n{text}",
            labels.into_iter().collect::<Vec<_>>().join(" / ")
        )?;
    }
    Ok(())
}

fn build(
    native: &Path,
    target: &str,
    host: &str,
    binary: &str,
    packages: &mut BTreeMap<String, Value>,
) -> Result<PathBuf> {
    let mut cmd = Command::new(env!("CARGO"));
    cmd.current_dir(native)
        .args(["build", "--release", "--locked", "--bin", PROGRAM]);
    if SYSTEM == "macos" {
        cmd.env("MACOSX_DEPLOYMENT_TARGET", "13.0");
    }
    if target != host {
        cmd.args(["--target", target]);
    }
    run(&mut cmd)?;
    let metadata = Command::new(env!("CARGO"))
        .current_dir(native)
        .args([
            "metadata",
            "--format-version=1",
            "--locked",
            "--filter-platform",
            target,
        ])
        .output()?;
    ensure!(
        metadata.status.success(),
        "{}",
        String::from_utf8_lossy(&metadata.stderr)
    );
    let data: Value = serde_json::from_slice(&metadata.stdout)?;
    for package in data["packages"].as_array().unwrap() {
        if !package["source"].is_null() {
            let label = format!(
                "{} {}",
                package["name"].as_str().unwrap(),
                package["version"].as_str().unwrap()
            );
            packages.insert(label, package.clone());
        }
    }
    let mut folder = PathBuf::from(data["target_directory"].as_str().unwrap());
    if target != host {
        folder.push(target);
    }
    Ok(folder.join("release").join(binary))
}

fn main() -> Result<()> {
    let native = Path::new(env!("CARGO_MANIFEST_DIR"));
    let root = native.parent().unwrap();
    let plugin = root.join("plugins/winc-svn-plugin");
    let winc = tools::executable("winc").context("Missing winc CLI on PATH")?;
    let mut output = root.join("dist");
    let mut universal = false;
    let mut cli = env::args().skip(1);
    while let Some(arg) = cli.next() {
        match arg.as_str() {
            "--universal" if SYSTEM == "macos" => universal = true,
            "--output" => output = cli.next().context("Missing output directory")?.into(),
            _ => bail!("Unsupported option: {arg}"),
        }
    }
    run(Command::new(&winc).arg("--version"))?;
    run(Command::new(&winc).args(["plugin", "check"]).arg(root))?;
    let rust = String::from_utf8(Command::new("rustc").arg("-vV").output()?.stdout)?;
    let host = rust
        .lines()
        .find_map(|l| l.strip_prefix("host: "))
        .context("missing Rust host")?;
    let arch = match (universal, env::consts::ARCH) {
        (true, _) => "universal",
        (_, "aarch64") => "arm64",
        (_, "x86_64") => "x64",
        _ => bail!("Unsupported architecture"),
    };
    let name = format!("winc-svn-plugin-{VERSION}-{SYSTEM}-{arch}.zip");
    let binary = format!("{PROGRAM}{}", env::consts::EXE_SUFFIX);
    let temp = tempfile::tempdir()?;
    let staged = temp.path().join("plugin");
    let exe = staged.join("bin").join(&binary);
    fs::create_dir_all(staged.join("bin"))?;
    fs::create_dir(staged.join("locales"))?;
    let mut packages = BTreeMap::new();
    if universal {
        let arm = build(native, "aarch64-apple-darwin", host, &binary, &mut packages)?;
        let intel = build(native, "x86_64-apple-darwin", host, &binary, &mut packages)?;
        run(Command::new("lipo")
            .arg("-create")
            .arg(arm)
            .arg(intel)
            .arg("-output")
            .arg(&exe))?;
    } else {
        fs::copy(build(native, host, host, &binary, &mut packages)?, &exe)?;
    }
    if SYSTEM == "macos" {
        run(Command::new("codesign")
            .args(["--force", "--sign", "-"])
            .arg(&exe))?;
        run(Command::new("codesign")
            .args(["--verify", "--all-architectures", "--strict"])
            .arg(&exe))?;
    }
    let mut files = vec![
        "README.md",
        "README.zh-CN.md",
        "LICENSE",
        "CHANGELOG.md",
        "locales/en-US.json",
        "locales/zh-CN.json",
    ];
    for file in &files {
        fs::copy(plugin.join(file), staged.join(file))?;
    }
    notices(packages, &staged.join("LICENSE"))?;
    let source = serde_json::from_slice(&fs::read(plugin.join("plugin.json"))?)?;
    let mut json = serde_json::to_vec_pretty(&manifest(source, &binary))?;
    json.push(b'\n');
    fs::write(staged.join("plugin.json"), json)?;
    let package = temp.path().join(&name);
    run(Command::new(&winc).args(["plugin", "check"]).arg(&staged))?;
    run(Command::new(&winc)
        .args(["plugin", "pack"])
        .arg(&staged)
        .arg("-o")
        .arg(&package))?;
    let mut archive = ZipArchive::new(File::open(&package)?)?;
    let helper = format!("bin/{binary}");
    files.extend(["plugin.json", &helper]);
    ensure!(archive.len() == files.len(), "Unexpected archive entries");
    for file in &files {
        let mut data = Vec::new();
        let mut entry = archive.by_name(file)?;
        entry.read_to_end(&mut data)?;
        ensure!(
            data == fs::read(staged.join(file))?,
            "Archive mismatch: {file}"
        );
        if *file == helper && SYSTEM != "windows" {
            ensure!(
                entry.unix_mode().unwrap_or(0) & 0o111 != 0,
                "Missing executable bit"
            );
        }
    }
    fs::create_dir_all(&output)?;
    let dest = output.join(&name);
    fs::copy(&package, &dest)?;
    println!(
        "Verified {} packaged files in {}",
        files.len(),
        dest.display()
    );
    Ok(())
}
