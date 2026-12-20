"""Build a platform-specific SVN plugin and verify the archive produced by Winc."""
import argparse
import json
import os
from pathlib import Path
import runpy
import shutil
import subprocess
import sys
import tempfile
from zipfile import ZipFile


ROOT = Path(__file__).resolve().parents[1]
PLUGIN = ROOT / "plugins" / "winc-svn-plugin"
NATIVE = ROOT / "native"
PROGRAM = "winc-svn-ui"
CLI = runpy.run_path(str(PLUGIN / "svn_ui.py"))["executable"]("winc")


def notices(packages):
    """Keep each distinct upstream license and notice once, with the package list."""
    lines = ["", "Third-party components of winc-svn-ui", ""]
    texts = {}
    for package in sorted(packages, key=lambda p: (p["name"], p["version"])):
        if package["source"] is None:
            continue
        label = package["name"] + " " + package["version"]
        lines.append(f'{label} ({package["license"]})  ' + ", ".join(package["authors"]))
        directory = Path(package["manifest_path"]).parent
        for path in sorted(directory.iterdir()):
            if path.is_file() and path.name.upper().startswith(("LICENSE", "LICENCE", "NOTICE", "COPYING")):
                body = path.read_text(encoding="utf-8").strip()
                texts.setdefault(body, []).append(label)
    for body, labels in texts.items():
        lines.extend(["", " / ".join(labels), "", body])
    return "\n".join(lines) + "\n"


def build(destination, universal=False):
    system = {"darwin": "macos", "linux": "linux", "win32": "windows"}[sys.platform]
    host = next(line.split()[1] for line in subprocess.check_output(
        ["rustc", "-vV"], text=True).splitlines() if line.startswith("host:"))
    architecture = {"aarch64": "arm64", "x86_64": "x64"}[host.split("-")[0]]
    targets = [host]
    if universal:
        if system != "macos":
            raise ValueError("--universal is only available on macOS")
        architecture = "universal"
        targets = ["aarch64-apple-darwin", "x86_64-apple-darwin"]
    env = os.environ.copy()
    if system == "macos":
        env["MACOSX_DEPLOYMENT_TARGET"] = "13.0"
    name = PROGRAM + (".exe" if os.name == "nt" else "")
    packages, programs = {}, []
    for target in targets:
        args = ["cargo", "build", "--release", "--locked"]
        if host != target:
            args += ["--target", target]
        subprocess.run(args, cwd=NATIVE, env=env, check=True)
        data = json.loads(subprocess.check_output([
            "cargo", "metadata", "--format-version=1", "--locked", "--filter-platform", target
        ], cwd=NATIVE))
        packages.update({pkg["id"]: pkg for pkg in data["packages"]})
        folder = Path(data["target_directory"])
        programs.append((folder / target if host != target else folder) / "release" / name)

    manifest = json.loads((PLUGIN / "plugin.json").read_text(encoding="utf-8"))
    version = manifest["version"]
    assert next(p for p in packages.values() if p["name"] == PROGRAM)["version"] == version
    archive_name = f"winc-svn-plugin-{version}-{system}-{architecture}.zip"
    destination.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="winc-svn-build-") as tmp:
        staged = Path(tmp) / "plugin"
        shutil.copytree(PLUGIN, staged, ignore=shutil.ignore_patterns("__pycache__", "*.pyc", ".DS_Store"))
        binary = staged / "bin" / name
        binary.parent.mkdir()
        if universal:
            subprocess.run(["lipo", "-create", *programs, "-output", binary], check=True)
        else:
            shutil.copy2(programs[0], binary)
        if system == "macos":
            subprocess.run(["codesign", "--force", "--sign", "-", binary], check=True)
            subprocess.run(["codesign", "--verify", "--all-architectures", binary], check=True)
        # Source users install the helper on PATH. ZIPs pin both commands and grants to the bundled file.
        ui = manifest["contributes"]
        commands = ui["commands"] + [i["discover"]["command"] for i in ui["inputs"] if "discover" in i]
        for item in manifest["permissions"] + commands:
            if item["command"] == PROGRAM:
                item["command"] = "${plugin:dir}/bin/" + name
                if "requires" in item:
                    item["requires"] = [r for r in item["requires"] if r["program"] != PROGRAM]
            elif isinstance(item["command"], dict):
                item["command"] = item["command"].get(system, item["command"]["default"])
        used = {item["command"] for item in commands}
        manifest["permissions"] = [grant for grant in manifest["permissions"] if grant["command"] in used]
        ui["keybindings"] = [binding for binding in ui["keybindings"] if system in binding.pop("platforms")]
        manifest["platforms"] = [system]
        (staged / "plugin.json").write_text(json.dumps(manifest, ensure_ascii=False, indent=2)+"\n", encoding="utf-8")
        with (staged / "LICENSE").open("a", encoding="utf-8") as license_file:
            license_file.write(notices(packages.values()))
        package = Path(tmp) / archive_name
        subprocess.run([CLI, "plugin", "check", staged], check=True)
        subprocess.run([CLI, "plugin", "pack", staged, "-o", package], check=True)
        with ZipFile(package) as archive:
            files = {p.relative_to(staged).as_posix(): p for p in staged.rglob("*") if p.is_file()}
            assert sorted(archive.namelist()) == sorted(files), archive.namelist()
            for relative, source in files.items():
                assert archive.read(relative) == source.read_bytes(), relative
            if system != "windows":
                assert archive.getinfo("bin/"+name).external_attr >> 16 & 0o111
            print(f"Verified {len(files)} packaged files")
        shutil.copyfile(package, destination / archive_name)
    return destination / archive_name


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--universal", action="store_true")
    parser.add_argument("--output", type=Path, default=ROOT / "dist")
    args = parser.parse_args()
    print(build(args.output, args.universal))
