# Phase 6 configuration keys

Voice is a separate process. All settings live under `[phase6.voice]`; the
shipped flag is `false`.

| Key | Default | Meaning |
| --- | --- | --- |
| `enabled` | `false` | Allow the voice process to accept clients. |
| `bind` / `port` | `127.0.0.1` / `24454` | UDP listen address. |
| `protocol_version` | `1` | Client-mod protocol version. |
| `sample_rate` | `48000` | Opus sample rate. |
| `frame_ms` | `20` | Opus frame duration (10–60 ms). |
| `max_speakers` | `64` | Concurrent authenticated clients. |
| `proximity_radius` | `32.0` | 3D proximity routing radius in blocks. |
| `jitter_buffer_ms` | `40` | Client playout delay. |
| `session_timeout_ms` | `30000` | Inactivity timeout. |
| `handshake_token` | `0` | Optional shared secret (0 = no token). |
| `bitrate` | `32000` | Advertised Opus bitrate. |

## Protocol

All packets start with magic `0x485A5643` ("HZVC"), a big-endian `u16` protocol
version and a kind byte:

1. `Hello` — player id, token, position, group id, capabilities.
2. `Welcome` — session id, sample rate, frame ms, bitrate.
3. `Position` — session, position, group.
4. `Voice` — session, sequence, timestamp, group, payload (≤1200 bytes).
5. `Ping` / 6. `Pong` — nonce.
7. `Bye` — session.
8. `Error` — code (`unsupported_version`, `unauthorized`, `server_full`,
   `not_authenticated`, `malformed`, `disabled`, `timeout`).

The server assigns a session on `Hello`, rejects bad versions/tokens/full
servers, requires the session on every voice/position/ping, and expires idle
sessions. Group ids come from the server-side position state; a client cannot
spoof a group in a voice packet.

## Routing

A voice frame is delivered to every other authenticated client when:

- the sender's group is non-zero and the target is in the same group (`group`
  chat bypasses distance), or
- the 3D distance between the two positions is within `proximity_radius`.

The router is a pure per-datagram function (`VoiceServer::handle`) and has no
dependency on the game tick or region scheduler.

## Opus

`OpusCodec` runtime-loads libopus (`HORIZON_OPUS_LIB` or the usual sonames),
keeping a build/startup path that works without the library. It encodes 20 ms
mono VoIP frames (960 samples at 48 kHz) and decodes them; the standalone server
treats voice payloads as opaque Opus frames, while the client mod owns the
codec. `JitterBuffer` reorders by sequence, releases after the playout delay and
drops late frames.

## Running

```bash
horizon-voice --config data/horizon_world_rules.toml
# or for tests:
horizon-voice --config /tmp/horizon.toml --bind 127.0.0.1:0 --enable
```

The process prints `LISTENING <addr>` after binding and then serves UDP forever;
it never enters the server tick loop.

## Verification

`cargo test -p horizon-voice` covers protocol round-trips/errors, handshake
tokens/limits/versions, proximity+group routing, session expiry, 20 concurrent
speakers with <50 ms routing latency, jitter reordering/late drops, Opus
encode/decode, config validation, and a real subprocess UDP handshake.
`cargo run --release -p horizon-bench -- voice` reports the phase numbers.
