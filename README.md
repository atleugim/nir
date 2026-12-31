# nir

A native desktop app to clean, optimize and uninstall, on top of the
[Mole](https://github.com/tw93/Mole) CLI. Written in Rust with
[GPUI](https://github.com/zed-industries/gpui).

nir is in early development and only runs on macOS for now. Windows is planned.

- **Clean:** preview and remove caches, logs and leftovers.
- **Optimize:** preview and run system maintenance tasks.
- **Uninstall:** see what an app leaves behind, choose which of your data goes, and move it to the
  Trash. Homebrew deletes the apps it installed for good, and may also delete dependencies that are
  no longer needed.
- **Projects:** move dependencies and build output to the Trash.

Nothing is removed without a preview and a confirmation. Clean removes files permanently, and can
empty the Trash.

## Build from source

You need [Rust](https://rustup.rs), the Xcode command line tools, and Mole 1.78.0 or later:

```sh
brew install mole
cargo run -p nir
```

Check a change with:

```sh
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

## License

[GPL-3.0-or-later](LICENSE). nir is not affiliated with Mole.
