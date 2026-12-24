#!/usr/bin/env python3
"""Build and package the three Patchwork client crates for one Unix target."""
import argparse
import gzip
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

PUBLIC = Path(__file__).resolve().parents[2]
CRATES = ("product-os-patchwork", "product-os-vcs-client", "product-os-patchwork-mcp")


def run(args, **kwargs):
    return subprocess.check_output(args, text=True, **kwargs)


def digest(path):
    h = hashlib.sha256()
    with path.open("rb") as stream:
        for chunk in iter(lambda: stream.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def archive(directory, name, destination):
    # Normalize archive metadata so identical inputs produce identical archives.
    with destination.open("wb") as raw, gzip.GzipFile(
        filename="", mode="wb", fileobj=raw, mtime=0
    ) as zipped, tarfile.open(fileobj=zipped, mode="w|", format=tarfile.PAX_FORMAT) as tar:
        for path in sorted(directory.rglob("*")):
            if not path.is_file():
                continue
            info = tarfile.TarInfo(str(Path(name) / path.relative_to(directory)))
            info.size = path.stat().st_size
            info.mode = 0o755 if path.stat().st_mode & 0o111 else 0o644
            info.mtime = info.uid = info.gid = 0
            with path.open("rb") as source:
                tar.addfile(info, source)


def crate_dir(crate, args):
    return (PUBLIC if crate == "product-os-vcs-client" else args.patchwork_root) / crate


def cargo_args(command, crate, args):
    result = ["cargo", command, "--locked", "--manifest-path", str(crate_dir(crate, args) / "Cargo.toml")]
    if args.offline:
        result.append("--offline")
    return result


def dependency_notices(args, target, destination):
    packages = {}
    for crate in CRATES:
        metadata = json.loads(run(cargo_args("metadata", crate, args) + [
            "--format-version", "1", "--filter-platform", target
        ]))
        nodes = {node["id"]: node for node in metadata["resolve"]["nodes"]}
        entries = {package["id"]: package for package in metadata["packages"]}
        pending = [metadata["resolve"]["root"]]
        seen = set()
        while pending:
            ident = pending.pop()
            if ident in seen:
                continue
            seen.add(ident)
            package = entries[ident]
            if package["source"]:
                packages[ident] = package
            for dep in nodes[ident]["deps"]:
                if any(kind["kind"] != "dev" for kind in dep["dep_kinds"]):
                    pending.append(dep["pkg"])
    inventory = []
    destination.mkdir(parents=True)
    for ident, package in sorted(packages.items()):
        root = Path(package["manifest_path"]).parent
        suffix = hashlib.sha256(ident.encode()).hexdigest()[:10]
        label = f'{package["name"]}-{package["version"]}-{suffix}'
        candidates = {p for p in root.iterdir() if p.is_file() and
                      p.name.upper().startswith(("LICENSE", "COPYING", "NOTICE", "COPYRIGHT"))}
        if package.get("license_file"):
            candidates.add(root / package["license_file"])
        files = []
        for path in sorted(candidates):
            if not path.is_file() or path.stat().st_size > 2 * 1024 * 1024:
                continue
            output = destination / label / path.name
            output.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, output)
            files.append(path.name)
        inventory.append({"name": package["name"], "version": package["version"],
                          "license": package["license"], "notice_files": files})
    (destination / "inventory.json").write_text(json.dumps(inventory, indent=2) + "\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--target", help="Rust target triple, defaults to the host")
    parser.add_argument("--target-dir", type=Path, help="Cargo build directory")
    parser.add_argument("--offline", action="store_true")
    parser.add_argument("--patchwork-root", type=Path, default=Path(os.environ.get("PATCHWORK_REPO", PUBLIC.parent / "public-solutions" / "patchwork")), help="Standalone Patchwork checkout")
    args = parser.parse_args()
    args.patchwork_root = args.patchwork_root.resolve()
    host = next(line.split(": ", 1)[1] for line in run(["rustc", "-vV"]).splitlines()
                if line.startswith("host: "))
    target = args.target or host
    if not any(part in target for part in ("apple-darwin", "linux")):
        parser.error("release bundles currently support macOS and Linux")
    env = os.environ.copy()
    target_dir = (args.target_dir or PUBLIC / "product-os-vcs-client" / "target").resolve()
    env["CARGO_TARGET_DIR"] = str(target_dir)
    for crate in CRATES:
        command = cargo_args("build", crate, args) + ["--release", "--bins"]
        if args.target:
            command += ["--target", target]
        subprocess.run(command, check=True, env=env)
    binaries = target_dir / (target if args.target else "") / "release"
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=True)
    version = json.loads(run(cargo_args("metadata", CRATES[1], args) + [
        "--format-version", "1", "--no-deps"
    ]))["packages"][0]["version"]
    name = f"product-os-vcs-{version}-{target}"
    with tempfile.TemporaryDirectory(prefix="package-", dir=output) as temporary:
        temporary = Path(temporary)
        bundle = temporary / "bundle"
        for relative, executable in {
            "bin/patchwork": "patchwork", "bin/pw": "pw", "bin/patchwork-mcp": "patchwork-mcp",
            "libexec/product-os-vcs/git": "git", "libexec/product-os-vcs/vcs-client": "vcs-client",
        }.items():
            dest = bundle / relative
            dest.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(binaries / executable, dest)
            dest.chmod(0o755)
        for crate in CRATES:
            dest = bundle / "licenses" / crate
            dest.mkdir(parents=True)
            shutil.copyfile(crate_dir(crate, args) / "LICENSE", dest / "LICENSE")
        dependency_notices(args, target, bundle / "licenses" / "dependencies")
        for document in ("README.md", "RELEASE.md", "COMPATIBILITY.md", "VERIFICATION.md"):
            shutil.copyfile(PUBLIC / CRATES[1] / document, bundle / document)
        shutil.copyfile(crate_dir(CRATES[0], args) / "SUPPORT.md", bundle / "SUPPORT.md")
        shutil.copyfile(crate_dir(CRATES[2], args) / "README.md", bundle / "MCP-README.md")
        for document, old, new in (
            ("README.md", "https://github.com/eremyjay/product-os-patchwork/tree/main/product-os-patchwork-mcp", "MCP-README.md"),
            ("VERIFICATION.md", "https://github.com/eremyjay/product-os-patchwork/blob/main/product-os-patchwork/SUPPORT.md", "SUPPORT.md"),
        ):
            path = bundle / document
            path.write_text(path.read_text().replace(old, new))
        (bundle / "scripts").mkdir()
        for script in ("benchmark-status.py", "release-smoke.sh"):
            shutil.copyfile(PUBLIC / CRATES[1] / "scripts" / script, bundle / "scripts" / script)
        manifest = {"version": version, "target": target,
                    "rustc": run(["rustc", "-vV"]).strip(),
                    "files": {str(p.relative_to(bundle)): digest(p)
                              for p in sorted(bundle.rglob("*")) if p.is_file()}}
        (bundle / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        source = temporary / "source"
        for crate in CRATES:
            listing = run(cargo_args("package", crate, args) + ["--list", "--allow-dirty"])
            for entry in listing.splitlines():
                if entry in ("Cargo.toml.orig", ".cargo_vcs_info.json"):
                    continue
                relative = Path(entry)
                if relative.is_absolute() or ".." in relative.parts:
                    raise ValueError(f"unsafe package path: {entry}")
                if entry == "Cargo.lock" and crate != "product-os-vcs-client":
                    continue  # The workspace lockfile is copied at the archive root.
                original = crate_dir(crate, args) / relative
                if not original.is_file() or original.is_symlink():
                    raise ValueError(f"unsupported package entry: {original}")
                dest = source / crate / relative
                dest.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(original, dest)
        for filename in ("Cargo.toml", "Cargo.lock", "README.md", ".cargo/config.toml"):
            destination = source / filename
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(args.patchwork_root / filename, destination)
        shutil.copyfile(PUBLIC / CRATES[1] / "RELEASE.md", source / "RELEASE.md")
        archives = []
        for folder, label in ((bundle, name), (source, f"{name}-source")):
            filename = f"{label}.tar.gz"
            archive(folder, label, temporary / filename)
            archives.append(filename)
        sums = "".join(f"{digest(temporary / f)}  {f}\n" for f in archives)
        (temporary / "SHA256SUMS").write_text(sums)
        for filename in [*archives, "SHA256SUMS"]:
            os.replace(temporary / filename, output / filename)
    print(output / f"{name}.tar.gz")


if __name__ == "__main__":
    main()
