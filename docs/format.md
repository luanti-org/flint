---
title: Format
editURL: https://github.com/luanti-org/flint/edit/master/docs/format.md
---

calls [stylua](https://github.com/JohnnyMorganz/StyLua)

configured by `[formatter]` in [flint.toml](../config/)

```sh
flint format
flint format --check
```

| option | purpose |
|---|---|
| `--check` | don't write anything, list the files that aren't formatted and fail if there are any. useful in [CI](../ci/) |
