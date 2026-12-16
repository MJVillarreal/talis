# Talis Files

A file explorer for Windows written in Rust, meant to replace Windows Explorer. The goal is to open much
faster and use less memory, with a careful look and smooth animations. It is the first program of the Talis suite.

The interface is built with [GPUI](https://crates.io/crates/gpui), which draws on the GPU with Direct3D 11.

It speaks English, or Spanish when Windows is in Spanish.

## Status

The application is built with GPUI; the previous version, on egui, is the first commit in the history.
Automated tests (`cargo test --release`) cover the logic; the interface is tested by hand.

## Features

### Navigation
- Tabs (middle click closes them; drag them to reorder, or release outside the window to open a new one), back
  and forward history, go up a level.
- **Recent** in the sidebar: the last files opened, also from other programs. Right click removes it, and right
  click on "Favorites" brings it back.
- **Group by** type, date or size (right click on empty space; list view only).
- Path by segments that can also be typed. Typing the path of a file opens it.
- Sidebar with favorites and drives, each disk with its name and a used-space bar.
- Dragging from the empty space of the list (or from the date, type or size) selects several items with a
  rectangle; with `Ctrl` they are added to the selection.
- A single bar on top; file buttons appear at the bottom right when something is selected.
- Images show as thumbnails, programs and shortcuts with their icon.
- Detail list with sortable, resizable columns, or an icon view with thumbnails. `Ctrl` + wheel resizes icons.
- Filter as you type in the search box; `Enter` also searches subfolders (up to 5,000 results).
- Typing in the list jumps to the name that starts like that.
- The folder refreshes by itself when it changes.

### Files
- Copy, cut and paste, compatible with the Windows Explorer clipboard.
- Background copy with progress and cancel. The window cannot be closed halfway through a copy.
- On repeated names you choose: replace, keep both or skip. Nothing is overwritten without asking, and what is
  replaced goes to the recycle bin.
- Delete sends to the recycle bin. On drives without one (USB or network) it may be deleted permanently.
- **Recycle Bin** in the sidebar: view, restore, delete permanently and empty.
- `Ctrl+Z` undoes moves and renames.
- Rename several at once with `{n}` (number) and `{name}` (current name).
- Drag and drop inside the explorer (`Ctrl` copies instead of moving). Waiting over a folder opens it. You can
  also drag from and to other programs.
- ZIP, RAR, 7z, TAR, TAR.GZ and GZ open as read-only folders. Compression to ZIP, 7z, TAR and TAR.GZ.
- In OneDrive each file says where it is (online only, downloaded or always on this PC), and no thumbnails are
  made of online-only files, so they are not downloaded. Without OneDrive none of this shows.

### Image conversion
Right click one or more images, **Convert to** JPEG, PNG or WebP (lossless). The copy stays next to the
original, overwriting nothing.

### Tags
Right click → **Tag** adds a colored dot (red, orange, green, blue or purple). Tags in use show in the sidebar;
click one to see everything that carries it. They are kept in `%APPDATA%\Talis Files\tags.txt`; what is moved
outside the explorer loses its tag.

### Git
Inside a repository, each changed file or folder is marked (New, Modified, Staged or Conflict). It uses the
installed `git`, shows in list view, and a repository without changes shows nothing.

### Whole-computer search
- The **Here / PC** selector of the search box (or `Ctrl+Shift+F`) searches all fixed drives as you type, with
  an in-memory index of names. It is saved to `%LOCALAPPDATA%\Talis Files\index.bin`, so next time it answers
  at once. It is built on the first whole-computer search (a few seconds; about 55 MB per 1.3 million files),
  so opening the explorer costs nothing. It refreshes every 15 minutes; what is created or renamed in between
  shows at once.
- Several words: all must appear in the name, ignoring case. A word with `\` is looked up in the path
  (`program files\micro`).
- It can be turned off in Settings. No administrator permissions needed.

### Talis Launcher (`Win+Alt+Space`)
- A floating bar to find and open programs, Microsoft Store ones too. Arrows to choose, `Enter` to open,
  `Esc` or a click outside to close.
- `→` switches to **Files** (whole computer) and `←` goes back. The file index is built the first time it is
  asked for and stays; what is created later shows at once.
- It stays in the background and starts with the session (`--launcher`). It is enabled when installing and can
  be changed in Settings.

### Split view (`Ctrl+Shift+S`)
- Two panes, each with its folder, tabs, selection and sort order. The one with the colored line is active: the
  address bar, the search box and the shortcuts act on it.
- To move files from one pane to the other, **drag them** (move; with `Ctrl`, copy). They can also be dropped
  on a folder in the list.
- It is not remembered after closing, and a pane's search closes when switching to the other.

### Preview (`Space`)

| Type | What it shows |
|------|---------------|
| PNG, JPG, BMP, TIFF, ICO, SVG | The image |
| GIF, WebP | The first frame instantly and the full animation afterwards (up to 192 MB of frames) |
| PDF | All pages, drawn as you scroll (the visible one, the next 2 and the previous 2) |
| DOCX, PPTX, ODT, ODP | Text only |
| XLSX, XLS, XLSM, XLSB, ODS | All sheets in tabs, as a scrollable grid (up to 200,000 rows per sheet) |
| Video and audio | Player with pause, timeline and mute |
| Text and code | Read in 256 KB chunks as you scroll (up to 48 MB). HTML also offers "Open in browser" |

HEIC and AVIF are not supported.

## Shortcuts

| Key | Action |
|-----|--------|
| `Enter` / `Alt+Enter` | Open / properties |
| `Space` | Preview; pause in video and audio |
| `Esc` | Close the preview or dialog |
| `Alt+←` `Alt+→` `Alt+↑` | Back, forward, up |
| `Backspace` | Back |
| `Ctrl+T` / `Ctrl+W` | Open / close tab |
| `Ctrl+L` | Type the path |
| `Ctrl+Shift+N` | New folder |
| `Ctrl+Shift+F` / `Ctrl+Shift+S` | Search the whole computer / split view |
| `Ctrl+H` / `Ctrl+Shift+C` | Show hidden / copy path |
| `Ctrl+,` | Settings |
| `Ctrl+C` `Ctrl+X` `Ctrl+V` | Copy, cut, paste |
| `Ctrl+A` / `Ctrl+Z` | Select all / undo |
| `F2` / `F5` / `Del` | Rename / refresh / delete |

## Building

Developed on Windows 10 with Rust 1.100 (`x86_64-pc-windows-gnu` toolchain). No Visual Studio or Windows SDK
needed.

1. Install Rust with [rustup](https://rustup.rs) and the GNU toolchain.
2. Unpack [w64devkit](https://github.com/skeeto/w64devkit) into `%USERPROFILE%\w64devkit` and add its `bin` to
   the `PATH` (it provides `gcc`, `dlltool`, `windres` and `ar`).
3. Adjust the two absolute paths in `.cargo/config.toml` (`dlltool` and `windres`) to your user.
4. For video and audio, put `mpv.exe` at `mpv\mpv.exe`, in the project root or next to the executable. It is
   not in the repository (118 MB); the build from
   [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases) is used.
5. `cargo build --release` (the result is `target\release\talis-files.exe`).

Opening RAR files requires WinRAR.

### What is in `build/`

GPUI does not build as is with this toolchain; this folder solves it:

- `shaders/`: GPUI's HLSL shaders, precompiled. Normally `fxc.exe` from the Windows SDK compiles them.
  `shaders.py` generates them with `d3dcompiler_47.dll`, which Windows ships. Run it again if the GPUI version
  changes (the command is at the top of the script).
- `lib/libgcc_eh.a`: an empty library (`ar rcs libgcc_eh.a`). The linker asks for it and w64devkit does not
  include it.
- `icon.py`: generates `assets/talis-files.ico`.

## Settings

Everything can be changed from the Settings screen (the gear on the bar, or `Ctrl+,`) and is saved to
`%APPDATA%\Talis Files\config.toml`, a text file that can also be edited by hand: it reloads on save and, if
malformed, warns and keeps the previous one.

- **General:** theme, animations, initial view, hidden files, icon size and double-click speed.
- **Context menu:** which entries it has (built-in, your commands and the Windows commands under "More
  options"), their order (by dragging) and the menu of the list's empty space.
- **Toolbar:** the action buttons and which of the others show.
- **Shortcuts:** all built-in ones can be changed or removed (recorded by pressing the keys), with a warning on
  duplicates.
- **Custom commands:** launch a program with the selection. Arguments accept `{path}`, `{paths}` (all, as
  separate arguments), `{name}`, `{stem}`, `{ext}`, `{parent}`, `{dir}` and Windows `%VARIABLES%`. Each
  argument goes separately, without any console, so a name with spaces or symbols is not interpreted. They can
  be offered only on files, only on folders or only for some extensions, and have a shortcut and a toolbar button.

```toml
[[command]]
id = "terminal"
name = "Open terminal here"
icon = "terminal"            # any Lucide icon name
run = "powershell.exe"
args = ["-NoExit", "-Command", "Set-Location -LiteralPath '{dir}'"]
applies_to = "any"           # any, file or folder

[command_shortcuts]
terminal = "ctrl+shift+t"

[menu]
items = ["open", "-", "cmd:terminal", "-", "copy", "delete", "windows"]
```

## Windows integration

- **A single window.** Opening the program again (or `talis-files.exe D:\photos`) reuses the open window and
  opens the folder in a new tab. `--new-window` forces a separate one.
- **Install:** `talis-files.exe --install` copies it to `%LOCALAPPDATA%\Programs\Talis Files` and adds it to the
  Start menu. The default explorer and Talis Launcher stay as they were (from scratch, enabled). To update,
  repeat it with the new `.exe`. `--uninstall` removes it.
- **"Open in Talis Files"** in the menu of folders, folder backgrounds and drives. It can also be managed alone:
  - `talis-files.exe --register`: adds the menu entry.
  - `talis-files.exe --set-default`: also makes it the default action of folders and drives, and makes `Win+E`
    open this program.
  - `talis-files.exe --unregister`: undoes it all.

  It only writes under `HKCU\Software\Classes` (the current user, no administrator permissions). The registry
  stores the path of the `.exe`: if you move it, register it again.
- **Windows commands in the file menu** (7-Zip, Git, Share, "Send to", Defender...): read from the shell and
  painted in our own menu, with their submenus, after our own commands. Those the program already has are left
  out. They carry no icon.
- **Drag to other programs**, and **Eject** removable drives (right click the drive).

## Versions and updates

The version is the one in `Cargo.toml`. `./publish.sh 0.2.0` bumps it, builds, tests and publishes a GitHub
release with `TalisFiles-Setup.exe`. The installed application checks it on startup and, if greater, shows
**Update** at the bottom left: it downloads, checks the SHA-256, installs and reopens. The repository must be
public for this.

`TalisFiles-Setup.exe` is the same program: opened by hand it shows the installer, where you choose whether it
becomes the default file explorer and whether Talis Launcher is enabled. It is not signed, so Windows warns the
first time. It does not include mpv (without it there is no video or audio preview).

## Tests

```
cargo test
```

They cover file operations, archives, previews and mpv control. Tests that need mpv or WinRAR are skipped if
missing.

## Layout

| File | Contents |
|------|----------|
| `src/main.rs` | State and logic: tabs, selection, actions, dialogs, background jobs |
| `src/ui.rs` | The GPUI interface |
| `src/i18n.rs` | English or Spanish: `tr` and `trf!` |
| `src/ops.rs` | Copy, move and rename without overwriting |
| `src/recycle.rs` | The recycle bin |
| `src/git.rs` | Git status of each entry |
| `src/tags.rs` | Color tags |
| `src/recent.rs` | Windows recent files |
| `src/cloud.rs` | State of what is in OneDrive |
| `src/launcher.rs` | The launcher |
| `src/setup.rs` | The installer window (works for any program of the suite) |
| `src/update.rs` | Updates from GitHub releases |
| `src/zips.rs` | Archives as folders, extract and compress |
| `src/extras.rs` | Clipboard, previews, thumbnails, search and folder watching |
| `src/player.rs` | mpv embedded in a child window, controlled through a pipe |
| `src/theme.rs` | Colors, type and icons |
| `src/config.rs` | Settings: file, shortcuts, custom commands and what each menu holds |
| `src/ui/settings.rs` | The Settings screen |
| `src/index.rs` | Name index of all drives for instant search |
| `src/system.rs`, `src/shellmenu.rs` | Single window, Windows registration and Windows menu commands |

Tabs, sort order, view and window position are saved to `%APPDATA%\Talis Files\state.txt`.

## Performance

Measured on Windows 10 with a Ryzen 5 5600G, against Windows Explorer:

| | Talis Files | Explorer |
|---|-------------|----------|
| Window visible | about 125 ms | 260-280 ms |
| Ready to use | 217 ms | 315-327 ms |

Memory: 57 to 65 MB. The index of 1.3 million names loads from disk in 57 ms and answers in 5-45 ms.

## Design

Colors, sizes, components and motion: [DESIGN.md](DESIGN.md).

## GPUI notes

- GPUI silently drops a text whose first font lacks the space character. The Lucide icon font lacks it, so
  `theme::lucide` puts a zero-width character in Inter in front and lowers the drawing to center it.
- The mpv video window is a child of GPUI's and shows on top; that is why it cannot fade and appears when the
  entry animation ends.

## License

[MIT](LICENSE).

## Third-party licenses

- [Inter](https://rsms.me/inter/): SIL Open Font License, in `assets/fonts/LICENSE-Inter.txt`.
- [Lucide](https://lucide.dev): ISC license.
- GPUI (whose compiled shaders are in `build/shaders`) and
  [gpui-component](https://github.com/longbridge/gpui-kit): Apache-2.0.
- mpv and WinRAR are separate programs with their own licenses.
