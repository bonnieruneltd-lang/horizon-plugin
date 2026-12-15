# Review — play-state protocol-763 id table (horizon-ui)

- Reviewer: lead developer
- Author: UI developer
- Files: `crates/horizon-ui/src/proto.rs`, `crates/horizon-ui/tests/encoding.rs`

## Decision

```
Decision: APPROVE
Scope: id table only (adds clientbound/serverbound play constants and the
       play Disconnect). No payload encoder for world packets, no server code,
       no dependency change. The crate stays presentation-only.
Evidence verified (commands + result, run by the reviewer):
       cargo test -p horizon-ui        -> 98 passed (incl. the new pinned table)
       cargo fmt -p horizon-ui         -> applied; --check clean for the crate
       cargo clippy -p horizon-ui --all-targets -- -D warnings -> exit 0
       independent cross-check of every added value against the documented
       protocol-763 table (minecraft-data pc/1.20, protocol 763):
         clientbound play keep_alive 0x23, kick_disconnect 0x1a, map_chunk 0x24,
         update_light 0x27, login/join 0x28, ping 0x32, position 0x3c,
         multi_block_change 0x43, open_window 0x30, update_view_position 0x4e,
         system_chat 0x64, playerlist_header 0x65, boss_bar 0x0b ...
         serverbound play keep_alive 0x12, client_command 0x07, window_click 0x0b,
         teleport_confirm 0x00, chat_message 0x05, pong 0x20, resource_pack 0x24
         login toClient: disconnect 0x00, success 0x02, compress 0x03
       all match the constants in the crate, and every pre-existing constant
       matched too (no drift in the earlier UI table).
Blocking issues: none
Non-blocking notes:
       - The crate pins `CONFIRM_TELEPORTATION` but 763 has no chunk-batch
         acknowledgement; the module doc says this explicitly, which is the right
         call (chunk batching is 764 / 1.20.2).
       - Ids stay in the UI crate per ADR-0001 §2; `horizon-server` reads them.
         The server's `ui_boundary` test enforces that no play id is redefined
         under `horizon-server/src/net`.
Risk / rollback: additive constants; a wrong id would be a protocol bug, which
       is why the cross-check above is in the record.
```
