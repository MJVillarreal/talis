# Talis Notes

Notes in markdown or plain text. **[Download](https://github.com/juanigarciadev/talis/releases/download/notes-v0.1.1/TalisNotes-Setup.exe)** for Windows. Part of the [Talis suite](../../README.md).

## What it does

- A first screen with the pinned and the last written notes, search in names and contents, `#tags` and today's note.
- Markdown shaped in place: the signs show only in the line being written. Headings, lists, tasks, quotes, tables
  (`Tab` goes from cell to cell) and pictures pasted with `Ctrl+V`.
- Bold, italic, underline, strikethrough, highlight and color, from the bar, the right click menu or `Ctrl+B`, `I`, `U`.
- Links between notes (`[[` or the link button), what links to the one on screen, and a graph of all or of one.
- Tabs, undo over the whole note, and the last note opens again. If another program changes a note while it is open,
  its version is kept in a file beside it.

## Settings

The gear on the first screen opens **Settings**: the installer's option (offering Talis Notes in "Open with" for notes)
is a switch there, applied at once. There is no need to run the installer again.

## Linux (in progress)

It runs on **KDE Plasma with Wayland**, the only desktop it has been tried on. `talis-notes --setup` installs it for the
current user (desktop entry and icon), it opens as a single window, and `talis-notes --settings` opens the same
Settings as the gear. Notes live in `~/Documents/Talis Notes` unless opened from elsewhere.

## Your notes are yours

To leave, open the folder and take them: there is nothing to export.

- Notes are ordinary `.md` and `.txt` files, in `Documents\Talis Notes` or wherever they were opened from.
- No database and no format of its own. What it does not understand (a table, say) is shown as text and saved as it was.
- Links are written `[[Name]]` or `[[Name|words]]`, as Obsidian does. Underline and color use the small HTML that
  markdown allows (`<u>`, `<span style="color:…">`); a program that does not draw it shows the tags.
- Only the list of pinned notes, the ones opened from other folders and the font are kept apart, in
  `%APPDATA%\Talis Notes`. Losing them loses no text.
- The license is MIT: anyone may take the code, change it and share their own version.
