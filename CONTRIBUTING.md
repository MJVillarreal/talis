# Contributing

Bug reports and ideas are welcome as [issues](https://github.com/juanigarciadev/talis/issues). Security problems
are the exception: report them as the [security policy](SECURITY.md) says.

## A useful issue

- **A bug:** the program and its version, your Windows version, the steps to reproduce it, what you expected and
  what happened. A screenshot helps.
- **An idea:** what you are trying to do, not only the control you would add.

## Pull requests

Open an issue before writing the code, so that we agree on the change and your work is not lost.

## Development

How to set up the build is in [Building from source](README.md#building-from-source). Before sending a change:

```
cargo build --release
cargo test --release
```

## Rules for the code

- Code, comments and commit messages are in English. A commit subject says what changes for whoever uses it, such
  as `Talis Launcher: icons for pinned and recent programs`.
- Every text on screen has its English and Spanish versions: `tr("Open", "Abrir")`, or `trf!` with values.
- Small and fast: no new dependency for something a few lines can do, and nothing slow on the UI thread.
- The look follows [DESIGN.md](DESIGN.md): no control with a library's default appearance, a hand cursor on
  everything clickable, menu rows of one height with an icon each, and no middle dot as a separator.
- System changes stay in the current user (`HKCU`, `%LOCALAPPDATA%`, `%APPDATA%`), are turned on by the user and are
  removed on uninstall. Update the [security policy](SECURITY.md) when a program starts doing something new with
  the system or the network.
- A change someone will notice goes in the program's `CHANGELOG.md`, under its next version and in `### Features`,
  `### Fixes`, `### Changes` or `### Security`.
- Logic that can break has a test. Tests only touch files they create.

## License

What you contribute is published under the [MIT license](LICENSE).
