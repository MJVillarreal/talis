# Talis Shot

Screenshots you can draw on, without opening a window: press **Print Screen**, choose the area, mark it up and paste
it wherever you want. Part of the [Talis suite](../../README.md). It runs on Windows and, still in progress, on
[Linux](#linux-in-progress-not-released).

**[Download](https://github.com/juanigarciadev/talis/releases/download/shot-v0.2.0/TalisShot-Setup.exe)** `TalisShot-Setup.exe`,
run it and choose whether it starts with Windows, so the shortcut always works. That option, like the rest, can be
changed later from the menu of its icon next to the clock: there is no need to run the installer again.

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
- Pencil, line, arrow, box, **ellipse**, **numbered circle**, text, marker, **pixelate** and **blur**.
- **Box** and **ellipse** come outlined or filled. A filled box is a solid block: it hides what is under it for good,
  which pixelating and blurring (they can be reversed by someone patient) do not.
- **Numbered circles** count by themselves (1, 2, 3...): one click each, outlined or filled, and the number can be
  written in white, black, yellow, red or blue (**Auto** picks what suits the circle). Undo takes the last one away and
  the next gets its number back.
- **Pixelate** and **blur** change the capture under the area you drag; the wheel sets how strong, shown as a
  percentage. While you drag, only the area is outlined: the effect appears when you let go.
- Six colors at hand, and the swatch with a plus makes any other, which is remembered.
- A row under the toolbar holds what the tool in hand can set: outlined or filled, the color of the numbers, and what
  the wheel changes (**Size**, or **Strength** for pixelate and blur).
- The mouse wheel sets the thickness, and the cursor shows it before you draw.
- `Shift` keeps lines and strokes at 45° steps, and boxes and ellipses square and round.

### Text
- Fonts that come with every Windows: Segoe UI, Arial, Times New Roman, Consolas, Comic Sans MS and Impact.
- Edited like anywhere else: select with the mouse, `Shift` + arrows or `Ctrl+A`; `Shift+Enter` starts a new line.
- Click a text already written to edit it. Color, font and size apply to the whole text.
- Emoji, in color: type them with the Windows panel (`Win` + `.`). Flags show as two letters, as everywhere in Windows.

### Changing what you placed
- Click an element to select it (with no tool chosen, you can drag it at once).
- Drag it to move it, pull the round handle above it to rotate it (`Shift` for steps of 15°), and pull its corners or
  ends to resize it. Numbered circles, pixelate and blur do not turn.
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
| Pencil, line, arrow, box, ellipse, number, text, marker, pixelate, blur | `P` `L` `A` `R` `E` `N` `T` `M` `X` `B` |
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
- **Start with Windows** is a switch in that same menu.
- The screen is frozen as it is when the shortcut is pressed; the mouse pointer is not included.

## Linux (in progress, not released)

It runs on **KDE Plasma with Wayland**, the only desktop it has been tried on. Nothing stays running: the Print Screen key
starts it, it takes the picture through the system's portal, and it ends with the capture.

- `talis-shot --setup` installs it for the current user; `talis-shot --settings` (or **Settings** in the menu of its
  entry) changes its options later, as switches that apply at once. The **Print Screen key** option asks Plasma which
  program has the key today (Spectacle, for most people), takes it from there keeping that program's other keys, and
  gives it back exactly as it was when the option is turned off or with `talis-shot --uninstall`.
- The same marks, colors, row of options and shortcuts as on Windows, except the text tool (below). `Enter` or `Ctrl+C`
  copies (through `wl-copy`, which keeps the picture on the clipboard after the program ends), `Ctrl+S` saves in
  `~/Pictures`, undo and redo work as usual.
- **Every monitor stays frozen** with one selection over all of them: it can cross monitors and be moved from one to
  another. The toolbar goes on the monitor that has the bottom right corner of the selection. A monitor turned to
  portrait is found by the picture it has to fill, since Wayland tells its size as if it were not turned.
- With a tool in hand, the cursor shows a circle as big as the stroke, with the tool beside it. The cross of the
  system's cursor stays in its middle: GPUI cannot hide it.

**Pending, and it matters**

- [ ] **The shortcut on other desktops.** Only Plasma lets a program assign a global key by itself, so on any other desktop
  Print Screen is not set up: the user has to bind `talis-shot --capture` to a key. To do:
  - GNOME: assign it with `gsettings` (custom keybindings), also asking who has the key today.
  - Everything else (Cinnamon, XFCE, Hyprland, sway...): the installer shows the exact command to bind, and the name of the
    program that has Print Screen if it can be told.
  - X11 sessions, which none of this has been tried on.
- [ ] The **text** tool, selecting, moving and rotating what was placed, and sharing by QR.
- [ ] Choose the monitor with the mouse on it: Wayland does not say where the pointer is, so every monitor is frozen and the
  first click picks one.
- [ ] Compositors without the layer-shell protocol (GNOME's Mutter does not have it): the capture screen needs another way
  to cover the monitors.
- [ ] If the portal refuses the picture, Spectacle (when installed) is used as a fallback; there is no other.

## Building

`cargo build --release -p talis-shot` (see the [suite README](../../README.md#building-from-source) for the setup).
On Windows the capture screen is drawn with Win32 and GDI+, so what you see is exactly what gets copied; only the
installer uses GPUI. On Linux everything is GPUI, and the picture that is copied is made again from the capture and the
marks (`raster.rs`), not taken from the screen.
