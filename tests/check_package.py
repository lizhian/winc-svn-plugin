"""Build the native frontend and validate both source and installed manifests."""
import json
from pathlib import Path
import runpy
import subprocess
import sys
from zipfile import ZipFile


root = Path(__file__).resolve().parents[1]
builder = runpy.run_path(str(root / "scripts" / "package.py"))
cli = builder["CLI"]
subprocess.run([cli, "--version"], check=True)
subprocess.run([cli, "plugin", "check", root], check=True)
package = builder["build"](root / "dist", universal=sys.platform == "darwin")
with ZipFile(package) as archive:
    manifest = json.loads(archive.read("plugin.json"))
    system, = manifest["platforms"]
    source = json.loads((builder["PLUGIN"] / "plugin.json").read_text(encoding="utf-8"))
    ui = manifest["contributes"]
    assert ui["keybindings"] == [
        {k: v for k, v in binding.items() if k != "platforms"}
        for binding in source["contributes"]["keybindings"] if system in binding["platforms"]
    ]
    native = "${plugin:dir}/bin/winc-svn-ui" + (".exe" if system == "windows" else "")
    for cmd in ui["commands"]:
        assert all(r["program"] != "winc-svn-ui" for r in cmd.get("requires", []))
    assert {cmd["id"] for cmd in ui["commands"] if cmd["command"] == native} == {
        "open-panel", "focus-commit", "log", "log-search", "history", "info"
    }
    assert {p["command"] for p in manifest["permissions"]} == {
        native, "svn", "python" if system == "windows" else "python3"
    }
    assert "cpui 0.4.0" in archive.read("LICENSE").decode("utf-8")
    print(package)
