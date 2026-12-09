# SigmaOS-quilt

`quilt`-compatible patch-series stack manager for the SigmaOS
Debian-compat layer. Manages `patches/series` + `.pc/` applied-state
with the same on-disk contract as quilt, applying patches through the
system `patch(1)` binary.

Category: system
Kind: command
Language: Rust

## Usage

```sh
quilt series
quilt push          # apply next patch
quilt pop           # reverse top patch
quilt push -a       # apply all remaining
quilt new fix.patch
quilt import name.patch file.diff
```

## Build & Test

```sh
cargo build
cargo test
cargo clippy --all-targets -- -D warnings
cargo fmt --check
```
