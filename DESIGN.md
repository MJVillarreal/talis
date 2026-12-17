# Design system

For every program of the suite. Restrained, Apple style: neutral surfaces, a single blue accent, rounded corners, no ornaments and short
animations. What follows describes what is in the code; if something changes, change it here.

## Rules

1. **No loose colors in the interface.** Everything comes from `Palette` (`shared/src/theme.rs`), light and dark.
2. **Checked contrast.** `minimum_contrasts` (in `cargo test`) fails if a pair falls short: text 4.5:1,
   graphics 3:1, hover ≥1.25:1 and selection ≥1.6:1 over its base.
3. **What is pressed shows it:** `hover` under the mouse; while its context menu is open, it stays highlighted.
4. **What is pressed has a name:** `Role::Button` and `aria_label`; an icon-only button also has a description.
5. **"No animations" is respected** (from Windows or Settings): the duration becomes 0.

## Window

One `chrome` background for the title bar and the sidebar, with the content in a `surface` panel inside it (large
radius, 1 px `line` border, 8 px margin). The title bar holds the collapse button, the search box in the middle and
the window buttons. The tabs have their own row over the panel, with "+" and, on the right, the workspaces; with
many tabs they narrow so that all stay in sight. "+" asks where to go before opening (a centered list: typed path or
name, Enter for the picked row). Settings sits at the bottom of the sidebar, which collapses to a 52 wide strip of
icons (drives show their letter; names go to tooltips). The pencil next to it turns the window into the layout
editor: the sidebar and the rows of buttons become dashed zones whose pieces are dragged (36 px squares with a
small × at the corner), and the middle shows what is left out, the window switches and "Done".

The preview panel (right, 300 wide by default), the tray (strip above the status bar, 96 high by default) and the sidebar take their size from a 6 px edge that is dragged and shows a `line` color on hover; opening and closing glide in about a second with the animation setting. Search filters are rounded chips under the toolbar that open a `chrome` drop-down with a check on the current option. The panel starts with a thin row of navigation, path and view buttons, without boxes around them.

## Color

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

**Disk usage chart** (`theme::CHART`, the same in both themes): eight hues, one per slice of the first ring, shared
with its row in the list; each outer ring is mixed a bit more with `surface`, and `surface` separates the slices.

Outside the palette on purpose: the folder and file drawings (`theme.rs`), which are illustrations.

## Type

Inter (Regular, Medium, SemiBold), bundled with the program. Icons are Lucide.

| Size | Use |
|------|-----|
| 20 SemiBold | Settings title |
| 13.5 | General text (theme base) |
| 12.5 | Buttons with text and supporting text |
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
| Search box | 250 × 32 |
| Launcher | 620 wide, 58 bar, 46 rows, 10 gap |

No shadows in the main window (`theme.shadow = false`); the launcher, which floats alone, has them.

## Components

Reuse before creating. The installer and the theme are in `shared/`; the rest are in Talis Files:

| Component | Function | Notes |
|-----------|----------|-------|
| Icon button | `icon_button` (`ui.rs`) | Disabled at 35 % |
| Button with text | `pill` (`ui.rs`), `small_button` (`settings.rs`) | |
| Menu row | `menu_item`, `menu_item_colored` (`ui.rs`) | 15 icon, 12 gap, shortcut on the right |
| Windows command in the menu | `shell_item` (`ui.rs`) | 15 icon, 8 gap |
| Tag dot | `tag_dot` (`ui.rs`) | 8 × 8 |
| Tab | in `title_bar` (`ui.rs`) | Inactive `field`, hovered `hover`, current `selected` |
| OneDrive mark | `cloud_mark` (`ui.rs`) | 13 icon: cloud, check or double check |
| Group title | in `detail_rows` (`ui.rs`) | Row height, 12.5 SemiBold in `accent_text` |
| Folder, file and drive icon | `theme::icon` | |
| Installer | `setup::run` with a `Product` (`setup.rs`) | 460 × 560; 84 badge, option rows with radius 12, 40 primary button. For the whole suite |

**Menus:** the icon goes left of the text; destructive ones in `danger`. Submenus do not allow drawing their
row: their icon is an SVG included in `ui.rs` (`IMAGE_ICON`, `TAG_ICON`, `ARCHIVE_ICON`, `GROUP_ICON`), because
the library's icon pack does not have them all and a missing path shows as a gap.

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

The list is not animated when the window opens. A message that does not change (e.g. "No results") is not
animated again.
