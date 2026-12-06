---
title: Flint (tool)
editURL: https://github.com/luanti-org/flint/edit/master/docs/_index.md
---

> [!WARNING]
> This tool is in early dev/beta. use at your own risk and expect changes

flint is a CLI for working on mods, modpacks, games, and texture packs. run it from the package root or pass `--path`.

new to flint? see [getting started](getting-started/) to download a build.

| command | purpose |
|---|---|
| [format](format/) | format lua with stylua |
| [lint](lint/) | lint lua with selene, plus luanti specific lints and fixes |
| [modernize](modernize/) | apply every safe lint fix |
| [generate](generate/) | create/update package files from source and conf files |
| [convert](convert/) | convert models and translations between formats |
| [compress](compress/) | losslessly shrink png and ogg files |
| [update](update/) | install the newest development build |

see [config](config/) for `flint.toml` and [CI](ci/) for running in GitHub Actions.
