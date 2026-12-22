# Talis Files

## 0.4.2

### Fixes

- Undoing a delete brings the file back also when its folder was opened by its short name (`C:\Users\LAPTOP~1`),
  as happens with a user name that has a space.

## 0.4.1

### Fixes

- On Linux (KDE Plasma), with the default explorer on, `Win+E` opens Talis Files instead of the desktop's file manager.
  Turning it off gives the key back.

## 0.4.0

### Features

- **Linux (in progress).** Runs on KDE Plasma with Wayland: the launcher on the Super key, the icon next to the clock,
  network locations (shared folders, SFTP and WebDAV through KDE), video and sound preview with `ffmpeg`, and the
  default file explorer, all as switches in Settings.
- Folder vaults, finding duplicate files, filters typed in the search box and commands in the address bar.
- Drive space updates by itself.
- The launcher's power actions are one chip that unfolds the rest.
- The installer's options are now switches in Settings: no need to run the installer again.

## 0.3.4

- Video and sound preview now works for everyone, with nothing else to download: it uses the player Windows has,
  instead of mpv.
  - It has its own volume bar and appears together with the preview.
  - HEVC, AV1 and MPEG-2 need their extension from the Microsoft Store. A file Windows cannot play says it has
    no preview.
  - If you had added `mpv.exe` by hand, it is no longer used and you can delete it.
- Spanish texts are now neutral, without voseo.

## 0.3.3

- A click on the title of Favorites, Drives or Tags folds that section.
- The three dots next to Favorites add and remove what is in it, your own folders included.
- Switches, tabs and the launcher shortcut list are animated, like in Talis Replay.
- With acrylic on, the whole window is translucent, not only its bars, and a little less see-through.
- Icons sit in the middle of their buttons, and the two view buttons are as big as the rest.
- The fill of the Update button keeps inside its rounded corners.
- In Spanish, the rename action is now "Renombrar", as in Talis Replay.

## 0.3.2

### Changes

- A minimized window gives back the memory it is not using.
- Updates are signed: the program only installs a download whose minisign signature is valid, besides its SHA-256.
- If an update fails or the new version closes at once, the previous version comes back by itself and
  `setup-failed.log` says why. If even that fails, Windows opens folders again.
- The Update button fills like a progress bar and says "Downloading 42%" or "Installing…".
- Settings > About > Report a problem builds a report (version, Windows, window scale, latest errors, no file names),
  copies it and opens the GitHub form. Failed copies, moves and renames are noted in `talis.log` without names.
- A folder cannot be renamed while a copy is in progress.
- Small files (up to 16 MB) are copied eight at a time, so copying many of them takes half the time: 10,000 files went
  from 3.98 s to 1.89 s, as fast as robocopy with 16 threads. Bigger files still go one by one.
- **Keep running in the background** (installer and Settings > Windows, off by default): Talis Files starts with Windows
  without a window and stays running when you close the last one, so opening a folder takes about 31 ms
  instead of 125 ms for a whole start (Windows Explorer: 279 ms). It uses about 42 MB while it waits. Turning it off, updating or uninstalling ends it.
- A dark theme level (Standard, Deep, Black) in Settings > Appearance; Deep is now the default.
- The launcher searches again when its list of programs finishes loading, so what was typed early is not lost.

## 0.3.1

### Changes

- Every row of the menus is 30 px high, with or without an icon or a submenu.
- "More options" opens by hovering, as the other submenus do, and Windows is only asked for its commands then, so the
  right click menu still appears at once.

### Fixes

- Scroll bars (also in menus) are slimmer and sit at the edge, so they no longer cover shortcuts.

## 0.3.0

### Features

- Dragged files follow the pointer as a small heap of their thumbnails, with how many there are.
- Customize the layout: the pencil in the title bar turns the window into an editor. Drag the sidebar sections and
  the buttons of the rows above and below the list where you want them, also from one row to another, take out
  what you do not use and add it back from what was left out.
- Network locations: paste an address in the sidebar's "Network location" and Talis tells whether it is a shared folder or a
  WebDAV server, picks a free drive letter and connects through Windows. The account is only asked for when the one of the
  session is not enough.
- Filters for kind, size and date over the list while searching or browsing results: each chip opens a drop-down menu, and "Clear"
  removes them all.
- The sidebar can go on the right (in the layout editor) and its width is changed by dragging its edge, and so is the width of the preview panel.
- A home page: your favorites, the drives with their space, and the files opened lately.
- A preview panel on the right (Alt+P): a large preview of the selection, quick actions and its data.
- A tray to set files aside: drop them on its button, drag them out to any folder, or move or copy them all
  to the folder you are in. "Add to the tray" can go in the context menu.
- The sidebar collapses to its icons.
- A new tab asks where to go: recent folders, places, a path, or a folder inside the current one.
- Workspaces: save the open tabs under a name and open them again.
- Each drive in the sidebar shows its free space.
- A new Properties window: rename there, open, copy the path or check the SHA-256, and mark a file as read only
  or hidden.

### Changes

- A new frame: one background around a rounded panel, with the search box in the middle of the title bar, the tabs on their own row and
  Settings at the bottom of the sidebar.
- Many tabs narrow to stay in sight.
- Settings is split into sections, listed on the left.

### Fixes

- The list's scroll bar sits at the edge of the panel.

## 0.2.2

### Security

- Opening a folder that holds a Git repository can no longer run programs set in that repository's configuration.
  Update if you use earlier versions, above all with downloaded folders.

## 0.2.1

### Features

- Talis Launcher shows icons for pinned and recent programs.
- The recent programs can be turned off.

## 0.2.0

### Features

- Talis Launcher can open with the Windows key alone (off by default).
- Run what you type like `Win+R`, open Windows settings pages, sign out and hibernate.
- Pinned, recent and all programs; the launcher opens on the screen where the mouse is.
- `Tab` on a program: open, pin, run as administrator, open its location or uninstall.
- Choose which computer commands appear, each with its own color.

## 0.1.7

### Fixes

- The window no longer freezes while sending files to the Recycle Bin.

## 0.1.6

### Features

- Theme and color in Settings: light, dark or system, accent colors (yours too) and acrylic bars.
- A theme file for the whole suite, `%APPDATA%\Talis\theme.toml`.
- Choose the sidebar sections, the navigation buttons and the status bar.
- Redo (`Ctrl+Y`), pause a copy and search inside text and Office files.

### Fixes

- Everything clickable shows the hand cursor.

## 0.1.5

### Features

- Transfer by QR: download files on your phone.
- Undo deletes.
- A shorter context menu that you can edit.

### Fixes

- The context menu opens at once: Windows' commands are only asked for under **More options**.
- Right clicking a file that was not selected shows its own entries.
- Counts of one are written in singular.

### Security

- Releases publish the SHA-256 of the installer, and updates check it.

## 0.1.4

### Changes

- Sorting by date mixes folders with files, and it is the default order.

### Fixes

- Hover on the rows of the details list.
- The installer no longer points to Settings in programs that have none.

## 0.1.3

### Features

- Disk usage view.
- Pick the icons of commands and submenus from a grid.

### Fixes

- The program's own "Open in Talis Files" entry is hidden inside it.

## 0.1.2

No changes in the program.

## 0.1.1

### Features

- Talis Launcher: lock, sleep, restart and shut down.
- A removable tray icon and a choice of shortcut, which the installer shows with a button to try it.

## 0.1.0

First release: a file explorer with tabs, previews, instant search and a launcher, in English and Spanish.
