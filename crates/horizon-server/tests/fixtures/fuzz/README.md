# I1 fuzz corpus (beyond the I0 goldens)

Each `.hex` file is the **complete client → server byte stream** from the moment
the socket opens, so replaying a case is a raw write of the file's bytes and
nothing else. Files are grouped by the connection state the case attacks:

- `handshaking__*` — no valid handshake, the server is still reading one.
- `status__*` — the I0 status fixtures' handshake and request, then the case.
  These reuse `../handshake_status.hex` and `../status_request.hex`; the I0
  golden traces are **not** recreated here.
- `login__*` — a valid `handshake(protocol 763, next=login)`, then the case.
- `play__*` — handshake + a valid `Login Start` for `Steve`, then the case.
  Protocol 763 has **no** `Login Acknowledged` (that is 1.20.2 / 764): the server
  enters play as soon as it has written `Login Success`, so the prelude is
  exactly those two frames. The server is in `play` with compression enabled at
  threshold 8 (`tests/login_state.rs` and `tests/fuzz_corpus.rs` configure that
  threshold; the shipped default is 256).

| Case | What it attacks | Bound that must hold |
| --- | --- | --- |
| `handshaking__varint_id_overlong` | 6-byte VarInt packet id | VarInt ≤ 5 bytes; error, no panic |
| `handshaking__truncated_host` | host string length 10, 3 bytes present | length checked before slicing |
| `handshaking__unknown_next_state` | next state 7 | only 1/2 accepted |
| `handshaking__length_prefix_five_bytes` | 5-byte frame length prefix | prefix ≤ 3 bytes, no allocation |
| `handshaking__length_above_cap` | declared frame length 2^21 | `MAX_FRAME_LEN` cap before allocation |
| `handshaking__trailing_bytes` | valid handshake + 3 junk bytes | trailing bytes rejected |
| `status__unknown_packet_id` | status-state id 0x07 | state-scoped id table |
| `status__ping_short_long` | ping with a 7-byte `long` | exact-length ping echo |
| `status__frame_above_cap` | status frame length 4097 | `MAX_STATUS_FRAME` (4096) |
| `status__empty_request` | zero-length status request | empty frame rejected |
| `login__empty_name` | `String (16)` of length 0 | name grammar `[A-Za-z0-9_]{1,16}` |
| `login__name_17_bytes` | 17-byte name | `LOGIN_NAME_MAX_BYTES` before slicing |
| `login__name_invalid_utf8` | `0xc3 0x28` in the name | UTF-8 checked, no panic |
| `login__name_bad_characters` | space/newline in the name | grammar rejects control chars |
| `login__uuid_truncated` | UUID flag 1, 8 of 16 bytes | exact UUID read |
| `login__uuid_flag_two` | UUID flag 2 | flag is 0 or 1 |
| `login__trailing_byte_after_uuid` | one byte after the UUID | trailing bytes rejected |
| `login__encryption_response` | serverbound 0x01 | offline mode: encryption refused |
| `login__unknown_id_0x03` | serverbound 0x03 in login | 763 has no login packet after `Login Success`; 0x03 is refused |
| `login__string_length_negative` | string length VarInt −1 | `NegativeStringLength` |
| `login__string_length_huge` | string length 32767, 2 bytes | 16-byte login name cap |
| `login__varint_id_overlong` | 6-byte VarInt id | VarInt ≤ 5 bytes |
| `login__frame_above_cap` | login frame length 1025 | `MAX_LOGIN_FRAME` (1024) |
| `login__empty_frame` | zero-length frame in login | empty payload rejected |
| `play__unknown_packet_id` | play id 0x00 (not accepted in I1) | only keep-alive accepted |
| `play__login_ack_is_an_unknown_play_packet` | the 1.20.2 `Login Acknowledged` (0x03) sent in play | 763 has no ack; treated as an unknown play packet |
| `play__keep_alive_short` | keep alive with 7 of 8 bytes | exact 8-byte `long` |
| `play__keep_alive_without_pending` | keep-alive echo with no request out | id must match a pending one |
| `play__varint_overlong` | 6-byte VarInt id | VarInt ≤ 5 bytes |
| `play__frame_above_cap` | play frame length 32769 | `MAX_PLAY_FRAME` (32768) |
| `play__truncated_frame` | declares 100 bytes, sends 3, closes | EOF mid-frame, no panic |
| `play__compression_bomb_huge_declared` | declares 2^31−1 uncompressed, 46 bytes on the wire | declared length vs cap **before** allocating |
| `play__compression_bomb_expanding` | declares 32768, zlib inflates 64 KiB (116 bytes on the wire) | inflater read into an exactly-sized buffer, one-byte probe |
| `play__compression_below_threshold` | compressed frame declaring 5 < threshold 8 | vanilla parity: `BelowThreshold` |
| `play__compression_corrupt_stream` | 64 bytes of `0xff` as zlib | corrupt stream is an error |
| `play__compression_short_stream` | declares 300, stream holds 2 | `Short`, no unbounded read |
| `play__compression_empty_body` | declares 300, no body | no allocate-then-block |
| `play__compression_missing_prefix` | compressed frame with no length prefix | `MissingPrefix` |

The allocation bound for the two bomb cases is asserted separately in
`tests/compression_bomb.rs`, which installs a counting global allocator and
measures the peak live bytes while the server handles each bomb.
