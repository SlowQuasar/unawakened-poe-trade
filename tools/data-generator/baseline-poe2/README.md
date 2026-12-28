# PoE2 modifier baseline

`stats.ndjson` and `client_strings.js` from https://github.com/Kvan7/Exiled-Exchange-2 (MIT, see LICENSE),
commit a025aebee21c7cda8076186806df482bba791204, `renderer/public/data/{en,ko}`.

They carry hand-made rules (which of several modifiers with the same text belongs to an item).
`src/poe2/build.mjs` brings them up to date; do not edit them by hand.
