"""Materialize the sample project in a disposable directory."""
from pathlib import Path
import shutil

def copy_sample(source: Path, destination: Path) -> None:
    shutil.copytree(source, destination)
    for name in ("Cargo.toml", "Cargo.lock"):
        template = destination / (name + ".in")
        if template.exists():
            template.rename(destination / name)
