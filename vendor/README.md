# Vendored dependencies

## tinyasr

- Source: <https://github.com/dkaraush/tinyasr>, commit `c2e03f26442ab2e4b9e14c3919a85eede2f86d84`, unmodified.
- License: Apache-2.0 (`tinyasr/LICENSE`).
- Contents: `src/`, `include/`, `Cargo.toml` and `LICENSE`. The upstream README, web demo and models are left out. `rustfmt.toml` is ours: it keeps `cargo fmt --all` from rewriting the upstream source.

It is vendored because crates.io only has 0.1.0, which is GPL-3.0-or-later, and a Cargo git dependency would clone about 2 GB of models. Switch to crates.io once an Apache-2.0 release is published there.
