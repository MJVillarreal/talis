# Talis

Small, fast desktop programs written in Rust, with one calm look shared by all of them.

## The name

I really like stars. The first time I read "Tauri", while looking for projects made in Rust, I assumed it came
from *Alpha Centauri*, and I loved the idea: pick a star and keep just a piece of its name.

Full disclosure: I have no idea whether Tauri knows it is named after a star. It is entirely possible that I
made the whole thing up and they are finding out right now. I liked the idea too much to check.

So this suite is **Talis**, from **Talitha**, a star in the Big Dipper's constellation, Ursa Major. Its name
comes from the Arabic for "the third".

## Get them all

**[Download Talis](https://github.com/juanigarciadev/talis/releases/download/hub-v0.1.0/Talis.exe)**: one portable
program that installs and updates any of the others. See [its README](apps/hub/README.md).

## Programs

| Program | What it is | Runs on | Get it |
|---------|------------|---------|--------|
| **[Talis Shot](apps/shot/README.md)** | Screenshots you can draw on: arrows, boxes, text and covering what must not be seen. | Windows 10 and later | **[Download](https://github.com/juanigarciadev/talis/releases/download/shot-v0.1.5/TalisShot-Setup.exe)** |
| **[Talis Files](apps/files/README.md)** | A file explorer that replaces Windows Explorer, with tabs, previews, instant search and a launcher. | Windows 10 and later | **[Download](https://github.com/juanigarciadev/talis/releases/download/files-v0.3.1/TalisFiles-Setup.exe)** |

## Roadmap

Ideas for later, in no particular order. What belongs to one program is in its own README.

- [ ] **Linux and macOS.** Today the programs are Windows only. The interface already comes from
  [GPUI](https://crates.io/crates/gpui), which also runs on both, so the work is the code that talks to Windows.
  The first step, for the two programs, is the same: **put everything that touches the system behind one layer per
  operating system** (`#[cfg(windows)]` / `#[cfg(unix)]` / `#[cfg(target_os = "macos")]`), with the same functions
  and a Windows implementation that stays as it is. That layer holds:
  - Capturing the screen (Talis Shot): X11 is direct; Wayland and macOS ask the system for permission through a
    portal or a prompt.
  - Global shortcuts, the tray icon, the launcher and the window frame.
  - Installing and updating: an installer and updater for each system instead of the `.exe`.
  - In Talis Files: the Windows context menu (`shellmenu.rs`), being the default explorer and the "Open in" entry
    (`system.rs`), drive letters, `.lnk` shortcuts, file attributes, network drives and the whole-computer search,
    which reads the NTFS index.

  With that layer, a system is a new implementation of it, not a rewrite. Talis Shot is the smaller one and goes
  first; for Talis Files the first goal would be to browse, preview and operate on files, leaving out replacing
  the system's explorer.

## Installing

1. Click **Download** next to the program you want: it gets the installer of its newest version.
2. Run it, choose your options and press **Install**.

Older versions are in [Releases](https://github.com/juanigarciadev/talis/releases).

The installers are not signed yet, so Windows may warn you the first time: **More info → Run anyway**.
Each program updates itself from then on, and is removed from *Installed apps* in Windows.

### Checking your installer

Right now this repository is the **only** place where Talis can be downloaded. An installer offered anywhere
else is not from this project.

To make sure an installer is the one published here, run this in PowerShell:

```powershell
Get-FileHash .\TalisFiles-Setup.exe
```

The `Hash` it prints must be the `sha256` shown next to that file in its
[release](https://github.com/juanigarciadev/talis/releases) (upper or lower case does not matter). If it differs,
do not run it.

Releases link to a [VirusTotal](https://www.virustotal.com) scan of their installer. How to report a problem, and
what the programs change in your system, is in the [security policy](SECURITY.md).

All programs speak English, or Spanish when Windows is in Spanish.

## Building from source

Developed on Windows 10 with Rust 1.100 (`x86_64-pc-windows-gnu` toolchain). No Visual Studio or Windows SDK
needed.

1. Install Rust with [rustup](https://rustup.rs) and the GNU toolchain.
2. Unpack [w64devkit](https://github.com/skeeto/w64devkit) into `%USERPROFILE%\w64devkit` and add its `bin` to
   the `PATH` (it provides `gcc`, `dlltool`, `windres` and `ar`).
3. Adjust the two absolute paths in `.cargo/config.toml` (`dlltool` and `windres`) to your user.
4. `cargo build --release` builds every program into `target\release\`. For just one:
   `cargo build --release -p talis-files`.
5. `cargo test --release` runs all the tests.

Some programs need something else; see their README.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## Repository

```
apps/      one folder per program, each with its own README, version and installer
shared/    what they all use: installer window, updater, language, colors and fonts
build/     what GPUI needs to build with this toolchain
```

The look (colors, type, sizes, motion) is described in [DESIGN.md](DESIGN.md).

### What is in `build/`

GPUI does not build as is with the GNU toolchain; this folder solves it:

- `shaders/`: GPUI's HLSL shaders, precompiled. Normally `fxc.exe` from the Windows SDK compiles them.
  `shaders.py` generates them with `d3dcompiler_47.dll`, which Windows ships. Run it again if the GPUI version
  changes (the command is at the top of the script).
- `lib/libgcc_eh.a`: an empty library (`ar rcs libgcc_eh.a`). The linker asks for it and w64devkit does not
  include it.

### Releasing

`./publish.sh files 0.2.0` bumps that program's version, builds, tests, tags `files-v0.2.0` and publishes a
GitHub release with its installer. Each program has its own versions. With a
[VirusTotal API key](https://www.virustotal.com/gui/my-apikey) in `VT_API_KEY`, it also uploads the installer there
and links the scan in the release notes.

## License

[MIT](LICENSE).

### Third-party licenses

- [Inter](https://rsms.me/inter/): SIL Open Font License, in `shared/assets/fonts/LICENSE-Inter.txt`.
- [Lucide](https://lucide.dev): ISC license.
- GPUI (whose compiled shaders are in `build/shaders`) and
  [gpui-component](https://github.com/longbridge/gpui-kit): Apache-2.0.
- mpv and WinRAR are separate programs with their own licenses.
