# Phase 3 configuration keys

Custom content lives under `[phase3]`. Parsing is strict and the shipped flags
are `false` for controlled rollout.

## Resource pack `[phase3.resource_pack]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enables pack generation/hosting. |
| `pack_name` | `horizon` | Pack name. |
| `description` | `Horizon custom content` | `pack.mcmeta` description and prompt. |
| `pack_format` | `15` | 1.20.1 pack format (must stay 15). |
| `host` / `port` | `127.0.0.1` / `8123` | HTTP bind address. |
| `base_url` | `http://127.0.0.1:8123` | Public URL used in the offer. |
| `auto_download` | `true` | Advertise the pack in the resource-pack offer. |
| `include_armour` | `true` | Emit armour layer entries. |
| `include_emotes` | `true` | Emit emote entries. |

### Blocks

```toml
[phase3.resource_pack.blocks.ruby_block]
note = 0
instrument = "harp"
model = "horizon:block/ruby_block"
texture = "horizon:block/ruby_block"
```

Each block becomes note-block variants (`instrument=<x>,note=<n>,powered=<bool>`),
a cube-all block model, and a 1x1 RGBA placeholder texture. All other vanilla
note-block states are explicitly emitted with `minecraft:block/note_block`, so
the pack does not hide ordinary note blocks.

### Armour and emotes

```toml
[phase3.resource_pack.armour.ruby]
model = "horizon:item/ruby_armour"
texture = "horizon:item/ruby_armour"
layer_1 = "ruby_layer_1"
layer_2 = "ruby_layer_2"

[phase3.resource_pack.emotes.wave]
animation = "horizon:emotes/wave"
model = "horizon:item/emote_wand"
texture = "horizon:item/emote_wand"
```

Armour emits item models plus `assets/minecraft/textures/models/armor/*.png`
layers; emotes emit an animation JSON and item model.

## Custom items `[phase3.custom_items]`

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Enables custom item creation/activation. |
| `default_max_charges` | `1` | Fallback charges. |
| `default_cooldown_ticks` | `20` | Fallback cooldown. |
| `definitions.<id>` | - | Per-item definition. |

Definition keys:

```toml
[phase3.custom_items.definitions."horizon:magic_wand"]
base_item = "minecraft:carrot_on_a_stick"
custom_model_data = 1001
display_name = "<gradient:#55ffff:#5555ff>Magic Wand</gradient>"
max_charges = 3
cooldown_ticks = 20
activator = "right_click" # right_click | left_click | consume
ability = "heal"
power = 5
radius = 0

[phase3.custom_items.definitions."horizon:magic_wand".variables]
mana = 10
```

`display_name` is parsed as MiniMessage at creation; invalid input is rejected.
The pack builder emits a `custom_model_data` override on the base item model.

### Item NBT

Created items carry:

- `CustomModelData` (root tag, 1.20.1 model override);
- `display.Name` (chat component JSON from MiniMessage);
- `custom_data.horizon:id` (stable definition id);
- `custom_data.horizon:state` = `{charges:int, cooldown_until:long, uses:int, variables:{key:long}}`.

Other `custom_data` keys are preserved. State is read/written in place, so an
item survives inventory save/load, chest transfer and piston movement with
byte-identical NBT. Charges, cooldown and variables are all per item instance.

## Pack hosting

`ResourcePackBuilder` produces a deterministic ZIP (sorted entries, STORE
method, fixed timestamp) so identical config gives identical bytes/SHA-1.
`PackHost::publish` writes `pack.zip` atomically and updates the in-memory
manifest; `PackHttpServer` serves the current bytes with `X-Pack-SHA1`/`ETag`.
A republish is picked up by the next request without restarting the server.

## Verification

`cargo test -p horizon-customitems` covers SHA-1 vectors, ZIP round-trip and
corruption, pack contents (meta, overrides, note-block variants, armour,
emotes), atomic publish/offer, live HTTP republish, activation/cooldown/charge
rules, variables, ability failures and the save/chest/piston NBT round trips.
`cargo run --release -p horizon-bench -- customitems` reports the phase numbers.
