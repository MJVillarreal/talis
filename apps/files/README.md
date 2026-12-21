# Talis Files

A file explorer for Windows written in Rust, meant to replace Windows Explorer: it opens much faster, uses less
memory and looks after the details. Part of the [Talis suite](../../README.md).

**[Download](https://github.com/juanigarciadev/talis/releases/download/files-v0.4.0/TalisFiles-Setup.exe)** `TalisFiles-Setup.exe`,
run it and choose whether it becomes your default file explorer and whether to enable Talis Launcher
(`Win+Alt+Space`). Video and audio preview use [the codecs Windows has](#video-and-audio), so some formats have no preview
without it.

> [!NOTE]
> **Coming in 0.4.0.** What is marked *(0.4.0)* below is already in the code but not in the download yet:
> folder vaults, finding duplicate files, filters typed in the search box, commands in the address bar, drive
> space that updates by itself and the launcher's power actions as one chip that unfolds the rest. It also runs on
> [Linux](#linux-in-progress-not-released), in progress.
>
> To try it before the release, [build it yourself](#try-what-is-coming). It has had less testing than a release,
> so keep a copy of anything you put in a vault.

![Talis Files showing a folder in the detail list](docs/list.png)

**Icon view**, with thumbnails:

![The same folder as icons, with thumbnails](docs/icons.png)

**Settings**: menus, toolbar and shortcuts can all be changed.

![The Settings screen](docs/settings.png)

<p align="center">
  <img src="docs/installer.png" width="300" alt="The installer: choose the default file explorer and Talis Launcher">
</p>

## Features

### Home, tray and preview panel
- **Home** (first in the sidebar): your favorites, the drives with their free space and the files opened lately.
- **Preview panel** (`Alt+P`): a large preview of the selection on the right, quick actions and its data. Its width
  is changed by dragging its left edge.
- **Tray**: set files aside by dropping them on its button, drag them out to any folder, or move or copy them all to
  the folder you are in. Its height is changed by dragging its top edge.
- **Properties**: rename in the window, open, copy the path, check the SHA-256 and mark a file read only or hidden.

### Navigation
- **New tab** asks where to go: recent folders, places, a path or a folder inside the current one. **Workspaces**
  save the open tabs under a name.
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
- **Search inside files:** the button next to the search box, then `Enter`. It reads text files and Office documents
  of the folder and its subfolders (up to 8 MB each; not PDFs, nor what is only in OneDrive).
- Typing in the list jumps to the name that starts like that.
- The folder refreshes by itself when it changes.

### Files
- Copy, cut and paste, compatible with the Windows Explorer clipboard.
- Background copy with progress, pause and cancel. The window cannot be closed halfway through a copy.
- On repeated names you choose: replace, keep both or skip. Nothing is overwritten without asking, and what is
  replaced goes to the recycle bin.
- Delete sends to the recycle bin. On drives without one (USB or network) it may be deleted permanently.
- **Recycle Bin** in the sidebar: view, restore, delete permanently and empty.
- `Ctrl+Z` undoes moves, renames and deletes (what is deleted comes back from the recycle bin), and `Ctrl+Y` redoes
  them.
- Rename several at once with `{n}` (number) and `{name}` (current name).
- Drag and drop inside the explorer (`Ctrl` copies instead of moving). Waiting over a folder opens it. You can
  also drag from and to other programs.
- ZIP, RAR, 7z, TAR, TAR.GZ and GZ open as read-only folders. Compression to ZIP, 7z, TAR and TAR.GZ.
- In OneDrive each file says where it is (online only, downloaded or always on this PC), and no thumbnails are
  made of online-only files, so they are not downloaded. Without OneDrive none of this shows.

### Transfer by QR

Right click one or more files, **Transfer by QR**: scan the QR code and download them in the phone's browser,
with nothing to install. Both must be on the same network. The files are offered only while the dialog is open,
behind a random address, over plain HTTP (not encrypted: avoid public networks). The first time, the Windows
firewall may ask for permission.

### Verify a download
Right click a file, **More options → Verify SHA-256**, and paste the hash its author published: it says whether they match.

### Disk usage

**Analyze space**, on a drive or on the empty space of a folder, shows what takes up the room: a list by size next to rings, one level each.
Click to go into a folder, on the center to go up, and right click a row to see it in its folder. Sizes are file lengths:
compressed files and hard links count in full, and what OneDrive keeps only in the cloud counts as nothing.

![Analyze space: the folder's contents by size next to its rings](docs/space.png)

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

![Talis Launcher searching for "dis": Discord, two Windows settings and Disk Cleanup](docs/launcher.png)

- The shortcut can be changed in Settings (the Windows key, `Ctrl+Alt+Space`, `Alt+Shift+Space` or `Ctrl+Space`). There is also an
  icon next to the clock: click it to open the bar, right click to hide it.
- A floating bar to find and open programs, Microsoft Store ones too. Arrows to choose, `Enter` to open,
  `Esc` or a click outside to close.
- **Lock**, **Sign out**, **Sleep**, **Hibernate**, **Restart** and **Shut down** too: type their name (in English or
  Spanish). Signing out, restarting and shutting down ask for a second `Enter`.
- *(0.4.0)* With nothing typed, these actions are one **power chip** at the bottom of the bar: pressing it unfolds the
  others around it with an animation (the most used ones closest), and the same chip, now an X, folds them again.
- **Windows settings pages** by name (`bluetooth`, `wifi`, `sound`, `resolution`...).
- `Ctrl+Enter` runs what is typed, like `Win+R`: `cmd`, `regedit`, `%appdata%`, `shell:startup` or a command with its
  arguments. With `Shift` too, as administrator. If nothing else matches, it shows as a result and `Enter` is enough.
- With nothing typed: pinned and recently opened programs (the recent ones can be turned off in Settings), and **All programs** (mouse wheel or arrows, `Esc` to go
  back). It opens on the screen where the mouse is.
- `→` switches to **Files** (whole computer) and `←` goes back. The file index is built the first time it is
  asked for and stays; what is created later shows at once.
- Optionally, the **Windows key** pressed alone opens it instead of Start (off by default; installer or
  Settings). Win+E and the other combinations stay as they are, as does the Start button of the taskbar.
  While a window running as administrator has the focus, the key still opens Start.
- `Tab` (or Shift+F10, or right click) on a program: open, pin, run as administrator, open its location or uninstall.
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
| Video and audio | Player with pause, timeline, mute and volume |
| Text and code | Read in 256 KB chunks as you scroll (up to 48 MB). HTML also offers "Open in browser" |

HEIC and AVIF are not supported.

## Roadmap

Ideas for later, in no particular order:

- [ ] **Actions in the launcher:** a name and a list of steps (open a program, a folder, a file or a web page, run a
  command) that all run in order with one `Enter`. Made in Settings, with no configuration file to write.
- [ ] **SFTP** locations on Windows, next to shared folders and WebDAV (on Linux they already work).
- [ ] **Move the tray and the workspaces button** from the layout editor.
- [ ] **Linux and macOS**, after the per-system layer described in [the suite's roadmap](../../README.md#roadmap).
- [ ] **Rooms:** connect two computers with Talis Files by a code and send files between them.
- [ ] **Signed installers** (SignPath Foundation), so Windows trusts them.
- [ ] **Scripting:** your own actions and panels written as code, for what settings cannot do.
- [ ] **Compare folders** in split view: what is missing or changed.
- [ ] **Join and split PDFs** from the right click menu.
- [ ] **Command palette:** one shortcut and type any action.
- [ ] **Open RAR without WinRAR**, with a pure-Rust reader. [rarchive](https://crates.io/crates/rarchive) is MIT
  licensed and could be a dependency; it is young, so it needs vetting first.
- [ ] **Convert** from the right click menu: pictures, sound, video, documents and tables into other formats.
- [ ] **Organize rules** for a folder (by name, kind, size or age), shown in a preview and undoable, with nothing
  deleted for good.
- [ ] **Open and Save dialogs of other programs** drawn by Talis Files.
- [ ] **A photos view** that lays pictures out at their own shapes, and tabs that can be pinned and named.
- [ ] **More languages**, one translation file each, open to corrections.
- [ ] **A Scoop bucket and winget package**, to install and update from a terminal.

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
| `Ctrl+A` | Select all |
| `Ctrl+Z` / `Ctrl+Y` | Undo / redo |
| `F2` / `F5` / `Del` | Rename / refresh / delete |

## Building

See [the suite's instructions](../../README.md#building-from-source), then `cargo build --release -p talis-files`
(the result is `target\release\talis-files.exe`). Opening RAR files requires WinRAR.

### Try what is coming
1. Set up the tools as in [the suite's instructions](../../README.md#building-from-source).
2. `git clone https://github.com/juanigarciadev/talis.git` and, inside it, `cargo build --release -p talis-files`.
3. Close Talis Files and run `target\release\talis-files.exe --install` to use it as your installed copy, or just
   run the `.exe` to look around.

### Video and audio

The preview plays with Windows' own media engine, so there is nothing else to download. MP4, MOV, MKV, AVI, WMV,
WebM, MP3, WAV, FLAC, M4A, AAC, WMA, OGG and Opus play on a usual Windows 10. HEVC, AV1 and MPEG-2 need the matching
extension from the Microsoft Store. A file Windows cannot play says it has no preview.

## Settings

Everything can be changed from the Settings screen (the gear on the bar, or `Ctrl+,`) and is saved to
`%APPDATA%\Talis Files\config.toml`, a text file that can also be edited by hand: it reloads on save and, if
malformed, warns and keeps the previous one.

- **General:** theme, animations, initial view, hidden files, icon size and double-click speed.
- **Context menu:** three columns, **Main menu**, **More options** and **Not used**: drag entries between them
  and into the order you want (built-in actions, your commands and submenus, and the Windows commands). The menu
  of the list's empty space is edited below.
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

### Network locations
Paste an address in "Network location" (sidebar, under Drives) and Talis tells whether it is a shared folder
(`\\nas\photos`) or a WebDAV server (`https://cloud.example.com/dav`), picks a free drive letter and connects
through Windows, with your account or another one. SFTP is not supported yet on Windows; on Linux it is (see below).

### Search filters
While searching, or in a list of results, filters for **kind**, **size** and **date** narrow what is listed; each one
opens a drop-down menu. *(0.4.0)* They can also be typed with the name: `kind:image`, `kind:pdf` (any extension), `>100mb`, `<1gb` or `date:week`.

### Duplicate files *(0.4.0)*
**Find duplicates**, on a drive or on the empty space of a folder, lists the files with the same content, set by set.
**Select the extra copies** keeps the oldest of each set; `Del` sends the rest to the recycle bin.

### Folder vaults *(0.4.0)*
**New vault**, on the empty space of a folder, makes a folder whose files are encrypted with AES-256: no program can
read them without the password. Files go in as encrypted copies, so the originals stay where they were. It locks when
the window is closed, after 15 minutes without use or with **Lock vault**. A lost password cannot be recovered, and
there is no recycle bin inside.

### Commands in the address bar *(0.4.0)*
Type a program there, like `cmd`, `wt` or `code .`, and it runs in the open folder. A folder or file of that name wins.

### Make it yours

- **Layout editor**: the pencil in the title bar turns the window into an editor. Drag the sidebar sections and the
  buttons of the rows above and below the list where you want them, also from one row to another; take out what
  you do not use and add it back from what was left out. The sidebar can go on the right and its width is changed
  by dragging its edge.
- **Theme and color**, in Settings: light, dark or system, an accent color (yours too) and acrylic bars.
- **Theme file**, `%APPDATA%\Talis\theme.toml`, for the whole suite: colors, font, corners and row height.
- Both folders are plain text and documented in [CUSTOMIZING.md](../../shared/assets/CUSTOMIZING.md) (copied next
  to the theme as `AGENTS.md`), so you can ask an AI agent to change them.

## Windows integration

- **A single window.** Opening the program again (or `talis-files.exe D:\photos`) reuses the open window and
  opens the folder in a new tab. `--new-window` forces a separate one.
- **Keep running in the background** (installer, or Settings > Windows; off by default). The program starts with Windows
  without a window (`talis-files.exe --background`) and stays running when you close the last one, so the next folder
  opens in about 31 ms instead of the 125 ms of starting the program again. While it waits it uses about 42 MB. Turning the
  option off, updating or uninstalling ends it, and so does closing the window when it is off.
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
  painted in our own menu, with their submenus, under **More options**. Windows is only asked for them there, so
  the right click opens at once. Those the program already has are left
  out. They carry no icon.
- **Drag to other programs**, and **Eject** removable drives (right click the drive).

## Linux (in progress, not released)

It runs on **KDE Plasma with Wayland**, the only desktop it has been tried on. Build it from the source (see the
[suite's instructions](../../README.md#building-from-source)); `talis-files --setup` opens the installer, and the same
options are switches in **Settings** afterwards.

- **Talis Launcher** with the **Super** key pressed alone (assigned through Plasma's shortcut service; taking the key
  away in Settings gives it back to Plasma's own Super), and the power actions of the launcher. In Settings you choose
  the monitor it opens on.
- The **icon next to the clock** (a StatusNotifierItem, so it also appears in other desktops' trays): a click opens the
  launcher.
- **Network locations**: shared folders (`smb://`), **SFTP** and WebDAV, connected through KDE's `kio-fuse`.
- **Video and audio preview** with `ffmpeg` (it has to be installed), the same player for every format it opens.
- **Hidden** in a file's properties adds or takes off the dot at the start of its name, which is what hides a file on
  Linux.
- **Keep running in the background** and **launcher** start with the system: a desktop entry in `~/.config/autostart`, the
  same on any distribution or desktop.
- **Default file explorer**: the installer and Settings set Talis Files as the program that opens folders (the
  `inode/directory` type, through `xdg-mime`) and give it back the same way.

**Pending, and it matters**

- [ ] **The Super key and the launcher shortcut on other desktops.** Only Plasma lets a program assign a global key by
  itself; on GNOME, X11 sessions and tiling compositors the launcher has to be bound by the user to `talis-files --launcher --show`.
- [ ] The whole-computer search reads the NTFS index on Windows; on Linux it walks the folders, and what is created
  after a walk shows up in the next one.
- [ ] Right click menus with the actions of other programs (7-Zip, Git, Share...) do not exist on Linux yet.

## Updates

The installed application checks the releases on startup and, if there is a newer `files-v…` one, shows
**Update** at the bottom left: it downloads, checks the SHA-256, installs and reopens. The repository must be
public for this.

## Tests

```
cargo test
```

They cover file operations, archives, previews and the video player. Tests that need WinRAR are skipped if
missing.

## Layout

The installer window, the updater, the language and the colors are in [`shared/`](../../shared/src).

| File | Contents |
|------|----------|
| `src/main.rs` | State and logic: tabs, selection, actions, dialogs, background jobs |
| `src/ui.rs` | The GPUI interface |
| `src/ops.rs` | Copy, move and rename without overwriting |
| `src/recycle.rs` | The recycle bin |
| `src/git.rs` | Git status of each entry |
| `src/tags.rs` | Color tags |
| `src/recent.rs` | Windows recent files |
| `src/cloud.rs` | State of what is in OneDrive |
| `src/launcher.rs` | The launcher |
| `src/tray.rs` | Its global shortcut and the icon next to the clock |
| `src/zips.rs` | Archives as folders, extract and compress |
| `src/extras.rs` | Clipboard, previews, thumbnails, search and folder watching |
| `src/config.rs` | Settings: file, shortcuts, custom commands and what each menu holds |
| `src/ui/settings.rs` | The Settings screen |
| `src/index.rs` | Name index of all drives for instant search |
| `src/system.rs`, `src/shellmenu.rs` | Single window, Windows registration and Windows menu commands |

Tabs, sort order, view and window position are saved to `%APPDATA%\Talis Files\state.txt`.

## Performance

Measured on Windows 10 with a Ryzen 5 5600G, against Windows Explorer:

| | Talis Files | Explorer |
|---|-------------|----------|
| Window visible, from scratch | about 125 ms | 260-280 ms |
| Window visible, kept running in the background | 31 ms | 279 ms |
| Ready to use (what it shows stops changing), from scratch | 199 ms | 526 ms |
| Ready to use, kept running in the background | 72 ms | 526 ms |

Copying from C: to D: (an NVMe SSD), median of three runs, against the engine Explorer uses (driven through Windows' shell
object), robocopy and PowerShell's `Copy-Item`:

| | Talis Files | Explorer's engine | robocopy | robocopy, 16 threads | Copy-Item |
|---|--:|--:|--:|--:|--:|
| 10,000 small files (40 MB) | **1.89 s** | 15.46 s (8.2×) | 4.86 s | 1.89 s | 4.35 s |
| 100 files of 20 MB (2 GB) | **3.74 s** | 4.07 s | 3.81 s | 3.65 s | 3.83 s |
| One 2 GB file | **0.86 s** | 0.98 s | 1.02 s | 0.99 s | 0.87 s |

With big files every tool is limited by the disk. Small files (up to 16 MB) are copied eight at a time, which took the
10,000-file test from 3.98 s to 1.89 s; bigger ones go one by one. To repeat it, set `TALIS_BENCH_SRC` and `TALIS_BENCH_DST` and run
`cargo test --release -p talis-files copy_speed -- --ignored --nocapture`.

Memory: 57 to 65 MB. The index of 1.3 million names loads from disk in 57 ms and answers in 5-45 ms.

## Design

Colors, sizes, components and motion: [DESIGN.md](../../DESIGN.md).

## GPUI notes

- GPUI silently drops a text whose first font lacks the space character. The Lucide icon font lacks it, so
  `theme::lucide` (in `shared/`) puts a zero-width character in Inter in front and lowers the drawing to center it.
