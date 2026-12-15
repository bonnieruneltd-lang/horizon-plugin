# Chunk data golden fixtures (I2a)

Frozen bytes for the protocol-763 `Chunk Data and Update Light` payload
(`crates/horizon-server/src/world/`). They are compared by
`crates/horizon-server/tests/chunk_goldens.rs`; nothing is regenerated at build
time.

**Changing a file here is a reviewed protocol change.** Say in the PR what the
new bytes mean and why the layout changed.

## What each file pins

| File | Bytes | What it pins |
| --- | --- | --- |
| `section_single.hex` | 8 | A whole section: count 4096, single-value palette (0 bits, stone), biome container (0 bits, biome 1). |
| `section_indirect.hex` | 2060 | Count 4096, 4 bits, three-entry palette in first-seen order `[iron_ore, stone, deepslate]`, 256 packed longs. |
| `section_direct.hex` | 4696 | Count 3754, 9 bits, no palette on the wire, 586 packed longs (`4096 / 7` longs, one bit wasted per long). |
| `section_empty.hex` | 8 | The canonical empty section: count 0, single-value air, no data array, biome 0. |
| `column_0_0.hex` | 14404 | The whole fixture column body: x/z, heightmaps, 24 sections, block entities, light. |

`column_0_0.hex` is the *body* (the builder's output with the fixture's palette
policies). The packet is the one-byte VarInt id from
`horizon_ui::clientbound::CHUNK_DATA` followed by this body; the test asserts
that prefix separately.

## How the bytes are derived

Every field comes from the wiki.vg 1.20.1 (protocol 763) description of the
chunk packet and the deterministic fixture in
`crates/horizon-server/src/world/fixture.rs`, not from the encoder's output.
Derivation of `column_0_0.hex`, in order:

1. `Int` chunk x = 0, `Int` chunk z = 0.
2. Heightmaps: an unnamed network NBT compound (`0a 0000`) with four
   `TAG_Long_Array` entries in `BTreeMap` order — `MOTION_BLOCKING`,
   `MOTION_BLOCKING_NO_LEAVES`, `OCEAN_FLOOR`, `WORLD_SURFACE`. Each holds 37
   longs: 256 entries at `ceil(log2(384 + 1)) = 9` bits, `64 / 9 = 7` entries per
   long, so `ceil(256 / 7) = 37`. Entry `x + z * 16` is `y - min_y + 1`, so the
   fixture's two values are 47 and 48 (the top of section 2 is air in columns
   where `(z * 16 + x) % 12 == 0`).
3. `VarInt` size of the section data array, then one section per 16 blocks of the
   384-block column (24 sections), each `Short` non-air count, block-state
   paletted container, biome paletted container.
4. `VarInt` block-entity count = 0.
5. `Boolean` trust edges = 1.
6. Four bitsets: sky `{1, 2, 3}`, block `{}`, empty sky
   `{0, 4..=25}`, empty block `{0..=25}`.
7. Sky light arrays: three 2048-byte arrays of `0xff` (fifteen-fifteen nibbles).
   Block light arrays: none.

The test also reparses these bytes with a second, independent reader
(`crates/horizon-server/tests/spec/`), written from the same description, and a
third implementation in a different language was used once to confirm the
fixture before it was frozen.

## Regenerating

```sh
HORIZON_BLESS=1 cargo test -p horizon-server --test chunk_goldens
```

That rewrites the files from the current encoder, so it only belongs in a PR
that is deliberately changing the wire bytes. Without the variable the test
compares against the frozen files.
