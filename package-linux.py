#!/usr/bin/env python3
"""Packages the Linux build of one program into target/dist/<app>/ : ./package-linux.py files 0.4.0

Makes, from target/release/talis-<app>:
  Talis<App>-linux-x86_64              the program alone: what the updater and the Hub download, and what
                                       `./Talis<App>-linux-x86_64 --setup` installs for the current user
  Talis<App>-<version>-linux-x86_64.tar.gz   the portable one: the program, its icon and its entry, to run from any folder
  talis-<app>_<version>_amd64.deb      for Debian, Ubuntu and what comes from them
  talis-<app>-<version>-1.x86_64.rpm   for Fedora, openSUSE... (needs rpmbuild)
  Talis<App>-<version>-x86_64.AppImage for any distribution (needs appimagetool: APPIMAGETOOL=/path/to/it)
It needs nothing but Python and Pillow, and no administrator rights. Every file is then signed by publish-linux.sh.
"""
import gzip, io, os, shutil, subprocess, sys, tarfile, tempfile, time
from pathlib import Path
from PIL import Image

APPS = {
    # app: (name, file of the program, name of the Linux entry, summary, categories, extra entry lines, depends)
    "files": ("Talis Files", "TalisFiles", "A fast file explorer", "System;FileManager;", "MimeType=inode/directory;\n"),
    "shot": ("Talis Shot", "TalisShot", "Screenshots you can draw on", "Graphics;Utility;", ""),
    "notes": ("Talis Notes", "TalisNotes", "Notes in markdown or plain text", "Office;TextEditor;", "MimeType=text/markdown;text/plain;\n"),
    "hub": ("Talis", "Talis", "Installs and updates the Talis programs", "Utility;", ""),
}
DEPENDS = "libxkbcommon0, libxkbcommon-x11-0, libxcb1, libvulkan1, libfontconfig1, libwayland-client0"
DEPENDS_APP = {"shot": ", wl-clipboard", "files": ", ffmpeg"}


def main():
    app, version = sys.argv[1], sys.argv[2]
    name, stem, summary, categories, mime = APPS[app]
    root = Path(__file__).resolve().parent
    binary = root / "target/release" / ("talis-hub" if app == "hub" else f"talis-{app}")
    out = root / "target/dist" / app
    shutil.rmtree(out, ignore_errors=True)
    out.mkdir(parents=True)
    slug = name.lower().replace(" ", "-")
    exe = binary.read_bytes()

    # The program alone.
    plain = out / f"{stem}-linux-x86_64"
    plain.write_bytes(exe)
    plain.chmod(0o755)

    # The icon, as a picture: the biggest of the .ico.
    ico = root / f"apps/{app}/assets/talis-{app}.ico"
    icon = Image.open(ico)
    sizes = icon.info.get("sizes") or {icon.size}
    icon.size = max(sizes)
    icon = icon.convert("RGBA")
    png = io.BytesIO()
    icon.save(png, "PNG")
    png = png.getvalue()
    side = icon.size[0]

    command = f"talis-{app}" + (" --capture" if app == "shot" else "")
    entry = (f"[Desktop Entry]\nType=Application\nName={name}\nComment={summary}\nExec={command}" + (" %F" if app in ("files", "notes") else "")
             + f"\nIcon={slug}\nTerminal=false\nCategories={categories}\nStartupNotify=false\n{mime}")
    if app == "shot":
        entry += "Actions=Settings;\n\n[Desktop Action Settings]\nName=Settings\nName[es]=Ajustes\nExec=talis-shot --settings\n"

    # The portable one: everything in one folder, owned by root:root so that it unpacks the same everywhere.
    def tar_info(path, size=0, mode=0o644, kind=tarfile.REGTYPE):
        info = tarfile.TarInfo(path)
        info.size, info.mode, info.type = size, mode, kind
        info.mtime, info.uid, info.gid, info.uname, info.gname = int(time.time()), 0, 0, "root", "root"
        return info

    folder = f"{stem}-{version}-linux-x86_64"
    portable_entry = entry.replace(f"Exec={command}", f"Exec=./talis-{app}" + command[len(f"talis-{app}"):], 1)
    readme = (f"{name} {version}\n\nRun ./talis-{app} from this folder, or ./talis-{app} --setup to install it for your user\n"
              f"(no administrator rights). {slug}.desktop and {slug}.png are for a launcher of your own.\n")
    tgz = out / f"{folder}.tar.gz"
    with open(tgz, "wb") as raw, gzip.GzipFile(fileobj=raw, mode="wb", mtime=0) as gz, tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tar:
        tar.addfile(tar_info(folder, mode=0o755, kind=tarfile.DIRTYPE))
        for file, data, mode in [(f"talis-{app}", exe, 0o755), (f"{slug}.png", png, 0o644), (f"{slug}.desktop", portable_entry.encode(), 0o644), ("README.txt", readme.encode(), 0o644)]:
            tar.addfile(tar_info(f"{folder}/{file}", len(data), mode), io.BytesIO(data))

    # The .deb: an `ar` archive of debian-binary, control.tar.gz and data.tar.gz.
    def tar_gz(files):
        buffer = io.BytesIO()
        with gzip.GzipFile(fileobj=buffer, mode="wb", mtime=0) as gz, tarfile.open(fileobj=gz, mode="w", format=tarfile.GNU_FORMAT) as tar:
            for path, data, mode, kind in files:
                tar.addfile(tar_info(path, len(data) if kind == tarfile.REGTYPE else 0, mode, kind), io.BytesIO(data) if kind == tarfile.REGTYPE else None)
        return buffer.getvalue()

    installed = (len(exe) + len(png) + len(entry)) // 1024 + 1
    control = (f"Package: {slug}\nVersion: {version}\nSection: utils\nPriority: optional\nArchitecture: amd64\n"
               f"Depends: {DEPENDS}{DEPENDS_APP.get(app, '')}\nInstalled-Size: {installed}\nMaintainer: Juan Ignacio Garcia <noreply@users.noreply.github.com>\n"
               f"Homepage: https://github.com/juanigarciadev/talis\nDescription: {summary}\n Part of Talis, small and fast desktop programs written in Rust.\n")
    dirs = ["./usr", "./usr/bin", "./usr/share", "./usr/share/applications", "./usr/share/icons", "./usr/share/icons/hicolor", f"./usr/share/icons/hicolor/{side}x{side}", f"./usr/share/icons/hicolor/{side}x{side}/apps"]
    data = tar_gz([(d, b"", 0o755, tarfile.DIRTYPE) for d in dirs] + [
        (f"./usr/bin/talis-{app}", exe, 0o755, tarfile.REGTYPE),
        (f"./usr/share/applications/{slug}.desktop", entry.encode(), 0o644, tarfile.REGTYPE),
        (f"./usr/share/icons/hicolor/{side}x{side}/apps/{slug}.png", png, 0o644, tarfile.REGTYPE),
    ])
    ctrl = tar_gz([("./", b"", 0o755, tarfile.DIRTYPE), ("./control", control.encode(), 0o644, tarfile.REGTYPE)])

    def member(name, body):
        header = f"{name + '/':<16}{int(time.time()):<12}{0:<6}{0:<6}{'100644':<8}{len(body):<10}`\n"
        return header.encode() + body + (b"\n" if len(body) % 2 else b"")

    deb = out / f"{slug}_{version}_amd64.deb"
    deb.write_bytes(b"!<arch>\n" + member("debian-binary", b"2.0\n") + member("control.tar.gz", ctrl) + member("data.tar.gz", data))
    rpm(app, name, slug, version, summary, exe, png, entry, side, out)
    appimage(app, name, slug, version, exe, png, entry, out)
    for f in sorted(out.iterdir()):
        print(f"{f.stat().st_size / 1e6:7.1f} MB  {f.name}")


def rpm(app, name, slug, version, summary, exe, png, entry, side, out):
    """The .rpm, with rpmbuild (Fedora, openSUSE...): the program is already built, so it only puts the files in place."""
    top = Path(tempfile.mkdtemp())
    stage = top / "stage"
    for path, data, mode in [(f"usr/bin/talis-{app}", exe, 0o755), (f"usr/share/applications/{slug}.desktop", entry.encode(), 0o644),
                             (f"usr/share/icons/hicolor/{side}x{side}/apps/{slug}.png", png, 0o644)]:
        target = stage / path
        target.parent.mkdir(parents=True, exist_ok=True)
        target.write_bytes(data)
        target.chmod(mode)
    spec = f"""%global debug_package %{{nil}}
%define __strip /bin/true
%define _build_id_links none
Name: {slug}
Version: {version}
Release: 1
Summary: {summary}
License: MIT
URL: https://github.com/juanigarciadev/talis
AutoReqProv: no
Requires: libxkbcommon, libxkbcommon-x11, libxcb, vulkan-loader, fontconfig, libwayland-client
Recommends: {"wl-clipboard" if app == "shot" else "ffmpeg-free" if app == "files" else "libxkbcommon"}

%description
{summary}. Part of Talis, small and fast desktop programs written in Rust.

%install
cp -a {stage}/. %{{buildroot}}/

%files
/usr/bin/talis-{app}
/usr/share/applications/{slug}.desktop
/usr/share/icons/hicolor/{side}x{side}/apps/{slug}.png
"""
    (top / "p.spec").write_text(spec)
    subprocess.run(["rpmbuild", "-bb", "--quiet", "--define", f"_topdir {top}", "--define", "_binary_payload w9.gzdio", "--target", "x86_64", str(top / "p.spec")], check=True)
    for built in (top / "RPMS").rglob("*.rpm"):
        shutil.copy(built, out / f"{slug}-{version}-1.x86_64.rpm")
    shutil.rmtree(top)


def appimage(app, name, slug, version, exe, png, entry, out):
    """The AppImage, with appimagetool (set APPIMAGETOOL to where it is): one file that runs on any distribution."""
    tool = os.environ.get("APPIMAGETOOL")
    if not tool:
        print("APPIMAGETOOL is not set: no AppImage")
        return
    top = Path(tempfile.mkdtemp())
    dir = top / f"{slug}.AppDir"
    (dir / "usr/bin").mkdir(parents=True)
    binary = dir / "usr/bin" / f"talis-{app}"
    binary.write_bytes(exe)
    binary.chmod(0o755)
    (dir / f"{slug}.png").write_bytes(png)
    (dir / ".DirIcon").write_bytes(png)
    (dir / f"{slug}.desktop").write_text(entry)
    run = dir / "AppRun"
    run.write_text(f'#!/bin/sh\nexec "$(dirname "$(readlink -f "$0")")/usr/bin/talis-{app}" "$@"\n')
    run.chmod(0o755)
    target = out / f"{name.replace(' ', '')}-{version}-x86_64.AppImage"
    subprocess.run([tool, "--appimage-extract-and-run", "--no-appstream", str(dir), str(target)], check=True, env={**os.environ, "ARCH": "x86_64"})
    shutil.rmtree(top)


main()
