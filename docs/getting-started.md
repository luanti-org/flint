---
title: Getting started
editURL: https://github.com/luanti-org/flint/edit/master/docs/getting-started.md
---

## download

fetch the build for your platform from the latest [`dev` release](https://github.com/luanti-org/flint/releases/tag/dev), built on every commit:

| platform | download |
|---|---|
| windows x86_64 | [flint-x86_64-pc-windows-msvc.zip](https://github.com/luanti-org/flint/releases/download/dev/flint-x86_64-pc-windows-msvc.zip) |
| windows arm64 | [flint-aarch64-pc-windows-msvc.zip](https://github.com/luanti-org/flint/releases/download/dev/flint-aarch64-pc-windows-msvc.zip) |
| linux x86_64 | [flint-x86_64-unknown-linux-musl.tar.xz](https://github.com/luanti-org/flint/releases/download/dev/flint-x86_64-unknown-linux-musl.tar.xz) |
| linux arm64 | [flint-aarch64-unknown-linux-musl.tar.xz](https://github.com/luanti-org/flint/releases/download/dev/flint-aarch64-unknown-linux-musl.tar.xz) |
| macos apple silicon | [flint-aarch64-apple-darwin.tar.xz](https://github.com/luanti-org/flint/releases/download/dev/flint-aarch64-apple-darwin.tar.xz) |
| macos intel | [flint-x86_64-apple-darwin.tar.xz](https://github.com/luanti-org/flint/releases/download/dev/flint-x86_64-apple-darwin.tar.xz) |
| freebsd x86_64 | [flint-x86_64-unknown-freebsd.tar.xz](https://github.com/luanti-org/flint/releases/download/dev/flint-x86_64-unknown-freebsd.tar.xz) |

the linux builds are static, so they run on any distro. checksums are in [SHA256SUMS](https://github.com/luanti-org/flint/releases/download/dev/SHA256SUMS)

## install

extract the archive and put `flint` (`flint.exe` on windows) somewhere on your `PATH`, e.g. on linux:

```sh
tar -xJf flint-x86_64-unknown-linux-musl.tar.xz
mkdir -p ~/.local/bin
mv flint-x86_64-unknown-linux-musl/flint ~/.local/bin/
```

on macos, a downloaded binary is blocked since it isn't signed. remove the quarantine flag to allow it:

```sh
xattr -d com.apple.quarantine flint
```

check it works:

```sh
flint version
```

## usage

run flint from the root of a mod, modpack, game, or texture pack, or pass `--path`:

```sh
flint lint
flint format
flint compress
```

see the [commands](../) next.
