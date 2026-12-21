# Talis

One portable program to get the whole suite: **[Download](https://github.com/juanigarciadev/talis/releases/download/hub-v0.2.1/Talis.exe)**.

- Shows each program, whether it is installed and in which version.
- Installs one or all of them: each opens its installer, so you choose its options.
- Updates the installed ones, with the download's progress.
- Needs no installation, and replaces itself with its newest version when opened.
- Also runs on Linux (in progress, tried on KDE Plasma with Wayland). The programs it lists have their own Linux status
  in their README: [Files](../files/README.md#linux-in-progress-not-released),
  [Shot](../shot/README.md#linux-in-progress-not-released) and [Notes](../notes/README.md#linux-in-progress).

Adding a program to the suite means adding it to `CATALOG` in `src/main.rs` and publishing a new version:
`./publish.sh hub 0.2.0`.
