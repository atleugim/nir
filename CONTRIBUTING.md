# Contributing to nir

Thanks for helping out.

## Getting started

You need:

- The Rust version pinned in `rust-toolchain.toml`. `rustup` installs it on the first `cargo` call.
- [Mole](https://github.com/tw93/Mole), the CLI that does the cleaning.

Build and run, then run the same checks as CI before you open a PR:

```sh
cargo run -p nir
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace --locked
```

## Branches

- `dev` is the only long-lived branch and the default one.
- Start your branch from `dev` and name it `feat/…`, `fix/…`, `chore/…`, `docs/…` or `ci/…`.
- Nothing is pushed directly to `dev`. Everything goes through a PR.

## Commits

We use [Conventional Commits](https://www.conventionalcommits.org/): `type(scope): description`,
imperative, lowercase, no trailing period, header up to 72 characters.

- Types: `feat`, `fix`, `docs`, `style`, `refactor`, `perf`, `test`, `build`, `ci`, `chore`,
  `revert`.
- Scopes: the crate (`app`, `ui`, `theme`, `mole`, `system`) or `release`. `ci:`, `build:` and
  `docs:` take no scope.
- Add a body only when the header doesn't make the reason clear.
- Each commit builds and passes the checks on its own, and does one thing.

## Pull requests

- Target `dev`. The title follows the commit rules above, because the squash merge turns it into
  the commit on `dev`.
- Fill in the template: a sentence or two on why under Summary, and lowercase, imperative, one-line
  bullets under Changes that describe behavior rather than files.
- For visual changes, show before and after screenshots, in a dark and a light theme.
- State which platforms you ran it on (macOS, Windows).

## Safety

nir removes things from people's computers. Nothing is removed without a preview and a
confirmation, and a preview that can't be read turns removing off.

## Dependencies and licenses

Please discuss a new dependency in an issue before adding it. Prefer what is already in the tree.
Every dependency, font and icon pack must be under a license compatible with GPL-3.0-or-later.

## License

nir is licensed under the [GNU General Public License](LICENSE), version 3 or any later version.
By sending a contribution, you agree to license it under the same terms. You keep the copyright to
your work.
