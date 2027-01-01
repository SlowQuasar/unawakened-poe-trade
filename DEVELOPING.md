# How this works

The app is one native Windows program written in Rust, in [`native/`](./native).

- `native/app`: the program: windows, hotkeys, overlay, settings, updates
- `native/crates/item`: reads item texts
- `native/crates/trade`: talks to the trade site and keeps its rate limits
- `native/data`: item data of PoE1 and PoE2, carried inside the program
- `native/installer`: makes the installer and the files of a release
- `tools/data-generator`: makes the item data from the game files
- `tools/currency-icons.py`: makes the currency icons

Versions up to 3.30.14 were made with Electron. Their code is at the tag `v3.30.14`. They update to the
native version with `latest.yml`, and the installer removes them, so keep both.

# How to develop

```shell
cd native
cargo test
cargo run -p unawakened-native
```

# How to build

Needs Node.js and NSIS (`NSIS_DIR` is its folder).

```shell
cd native
node installer/package.mjs --electron-update
node installer/test.mjs
```

# How to make the PoE1 modifiers

```shell
cd tools/data-generator
npm ci
node src/stats/build.mjs "D:\Kakaogames\Path of Exile\Content.ggpk"
node --test src/stats/*.test.mjs src/poe2/*.test.mjs
```

The result is in `out/staging`. When the tests pass, copy it to `native/data/poe1`. Corrections belong in
`src/stats/fixes.mjs`, not in the data, or the next run loses them.

# How to make the PoE2 data

```shell
cd tools/data-generator
node src/poe2/build.mjs "C:\Daum Games\Path of Exile2\Content.ggpk"
python src/poe2/runes.py
```

The result goes straight to `native/data/poe2`. The second command makes the pictures of the expedition runes and
needs Python with Pillow.

# How to release

1. Set the version in `native/app/Cargo.toml` to `<year>.<month>.<number>`.
2. Write the Korean notes in `release-notes/v<version>.md`.
3. Push the tag `v<version>`. [native.yml](./.github/workflows/native.yml) builds and publishes it.
