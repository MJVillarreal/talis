# Talis Shot

Screenshots you can draw on, without opening a window: press **Print Screen**, choose the area, mark it up and paste
it wherever you want. Part of the [Talis suite](../../README.md).

**[Download](https://github.com/juanigarciadev/talis/releases/download/shot-v0.1.6/TalisShot-Setup.exe)** `TalisShot-Setup.exe`,
run it and choose whether it starts with Windows, so the shortcut always works.

![The capture screen: a selected area with a marker, a covered key, a box, an arrow, text and the toolbar](docs/capture.png)

**Everything stays editable** until you copy it: select what you placed to move, rotate or restyle it.

![A rotated text selected, with the row of fonts under the toolbar](docs/editing.png)

## Using it

Press **Print Screen** (or the shortcut you choose with **Change shortcut…** in the menu of the icon next to the clock) and the desktop freezes. Drag to choose an area (a single click takes the whole monitor), draw
on it and press `Ctrl+C`. A click on the icon next to the clock also captures.

If another program holds Print Screen (Lightshot, OneDrive...), close it or turn that shortcut off in it: Talis Shot
takes the key within a few seconds.

## Features

### Drawing
- Pencil, line, arrow, box, text, marker and cover.
- **Cover** paints a solid block over what must not be seen: a blur can be undone by someone patient, this cannot.
- Six colors at hand, and the swatch with a plus makes any other, which is remembered.
- The mouse wheel sets the thickness, and the cursor shows it before you draw.
- `Shift` keeps lines and strokes at 45° steps, and boxes square.

### Text
- Fonts that come with every Windows: Segoe UI, Arial, Times New Roman, Consolas, Comic Sans MS and Impact.
- Edited like anywhere else: select with the mouse, `Shift` + arrows or `Ctrl+A`; `Shift+Enter` starts a new line.
- Click a text already written to edit it. Color, font and size apply to the whole text.
- Emoji, in color: type them with the Windows panel (`Win` + `.`). Flags show as two letters, as everywhere in Windows.

### Changing what you placed
- Click an element to select it (with no tool chosen, you can drag it at once).
- Drag it to move it, pull the round handle above it to rotate it (`Shift` for steps of 15°), and pull its corners or
  ends to resize it.
- The color swatches and the wheel change it, `Delete` removes it.
- Undo and redo cover all of it.

### Sharing
The **Share** button offers **QR code**: scan it with the phone's camera and download the capture in its browser,
with nothing to install. Both must be on the same network. It is offered only while the QR is up, behind a random
address, over plain HTTP (not encrypted: avoid public networks). The first time, the Windows firewall may ask.

## Shortcuts

Rest the mouse on a button and it tells you its name and shortcut.

| To | Press |
|----|-------|
| Capture | `Print Screen` |
| Pencil, line, arrow, box, text, marker, cover | `P` `L` `A` `R` `T` `M` `H` |
| Colors, and your own | `1` to `6`, and `7` |
| Next font (while writing) | `Tab`, or `Shift+Tab` to go back |
| Copy and close | `Ctrl+C` or `Enter` |
| Save as PNG | `Ctrl+S` |
| Share | `Ctrl+Shift+S` |
| Stop sharing | `Esc` |
| Undo, redo | `Ctrl+Z`, `Ctrl+Y` or `Ctrl+Shift+Z` |
| Remove what is selected | `Delete` |
| Select the whole monitor | `Ctrl+A` |
| Leave (asks first if something is drawn) | `Esc` or right click |

## Good to know

- **Nothing goes to the internet:** there is no upload and no account. Sharing by QR goes straight to the phone.
- It speaks English, or Spanish when Windows is in Spanish.
- It updates itself: on starting it installs the newest version, and **Update** in its menu next to the clock does it at any moment. It is removed from *Installed apps* in Windows.
- The screen is frozen as it is when the shortcut is pressed; the mouse pointer is not included.

## Linux (in progress, not released)

It runs on **KDE Plasma with Wayland**, the only desktop it has been tried on. Nothing stays running: the Print Screen key
starts it, it takes the picture through the system's portal, and it ends with the capture.

- `talis-shot --setup` installs it for the current user. The **Print Screen key** option asks Plasma which program has the
  key today (Spectacle, for most people), takes it from there keeping that program's other keys, and gives it back exactly
  as it was when the option is turned off or with `talis-shot --uninstall`.
- Pencil, line, arrow, box, marker and cover, six colors, undo and redo. `Enter` or `Ctrl+C` copies (through `wl-copy`,
  which keeps the picture on the clipboard after the program ends), `Ctrl+S` saves in `~/Pictures`.

**Pending, and it matters**

- [ ] **The shortcut on other desktops.** Only Plasma lets a program assign a global key by itself, so on any other desktop
  Print Screen is not set up: the user has to bind `talis-shot --capture` to a key. To do:
  - GNOME: assign it with `gsettings` (custom keybindings), also asking who has the key today.
  - Everything else (Cinnamon, XFCE, Hyprland, sway...): the installer shows the exact command to bind, and the name of the
    program that has Print Screen if it can be told.
  - X11 sessions, which none of this has been tried on.
- [ ] Choose the monitor with the mouse on it: Wayland does not say where the pointer is, so every monitor is frozen and the
  first click picks one.
- [ ] The **text** tool, selecting, moving and rotating what was placed, a color of one's own, and sharing by QR.
- [ ] Compositors without the layer-shell protocol (GNOME's Mutter does not have it): the capture screen needs another way
  to cover the monitors.
- [ ] If the portal refuses the picture, Spectacle (when installed) is used as a fallback; there is no other.

## Building

`cargo build --release -p talis-shot` (see the [suite README](../../README.md#building-from-source) for the setup).
The capture screen is drawn with Win32 and GDI+, so what you see is exactly what gets copied; only the installer
uses GPUI.
