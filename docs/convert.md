---
title: Convert
editURL: https://github.com/luanti-org/flint/edit/master/docs/convert.md
---

converts from one format to another deterined by the extensions of the input and output:

```sh
flint convert models/mymod_mob.b3d models/mymod_mob.glb
flint convert models/mymod_monster.x models/mymod_monster.glb
flint convert models/mymod_table.obj models/mymod_table.lua
flint convert models/mymod_table.obj models/mymod_table.lua --scale 0.5
flint convert locale/mymod.de.tr locale/mymod.de.po
flint convert schems/house.we schematics/mymod_house.mts
flint convert schematics/mymod_tree.mts schematics/mymod_tree.lua
flint convert worlds/myworld/bxschems/castle.zip schematics/mymod_castle.mts
```

| from | to | what's made |
|---|---|---|
| `.b3d`, `.x` | `.gltf`, `.glb` | a glTF model, see [models to glTF](#models-to-gltf) |
| `.obj` | `.lua` | a node box of the model, see [obj to node box](#obj-to-node-box) |
| `.mts`, `.we`, `.lua`, `.zip` | `.mts`, `.we`, `.lua`, `.zip` | a schematic, see [schematics](#schematics) |
| `.tr` | `.po` | gettext translations, the same as the fix of [`luanti_legacy_tr_translation`](../lint/#package-lints). the file must be named `<textdomain>.<lang>.tr` |

| option | purpose |
|---|---|
| `--scale` | multiply the node box's coordinates by this, for `.obj` models. defaults to `1` |

an existing output file is overwritten. node box `.lua` files are formatted like [`flint format`](../format/) does, with its settings from [flint.toml](../config/).

## models to glTF

`.b3d` and `.x` models are read in, then written as glTF. b3d to gltf is based on [modlib](https://github.com/appgurueu/modlib)'s converter. meshes, normals, texture coordinates, bones and their weights, and keyframes are converted, along with the quirks of Luanti's loaders, so the model looks and moves like it did. `.glb` is recommended, as it's smaller.

usually only the file name in the mod needs changing:

* frame numbers stay the same, so `set_animation` ranges keep working
* `textures` keep applying to the same parts of the model
* the model faces the same way
* bone names stay the same, so bone overrides and attachments keep working

the exception is a static model used as a node's `mesh`: Luanti uses 1 unit per node for static `.b3d` and `.x` models, but 10 for glTF, so multiply the node's `visual_scale` by 10. animated models and entities use 10 units per node for both.

what Luanti ignores is left out, e.g. `.b3d` texture flags and `.x` material colors. a warning is printed for anything that changes how the model looks, e.g. meshes with more vertices than Luanti's glTF loader takes. only text `.x` files are supported, which is what Luanti mods use.

## obj to node box

ported from [objtonodebox](https://github.com/regulus79/objtonodebox). every connected part of the model, i.e. vertices joined by faces, becomes a box around it, so a model made of cuboids becomes a node box of those cuboids. the X axis is flipped, like Luanti does for `.obj` models, so the node box lines up with the mesh.

the result is a Lua file returning the node box, to use as is or copy into the node definition:

```lua
return {
	type = "fixed",
	fixed = {
		{ -0.5, 0.375, -0.5, 0.5, 0.5, 0.5 },
		{ 0.3125, -0.5, -0.4375, 0.4375, 0.375, -0.3125 },
	},
}
```

```lua
local node_box = dofile(core.get_modpath("mymod") .. "/models/mymod_table.lua")

core.register_node("mymod:table", {
	drawtype = "mesh",
	mesh = "mymod_table.obj",
	selection_box = node_box,
	collision_box = node_box,
	-- ...
})
```

## schematics

schematics convert between any of:

* `.mts`, Luanti's schematic files. all versions are read, and version 4 is written
* `.we`, [WorldEdit](https://content.luanti.org/packages/sfan5/worldedit/)'s `//save` files. all versions are read, and version 5 is written
* `.zip`, [blockexchange](https://content.luanti.org/packages/BuckarooBanzay/blockexchange/)'s `/bx_save_local` files, from the world's `bxschems` folder. `/bx_load_local <name>` loads `<name>.zip` from there, so name it with only letters, digits, `_`, `.` and `-`
* `.lua`, [aaschems](https://content.luanti.org/packages/Warr1024/aaschems/)' ASCII art, a schematic you can read and edit as text

not all formats support all features, so some may be lost in conversion.

| | `.mts` | `.we` | `.lua` | `.zip` |
|---|---|---|---|---|
| node probabilities, layer probabilities | ✓ | | ✓ | |
| per node force placement | ✓ | | ✓ | |
| metadata, e.g. chest inventories and sign text | | ✓ | | ✓ |
| leaving what's there anywhere | ✓ | ✓ | ✓ | only whole 16x16x16 parts |

WorldEdit places every node it saved, replacing what's there, and doesn't save air. so from `.we`, its air replaces what's there, and other nodes do when `force_placement` is passed to `core.place_schematic`. to `.we`, air that wouldn't replace anything is left out. blockexchange is the same, except that it places whole 16x16x16 parts, leaving out only parts with nothing but air. so to `.zip`, any spot in a part that would leave what's there becomes air. light (`param1`) isn't kept, as Luanti works it out again, and neither are blockexchange's node timers.
