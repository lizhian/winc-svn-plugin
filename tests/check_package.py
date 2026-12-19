"""Exercise the actual Winc CLI and verify every file in its output."""
from pathlib import Path
import runpy
import subprocess
import tempfile
from zipfile import ZipFile


root = Path(__file__).resolve().parents[1]
plugin = root / "plugins" / "winc-svn-plugin"
cli = runpy.run_path(str(plugin / "svn_ui.py"))["executable"]("winc")
print(f"Checking with {cli}", flush=True)
subprocess.run([cli, "--version"], check=True)
subprocess.run([cli, "plugin", "check", root], check=True)
with tempfile.TemporaryDirectory() as temp:
    package = Path(temp) / "plugin.zip"
    subprocess.run([cli, "plugin", "pack", plugin, "-o", package], check=True)
    with ZipFile(package) as archive:
        files = {p.relative_to(plugin).as_posix(): p.read_bytes()
                 for p in plugin.rglob("*") if p.is_file() and "__pycache__" not in p.parts}
        assert sorted(archive.namelist()) == sorted(files), archive.namelist()
        for name, data in files.items():
            assert archive.read(name) == data, name
        print(f"Verified {len(files)} packaged files")
