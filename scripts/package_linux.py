"""Package one Linux release build for Debian, Arch, and Fedora."""

import argparse
import os
from pathlib import Path
import shutil
import subprocess
import tarfile
import tempfile

from package_release import DIST, LINUX_ARCHES, ROOT, project_version


def stage_payload(archive, source, payload, version, platform):
    with tarfile.open(archive) as portable:
        portable.extractall(source, filter="data")
    build = source / f"waveamp-{version}-linux-{platform}"
    executable = build / "waveamp"
    reported = subprocess.check_output([executable, "--version"], text=True, timeout=10)
    if reported.strip() != f"Waveamp {version}":
        raise SystemExit(f"Unexpected executable in {archive.name}: {reported!r}")

    binary_dir = payload / "usr/bin"
    desktop_dir = payload / "usr/share/applications"
    docs_dir = payload / "usr/share/doc/waveamp"
    license_dir = payload / "usr/share/licenses/waveamp"
    for directory in (binary_dir, desktop_dir, docs_dir, license_dir):
        directory.mkdir(parents=True)
    shutil.copy2(executable, binary_dir / "waveamp")
    shutil.copyfile(ROOT / "packaging/waveamp.desktop", desktop_dir / "waveamp.desktop")
    for name in ("README.md", "CHANGELOG.md", "THIRD-PARTY.md"):
        shutil.copyfile(build / name, docs_dir / name)
    shutil.copytree(build / "docs", docs_dir / "docs")
    shutil.copyfile(build / "LICENSE", license_dir / "LICENSE")
    shutil.copytree(build / "third-party", license_dir / "third-party")


def package_deb(payload, version, arch):
    package_info = payload / "DEBIAN"
    package_info.mkdir()
    (package_info / "control").write_text(
        f"""Package: waveamp
Version: {version}-1
Section: sound
Priority: optional
Architecture: {arch}
Maintainer: Waveamp contributors <waveamp@users.noreply.github.com>
Depends: libc6 (>= 2.35), libgcc-s1, libasound2t64 | libasound2, libegl1, libgl1, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libx11-6, libxcursor1, libxi6, libxrandr2, libxcb1
Suggests: xdg-desktop-portal, yt-dlp
Description: Desktop music player with a playlist and equalizer
 Waveamp plays local music and offers optional YouTube Music playback.
""",
        encoding="utf-8",
    )
    shutil.copyfile(
        payload / "usr/share/licenses/waveamp/LICENSE",
        payload / "usr/share/doc/waveamp/copyright",
    )
    output = DIST / f"waveamp_{version}-1_{arch}.deb"
    subprocess.run(["dpkg-deb", "--root-owner-group", "--build", payload, output], check=True)
    subprocess.run(["dpkg-deb", "--info", output], check=True)


def package_arch(payload, work, version, arch):
    work.mkdir()
    shutil.copyfile(ROOT / "packaging/PKGBUILD", work / "PKGBUILD")
    config = work / "makepkg.conf"
    config.write_text(
        'source /etc/makepkg.conf\n'
        'CARCH="$WAVEAMP_ARCH"\n'
        "PKGEXT='.pkg.tar.zst'\n",
        encoding="utf-8",
    )
    repository = os.environ.get("GITHUB_REPOSITORY")
    env = {
        **os.environ,
        "WAVEAMP_VERSION": version,
        "WAVEAMP_ARCH": arch,
        "WAVEAMP_PAYLOAD": str(payload),
        "WAVEAMP_URL": f"https://github.com/{repository}" if repository else "",
        "BUILDDIR": str(work),
        "PKGDEST": str(DIST),
    }
    subprocess.run(
        ["makepkg", "--config", config, "--nodeps", "--noconfirm", "--force"],
        cwd=work,
        env=env,
        check=True,
    )
    output = DIST / f"waveamp-{version}-1-{arch}.pkg.tar.zst"
    subprocess.run(["pacman", "-Qip", output], check=True)


def package_rpm(payload, work, version, arch):
    work.mkdir()
    subprocess.run(
        [
            "rpmbuild", "-bb", "--target", f"{arch}-linux",
            "--define", f"_topdir {work}",
            "--define", f"waveamp_version {version}",
            "--define", f"waveamp_payload {payload}",
            ROOT / "packaging/waveamp.spec",
        ],
        check=True,
    )
    name = f"waveamp-{version}-1.{arch}.rpm"
    output = DIST / name
    shutil.copyfile(work / "RPMS" / arch / name, output)
    subprocess.run(["rpm", "-qip", output], check=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--platform", required=True, choices=LINUX_ARCHES)
    parser.add_argument("--format", choices=("deb", "arch", "rpm"), action="append")
    parser.add_argument("--archive", type=Path, help="Override the native build archive")
    args = parser.parse_args()
    version = project_version()
    arch, deb_arch = LINUX_ARCHES[args.platform]
    archive = args.archive or DIST / f"waveamp-{version}-linux-{args.platform}.tar.gz"
    formats = args.format or ("arch", "rpm", "deb")
    DIST.mkdir(exist_ok=True)
    # RPM macro paths are sensitive to spaces. GitHub runners use a space-free
    # temporary directory, as do regular system temporary directories.
    with tempfile.TemporaryDirectory(prefix="waveamp-packages-") as scratch:
        work = Path(scratch)
        payload = work / "payload"
        stage_payload(archive, work / "unpacked", payload, version, args.platform)
        if "arch" in formats:
            package_arch(payload, work / "makepkg", version, arch)
        if "rpm" in formats:
            package_rpm(payload, work / "rpm", version, arch)
        if "deb" in formats:
            package_deb(payload, version, deb_arch)


if __name__ == "__main__":
    main()
