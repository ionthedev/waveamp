"""Make Waveamp release archives from the locked Cargo project."""

import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import subprocess
import tarfile
import tempfile
import tomllib
import zipfile


ROOT = Path(__file__).resolve().parents[1]
DIST = ROOT / "dist"
TARGETS = {
    "x86_64-unknown-linux-gnu": ("linux-x86_64", "waveamp"),
    "aarch64-unknown-linux-gnu": ("linux-arm64", "waveamp"),
    "x86_64-pc-windows-msvc": ("windows-x86_64", "waveamp.exe"),
    "aarch64-pc-windows-msvc": ("windows-arm64", "waveamp.exe"),
    "aarch64-apple-darwin": ("macos-arm64", "waveamp"),
    "x86_64-apple-darwin": ("macos-x86_64", "waveamp"),
}
LINUX_ARCHES = {
    "x86_64": ("x86_64", "amd64"),
    "arm64": ("aarch64", "arm64"),
}
SOURCE_PATHS = (
    ".gitignore",
    ".github/workflows/build.yml",
    "Cargo.toml",
    "Cargo.lock",
    "CHANGELOG.md",
    "LICENSE",
    "README.md",
    "assets/demo.flac",
    "docs/RELEASING.md",
    "docs/waveamp.png",
    "flake.nix",
    "packaging/PKGBUILD",
    "packaging/waveamp.desktop",
    "packaging/waveamp.spec",
    "scripts/package_linux.py",
    "scripts/package_release.py",
)
LICENSE_PREFIXES = ("LICENSE", "LICENCE", "COPYING", "COPYRIGHT", "NOTICE", "UNLICENSE")


def project_version():
    with (ROOT / "Cargo.toml").open("rb") as manifest:
        return tomllib.load(manifest)["package"]["version"]


def write_notices(destination, packages):
    rows = ["# Waveamp third-party notices", "",
            "Dependencies and licenses from the locked Cargo build.", "",
            "| Dependency | License | Source |", "| --- | --- | --- |"]
    for package in sorted(packages, key=lambda item: (item["name"], item["version"])):
        if package["source"] is None:
            continue

        name = package["name"]
        version = package["version"]
        license_label = package["license"] or package["license_file"] or "See upstream"
        source = f"https://crates.io/crates/{name}/{version}"
        rows.append(f"| {name} {version} | {license_label} | [Crate source]({source}) |")

        crate = Path(package["manifest_path"]).parent
        files = {
            path for path in crate.rglob("*")
            if path.is_file() and path.name.upper().startswith(LICENSE_PREFIXES)
        }
        if package["license_file"]:
            files.add(crate / package["license_file"])
        for original in sorted(files):
            copy = destination / "third-party" / f"{name}-{version}" / original.relative_to(crate)
            copy.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(original, copy)

    (destination / "THIRD-PARTY.md").write_text("\n".join(rows) + "\n", encoding="utf-8")


def prepare_app_bundle(destination, binary, version):
    bundle = destination / "Waveamp.app"
    contents = bundle / "Contents"
    executable = contents / "MacOS" / "waveamp"
    executable.parent.mkdir(parents=True)
    shutil.copy2(binary, executable)
    with (contents / "Info.plist").open("wb") as manifest:
        plistlib.dump({
            "CFBundleIdentifier": "org.waveamp.player",
            "CFBundleName": "Waveamp",
            "CFBundleDisplayName": "Waveamp",
            "CFBundleExecutable": executable.name,
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": version,
            "CFBundleVersion": version,
            "LSMinimumSystemVersion": "12.0",
            "NSHighResolutionCapable": True,
        }, manifest)
    subprocess.run(["codesign", "--force", "--sign", "-", "--timestamp=none", bundle], check=True)
    subprocess.run(["codesign", "--verify", "--strict", bundle], check=True)


def write_zip(archive, root, names, prefix):
    with zipfile.ZipFile(archive, "w", zipfile.ZIP_DEFLATED) as output:
        for name in sorted(names):
            output.write(root / name, f"{prefix}/{name.as_posix()}")


def package_target(target, version):
    platform, executable_name = TARGETS[target]
    metadata = cargo_metadata(target)
    binary = Path(metadata["target_directory"]) / target / "release" / executable_name
    reported_version = subprocess.check_output([binary, "--version"], text=True, timeout=10)
    if reported_version.strip() != f"Waveamp {version}":
        raise SystemExit(f"Unexpected executable version: {reported_version!r}")

    archive_stem = f"waveamp-{version}-{platform}"
    with tempfile.TemporaryDirectory(dir=DIST) as work:
        package = Path(work)
        if "apple-darwin" in target:
            prepare_app_bundle(package, binary, version)
        else:
            shutil.copy2(binary, package / executable_name)

        for name in ("README.md", "LICENSE", "CHANGELOG.md"):
            shutil.copyfile(ROOT / name, package / name)
        (package / "docs").mkdir()
        shutil.copyfile(ROOT / "docs/waveamp.png", package / "docs/waveamp.png")
        shutil.copyfile(ROOT / "docs/RELEASING.md", package / "docs/RELEASING.md")
        write_notices(package, metadata["packages"])

        if platform.startswith("linux"):
            archive = DIST / f"{archive_stem}.tar.gz"
            with tarfile.open(archive, "w:gz") as output:
                output.add(package, arcname=archive_stem)
        else:
            archive = DIST / f"{archive_stem}.zip"
            files = (path.relative_to(package) for path in package.rglob("*") if path.is_file())
            write_zip(archive, package, files, archive_stem)
    print(archive.relative_to(ROOT))


def cargo_metadata(target=None):
    command = ["cargo", "metadata", "--locked", "--format-version", "1"]
    if target:
        command.extend(["--filter-platform", target])
    return json.loads(subprocess.check_output(command, cwd=ROOT))


def release_checksums(version):
    names = []
    for platform, _ in TARGETS.values():
        extension = ".tar.gz" if platform.startswith("linux") else ".zip"
        names.append(f"waveamp-{version}-{platform}{extension}")
    for platform, (arch, deb_arch) in LINUX_ARCHES.items():
        names.extend([
            f"waveamp_{version}-1_{deb_arch}.deb",
            f"waveamp-{version}-1-{arch}.pkg.tar.zst",
            f"waveamp-{version}-1.{arch}.rpm",
            f"waveamp-{version}-nix-{platform}.tar.xz",
        ])
    expected = set(names)
    present = {path.name for path in DIST.glob("waveamp*") if path.is_file()}
    if present != expected:
        missing = ", ".join(sorted(expected - present)) or "none"
        extra = ", ".join(sorted(present - expected)) or "none"
        raise SystemExit(f"Unexpected release assets\nMissing: {missing}\nExtra: {extra}")
    lines = []
    for name in sorted(names):
        with (DIST / name).open("rb") as asset:
            digest = hashlib.file_digest(asset, "sha256").hexdigest()
        lines.append(f"{digest}  {name}")
    (DIST / "SHA256SUMS.txt").write_text("\n".join(lines) + "\n", encoding="ascii")


def release_notes(version):
    sections = (ROOT / "CHANGELOG.md").read_text(encoding="utf-8").split("\n## ")
    for section in sections[1:]:
        heading, _, body = section.partition("\n")
        if heading.strip() == version and body.strip():
            print(body.strip())
            return
    raise SystemExit(f"Missing changelog entry for {version}")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    command = parser.add_mutually_exclusive_group(required=True)
    command.add_argument("--target", choices=TARGETS)
    command.add_argument("--source", action="store_true")
    command.add_argument("--notes", action="store_true")
    command.add_argument("--checksums", action="store_true")
    command.add_argument("--license-output", type=Path)
    args = parser.parse_args()

    version = project_version()
    if os.environ.get("GITHUB_REF_TYPE") == "tag":
        ref = os.environ["GITHUB_REF_NAME"]
        if ref != f"v{version}":
            raise SystemExit(f"Tag {ref} does not match Cargo version {version}")

    if args.notes:
        release_notes(version)
        return
    if args.checksums:
        release_checksums(version)
        return
    if args.license_output:
        args.license_output.mkdir(parents=True, exist_ok=True)
        write_notices(args.license_output, cargo_metadata()["packages"])
        return

    DIST.mkdir(exist_ok=True)
    if args.source:
        archive = DIST / f"waveamp-{version}-source.zip"
        sources = [Path(name) for name in SOURCE_PATHS]
        sources.extend(path.relative_to(ROOT) for path in (ROOT / "src").glob("*.rs"))
        write_zip(archive, ROOT, sources, f"waveamp-{version}")
        print(archive.relative_to(ROOT))
    else:
        package_target(args.target, version)


if __name__ == "__main__":
    main()
