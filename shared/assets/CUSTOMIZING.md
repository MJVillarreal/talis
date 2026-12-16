# Customizing Talis

This file is for you and for your AI agent: everything that can be changed without rebuilding the programs.
Ask your agent something like "read AGENTS.md in this folder and make Talis Files green and more compact".

Programs reload these files by themselves. If a file has a mistake, the program says which one and nothing breaks.

## The look of the whole suite: `%APPDATA%\Talis\theme.toml`

| Key | What it does | Default |
|-----|--------------|---------|
| `accent` | Color of buttons, focus and icons: `"blue"`, `"indigo"`, `"purple"`, `"pink"`, `"red"`, `"orange"`, `"green"` or any `"#rrggbb"` (adjusted so text stays readable) | `"blue"` |
| `acrylic` | The bars of Talis Files show what is behind the window, blurred | `false` |
| `font` | Name of an installed font | Inter |
| `roundness` | How round corners are: 0 is square, 1 normal, up to 2 | `1.0` |
| `row_height` | Height of the rows of the file list, 24 to 56 | `34` |
| `[dark]` / `[light]` | Any color below, for that theme only | |

Colors, written `"#rrggbb"`:

- Backgrounds: `surface` (content), `chrome` (sidebar, tabs, menus), `field` (inputs, cards), `track` (empty part of a bar).
- States: `hover`, `selected`, `line` (borders).
- Text: `text`, `dim` (secondary).
- Accent: `accent` (fills), `on_accent` (text on them), `accent_text` (accent used as text or icon).
- Others: `danger`, `danger_fill`, `git_staged`, `git_new`, `git_modified`, `git_conflict`.

Keep text readable: at least 4.5:1 of contrast against the background it sits on.

Talis Shot takes the colors of `[dark]` and `accent`, on the next capture. Font, roundness and row height are for
Talis Files.

## Talis Files: `%APPDATA%\Talis Files\config.toml`

The program writes it on the first change made in Settings. Whatever is missing takes its default.

```toml
[layout]
sidebar = ["favorites", "drives", "tags"]          # order of the sections; leave one out to hide it
sidebar_width = 216                                # 160 to 360
navigation = ["back", "forward", "up", "reload"]   # buttons left of the address bar
status_bar = true

[toolbar]
buttons = ["cut", "copy", "paste", "rename", "delete"]
new_folder = true
hidden_toggle = true
view_switch = true

[menu]
items = ["open", "-", "cmd:terminal", "-", "copy", "delete", "windows"]   # right click on an item
more = ["copy_path", "verify_hash", "-", "windows"]                       # its "More options"
background = ["new", "paste", "undo", "redo"]                             # right click on empty space

[shortcuts]
copy = "ctrl+c"            # several separated by comma; empty removes it

[[command]]                # your own actions
id = "terminal"
name = "Open terminal here"
icon = "terminal"          # any Lucide icon name
run = "powershell.exe"
args = ["-NoExit", "-Command", "Set-Location -LiteralPath '{dir}'"]
applies_to = "any"         # any, file or folder
extensions = []            # for example ["png", "jpg"]
show_window = true

[command_shortcuts]
terminal = "ctrl+shift+t"
```

In arguments: `{path}`, `{paths}` (all the selection, as separate arguments), `{name}`, `{stem}`, `{ext}`,
`{parent}`, `{dir}` and Windows `%VARIABLES%`.
