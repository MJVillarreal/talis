# Design system

For every program of the suite. Restrained, Apple style: neutral surfaces, a single accent (blue unless the user picks
another), rounded corners, no ornaments and short animations. What follows describes what is in the code; if something
changes, change it here in the same commit.

A new program starts from [`shared/`](shared/src): see [Starting a program](#starting-a-program) and [Shared code](#shared-code).

## Rules

1. **No loose colors in the interface.** Everything comes from `Palette` (`shared/src/theme.rs`), light and dark.
2. **Checked contrast.** `minimum_contrasts` (in `cargo test`) fails if a pair falls short: text 4.5:1,
   graphics 3:1, hover ≥1.25:1 and selection ≥1.6:1 over its base.
3. **What is pressed shows it:** `hover` under the mouse; while its context menu is open, it stays highlighted.
4. **What is pressed has a hand cursor** and a name: `Role::Button` and `aria_label`; an icon-only button also has a description.
5. **Nothing with a library's default look.** Switches, choices and dropdowns are the shared ones. Check with a screenshot.
6. **"No animations" is respected** (from Windows or the program's setting): the duration becomes 0.
7. **The same thing looks and reads the same everywhere:** before writing a control or a label, find how another
   program of the suite already does it.
8. **Controls of a group have the same size,** the same gap (4) and their drawing centered both ways.
9. **No middle dots** as separators, in the interface or in texts.
10. **Light on the PC:** nothing is loaded before it is used, and a minimized window gives its memory back.
11. **A view fills the window,** also maximized: no column of fixed width in the middle. What does not need the width
    goes in more columns. Bars, search and content share their left and right edges. The groups of a toolbar do not
    drift apart: past the width where they sit well, they stay together on the left.
12. **A text field has the size of the text around it:** `controls::field`, not the library's field on its own.

Rules 11 and 12 are checked by `views_fill_the_window_and_fields_share_their_text_size` (in `cargo test`). Look at
every new view with a screenshot maximized as well as small.

## Words

English by default and Spanish when Windows is in Spanish: every visible text goes through `tr(en, es)` or
`trf!`. Spanish is neutral, without voseo: prefer saying what happens (impersonal or infinitive) over giving orders. The same action has the same word and drawing everywhere:
Edit / Editar, Copy / Copiar, Rename / Renombrar, Delete / Eliminar, Save copy / Guardar copia, Cancel / Cancelar.

## Window

Every window draws its own title bar, with its own minimize, maximize (or restore, `theme::RESTORE`) and close
buttons, the ones of `window::buttons` (rounded squares away from the edges); close turns `danger_fill` under the mouse. A program with more than one view puts its tabs on the left of
that bar.

### Talis Files

One `chrome` background for the title bar and the sidebar, with the content in a `surface` panel inside it (large
radius, 1 px `line` border, 8 px margin). The title bar holds the collapse button, the search box in the middle and
the window buttons. The tabs have their own row over the panel, with "+" and, on the right, the workspaces; with
many tabs they narrow so that all stay in sight. "+" asks where to go before opening (a centered list: typed path or
name, Enter for the picked row). Settings sits at the bottom of the sidebar, which collapses to a 52 wide strip of
icons (drives show their letter; names go to tooltips). The pencil next to it turns the window into the layout
editor: the sidebar and the rows of buttons become dashed zones whose pieces are dragged (36 px squares with a
small × at the corner), and the middle shows what is left out, the window switches and "Done".

The preview panel (right, 300 wide by default), the tray (strip above the status bar, 96 high by default) and the sidebar take their size from a 6 px edge that is dragged and shows a `line` color on hover; opening and closing glide in about a second with the animation setting. Search filters are rounded chips under the toolbar that open a `chrome` drop-down with a check on the current option. The panel starts with a thin row of navigation, path and view buttons, without boxes around them.

**Sidebar sections** fold with a click on their title (a chevron shows on hover, or always when folded); "Favorites"
has a three-dots menu to choose what it lists.

**Acrylic** (Settings, only Talis Files) lets what is behind the window show through all of it, at three strengths:
bars 0xBF, fields, tabs and selection 0x99, the card with the files 0x59.

## Color

The colors below are the `standard` depth of the dark theme. The dark theme has three (`theme::DEPTHS`), and the
default is **deep**, which darkens `chrome #111113`, `surface #0b0b0d`, `field #29292c`, `track #030304`,
`hover #2d2d31`, `selected #3f3f44` and `line #1f1f23`; `black` goes further. There are seven accents
(`theme::ACCENTS`), and the user can change colors, font, roundness and row height in `theme.toml`, which is of the
whole suite (`shared/assets/CUSTOMIZING.md`). So read them from `palette(dark)`, never copy a number.

| Token | Dark | Light | Use |
|-------|------|-------|-----|
| `surface` | `#1c1c1e` | `#ffffff` | Content and bars |
| `chrome` | `#252527` | `#f2f2f7` | Sidebar, tabs, menus |
| `field` | `#303033` | `#e6e6ec` | Fields and cards |
| `track` | `#101012` | `#c0c0c8` | Background of a progress bar |
| `hover` | `#3a3a3c` | `#d8d8da` | Mouse over |
| `selected` | `#4c4c4e` | `#bebec0` | Chosen in panels, bars and menus |
| `line` | `#38383c` | `#d2d2d8` | Borders and separators |
| `text` | `#f2f2f7` | `#1c1c1e` | Text |
| `dim` | `#a8a8b0` | `#5a5a62` | Secondary text |
| `accent` | `#0a64c8` | `#0a64c8` | Selected files (with `on_accent`) and bars |
| `accent_text` | `#4aa3ff` | `#0a64c8` | Accent as text, icon or line |
| `on_accent` | `#ffffff` | `#ffffff` | Text on `accent` |
| `danger` | `#ff5a50` | `#c8102e` | Destructive actions and errors |
| `danger_fill` | `#c42b1c` | `#c42b1c` | Background of the close window button |
| `git_staged` | `#8ab8ff` | `#1a55b0` | Git: staged |
| `git_new` | `#5fd39a` | `#0d5e36` | Git: new |
| `git_modified` | `#f0ac4c` | `#7a4700` | Git: modified |
| `git_conflict` | `#ff8a80` | `#a00d24` | Git: conflict |

**Tags** (`tags::COLORS` in Talis Files, the same in both themes): red `#E5484D`, orange `#C96A1A`, green `#259462`,
blue `#4A80E8`, purple `#9D6CE8`.

**Launcher commands** (`theme::BADGE_*`, the same in both themes): shut down red, restart yellow, lock blue,
sleep moon blue; each a filled rounded square with its drawing.
With nothing typed, one small chip with the power icon sits in the middle under the results (30 high). Pressing it unfolds the six to
both sides, with a fade, and the chip turns into a cross that folds them again; it never moves. Each chip is an icon beside its name (the word
that finds it in the current language), and the most used (shut down, restart, lock) are the nearest to the middle. Shut down, restart and sign out
ask for a second click (the chip says "Confirm").

**Disk usage chart** (`theme::CHART`, the same in both themes): eight hues, one per slice of the first ring, shared
with its row in the list; each outer ring is mixed a bit more with `surface`, and `surface` separates the slices.

Outside the palette on purpose: the folder and file drawings (`theme.rs`), which are illustrations.

## Type

Inter (Regular, Medium, SemiBold), bundled with the program. Icons are Lucide.

| Size | Use |
|------|-----|
| 20 SemiBold | Settings title |
| 17 SemiBold | Title of a dialog |
| 13.5 | General text (theme base) |
| 13 | Dropdowns |
| 12.5 | Buttons with text and supporting text |
| 12 | Data under a name, hints |
| 11.5 | Secondary data and shortcuts in menus (at 60 %) |
| 10.5 | Git mark |

## Sizes

| | Value |
|---|---|
| Normal radius (buttons, rows, fields) | 8 |
| Large radius (containers) | 12 |
| Launcher: bar and panel / rows | 16 / 10 |
| File list row | 34 |
| Sidebar: width / row | 216 / 30 |
| Icon button | 32 × 30, 16 icon |
| Button with text | 30 high (28 in Settings) |
| Search box | 250 × 32 (Replay: the whole row, 34 high) |
| Switch | 40 × 22 |
| Dropdown | 32 high, rows 30, at most 260 high |
| Dialog button (`modal::pill`) | 30 high, 16 at the sides |
| Launcher | 620 wide, 58 bar, 46 rows, 30 command chips, 10 gap |

Every radius goes through `theme::round`, so that the user's roundness applies. No shadows in the window itself
(`theme.shadow = false`); what floats over it (menus, dropdowns, the launcher) has them.

## Shared code

Reuse before creating. In `shared/src/`, for any program:

| Module | What it gives |
|--------|---------------|
| `theme` | `Palette`, depths and accents, `lucide` (icons, already centered), `round`, `font`, `load_look`, `load_fonts`, `apply`, the file and folder drawings |
| `controls` | `toggle`, `segmented` (tabs and choices with a sliding highlight), `select` (dropdown), `icon_button`, `animated` / `set_animated` |
| `player` | Video and sound with Windows' media engine (`Player`), and its bar (`bar`): play, time, position and volume |
| `window` | `buttons`: minimize, maximize or restore and close |
| `picker` | A color of one's own (`ColorPicker`, emits `Picked`) |
| `modal` | `popup` (dimmed background and a panel that rises in and drops out), `question` (confirmation), `pill` (its buttons) |
| `recycle` | Deleting to the Recycle Bin |
| `i18n` | `tr`, `trf!`, `spanish` |
| `setup` | The installer of the suite: `run` with a `Product`. 460 × 560; 84 badge, option rows with radius 12, 40 primary button |
| `install` | Installing for the current user: folders, Start menu, "Installed apps", replacing the .exe and rolling back |
| `update` | Updates from the GitHub releases: check, download, verify the signature, apply |
| `memory` | `give_back_when_minimized` |
| `log` | The log and the problem report, without file names |
| `share`, `qr` | Sending files to a phone over the local network |

**Still in one program.** When a second one needs any of these, move it to `shared/` instead of writing it again;
those already written twice are the first to move.

| Pattern | Where it is |
|---------|-------------|
| Context menu of its own | Files (`ui.rs`), Replay (`library.rs`): twice |
| Confirmation before deleting of Files | Its own; the rest use `modal::question` |
| Window buttons of the hub | Its own, flush with the edge; the rest use `window::buttons` |
| Icon button of Files | Its own; the rest use `controls::icon_button` |
| Selection by dragging, Ctrl and Shift | Files, Replay (`select.rs`): twice |
| Tooltip, tag dot, OneDrive mark, group title | Files |

**Menus:** the icon goes left of the text, all rows the same height (30), destructive ones last and in `danger`. A
right click opens at the pointer; a three-dots button, above itself. A press outside only closes it. In Talis Files,
submenus do not allow drawing their row: their icon is an SVG included in `ui.rs` (`IMAGE_ICON`, `TAG_ICON`,
`ARCHIVE_ICON`, `GROUP_ICON`), because the library's icon pack does not have them all and a missing path shows as a gap.

**Cards** (Replay's clips): the whole card is the thing to press, lit with `field` 6 past its edges under the mouse
and while its menu is open. What has its own click (name, buttons) keeps it. A name is renamed in place, in the same
box it is shown in.

**Messages** that report something just done ("Ready to paste") go away on their own after 3 seconds.

**Brand marks** (Discord, for its copy) are used unchanged and only to say where something goes.

**Talis Shot** draws its bar with GDI+ and the same palette (dark, over anyone's screen): bar `chrome` with radius 12,
text in Inter Medium (TrueType, GDI+ cannot read OTF), 32 buttons with radius 8, chosen `accent`, under the mouse `hover`. The six drawing colors are content, not interface.

## Motion

The base is **180 ms**, with ease-out (`1 - (1-t)³`).

| What | Duration |
|------|----------|
| Launcher (enter, grow, change mode) | base |
| Dialogs | 1.3 × base |
| Folder change and closing a pane | 1.4 × base |
| Reordering favorites | 200 ms |
| Shared controls (switch, segmented, dropdown) | 160 ms |
| Replay: menu of a clip / confirmation | 160 ms / 260 ms |
| Right click menus (`talis_shared::menu`), filter lists, color panel | 160 ms |
| Notes: tabs and rows that come or go / change of view | 200 ms / 250 ms |

The list is not animated when the window opens. A message that does not change (e.g. "No results") is not
animated again.

## Starting a program

1. A crate in `apps/<name>` that depends on `talis-shared`; its icon as `build.rs` of another program does it.
2. On start: `theme::load_look()`, `gpui_platform::application().with_assets(gpui_kit_assets::Assets)`,
   `gpui_component::init`, `theme::load_fonts`, `memory::give_back_when_minimized()`; in the window,
   `theme::apply(dark, ...)` and a transparent title bar.
3. Installer and updates: a `setup::Product` and an `update::Source`, as in `apps/replay/src/install.rs`.
4. Publishing: add it to `publish.sh`, to the hub's list and to both READMEs; give it a `CHANGELOG.md`.
