# Altify MP networking

How players reach each other with nothing but `/host [pass]` and `/join <pass>`: no port
forwarding, no VPN to install, no server run by us.

## Security and privacy, in short

- The pass is both the key and the address: the host's iroh id is derived from it. Anyone with
  the pass can join and can also host as the same id (take over new joins and rejoins). Unrelated
  parties on the same pass meet. Common passes are refused, `/host` alone makes a 40 bit pass of
  five words, and each guess costs Argon2id at 64 MiB and 3 passes.
- Without the pass nobody gets a place, reads or changes a message: the joiner's first frame
  proves the pass, bound to that one connection, before the host gives it a place.
- Players can only move, dress and arm their own puppet and car, at a bounded rate; chat is shown
  and never run; nothing is executed or written from the network.
- IP addresses: seen by the relay always, and by the peer on a direct path (a joiner's by the
  host only). Nothing but the relay URL is published to n0's DNS and the DHT, and joiners publish
  nothing at all. `relay_only=1` keeps a player's IP from the other players.

## What ships

| Order | Path | Needs |
|---|---|---|
| 1 | Typed address: `/join <pass> <ip[:port]>` | The host's IP (LAN, or a VPN such as ZeroTier, Radmin, Hamachi, Tailscale) |
| 2 | LAN / VPN probe (`src/lan.rs`) | The same local network or VPN, with broadcast |
| 3 | iroh (`src/net.rs`): pass-derived host id, lookup, hole punching | The internet |
| 4 | iroh relay | The internet, when hole punching fails |

Steps 1 to 3 give a direct UDP path. `/players` shows each peer as `direct`, `relay` or
`connecting`.

## The official transport: iroh

[iroh](https://github.com/n0-computer/iroh) gives QUIC connections dialed by public key. It
finds the peer's addresses, punches holes through NATs and falls back to a relay server. It is
pure Rust, built from crates.io, and licensed MIT OR Apache-2.0.

Pinned versions (`Cargo.toml`, `Cargo.lock`):

| Crate | Version | Licence | Use |
|---|---|---|---|
| iroh | =1.6.0 (features `tls-ring`, `portmapper`) | MIT OR Apache-2.0 | QUIC endpoint, hole punching, relay client, UPnP / NAT-PMP port mapping |
| iroh-mainline-address-lookup | =0.6.1 | MIT OR Apache-2.0 | Publish and look up on the BitTorrent mainline DHT |
| iroh-mdns-address-lookup | =0.6.1 | MIT OR Apache-2.0 | mDNS on the local network |
| tokio | 1.x (lockfile) | MIT | iroh's async runtime, on 2 threads of our own |
| chacha20poly1305 | =0.10.1 | MIT OR Apache-2.0 | Frame encryption |
| argon2 | =0.5.3 | MIT OR Apache-2.0 | Pass to keys |
| if-addrs | =0.16.0 | MIT OR BSD-3-Clause | Interface list for the LAN probe |

Toolchain: rustc 1.98.1, target x86_64-pc-windows-msvc, built as a cdylib. iroh needs Rust 1.91
or newer. The release DLL is 14.1 MB (thin LTO, stripped). iroh, QUIC, rustls with ring, and the
DHT make up most of that size.

### How the pass becomes a connection

1. `Argon2id(pass, fixed app salt "altify-mp/v2/pass", 64 MiB, 3 passes, 1 lane)` gives 80
   bytes (`src/crypto.rs`). The cost is RFC 9106's second recommended setting; protocol 4 used
   19 MiB and 2 passes (OWASP's floor for stored passwords). The salt can't be per host (a joiner
   has nothing but the pass), so the cost per guess is the only brake on guessing:
   - bytes 0 to 31: the XChaCha20-Poly1305 key for game frames;
   - bytes 32 to 47: the room id (used by the LAN probe);
   - bytes 48 to 79: the host's iroh secret key (ed25519).
2. The host binds iroh with that secret key, so its node id (public key) follows from the pass.
   It publishes its addresses through:
   - n0's DNS / pkarr service;
   - the mainline DHT (signed pkarr records under its key, with no server of ours);
   - mDNS on the LAN.
3. A joiner derives the same node id and dials it, with a fresh random key of its own. iroh
   resolves the addresses, tries direct paths, punches holes and keeps a relay path as a
   fallback. Once a direct path works, traffic moves to it.
4. Inside the connection, the joiner's first stream carries its hello: `"AMH"`, the protocol
   version, and a constant sealed with the pass key with both endpoint ids as associated data.
   The host checks it before giving a place (slot): a connection that can't prove the pass is
   closed and never reaches the session, and a hello can't be replayed on another connection.
   A hello of another version is answered "version mismatch" in words. After that, every game
   frame is sealed with the pass key: fresh nonce, room id as associated data, and a sender
   session id and counter that must rise.
5. The host's hello carries a random instance number per hosting. The LAN probe's answer carries
   it too, so two hosts on one network with the same pass are listed and never picked for the
   player; a rejoin that lands in another instance says so.

### Two lanes, and what a bad link does

- **Reliable** (one ordered QUIC stream): joins, the roster, chat, skins, looks, emotes, hits,
  kicks, goodbyes.
- **Datagrams** (QUIC datagrams, unreliable): player states (20 a second), the mirrored world
  (up to 10 a second near each joiner, see "The mirrored world per joiner") and the joiner's
  acknowledgements of it. Every datagram reads on its own. A lost one is replaced by the next;
  nothing waits for a retransmit. If the path carries no datagrams, or a frame is too big for
  one, it goes down the stream instead.
- The two lanes count apart (protocol 3): a frame's counter must rise within its own lane, so a
  late datagram is dropped and never blocks a chat line, and the other way round.
- Every state carries the sender's own clock. Receivers play states back spaced as they were
  read, a little behind (two sample intervals plus the jitter seen on the link, 100 to 600 ms),
  so jitter, the host's batching and lost datagrams do not shake the puppets.
- Limits: a joiner that stops reading its reliable lane (1,024 frames waiting) is dropped; frames
  from one joiner beyond 300 a second, and from the host beyond 1,000 a second, are discarded
  before they reach the session; at most 32 connections may be waiting to say hello, 4 from one
  source (an IP address, or an endpoint id through a relay), each for 15 s at most (5 s for the
  hello once the stream is open); a source whose hellos failed 5 times is shut out for a minute.
  Seven joiners at the rate limit cost the host about 340 frames and 120 KB a second of relaying
  (`session::tests::a_full_party_at_the_rate_limit_costs_the_host_a_bounded_amount`).
- Per player and kind (`src/session.rs`): states 40 a second; chat 1 a second (burst 5); looks
  and actions 2 a second; skins (a respawn in every game) one per 5 s (burst 3); a change of car,
  outfit or weapon one a second (burst 4), beyond which the last ones are kept; car requests one
  per 5 s, within 30 m of the player asking; hits only between players within 1 km of each other;
  aim points within 80 m of the player. A trainer-spawned car is shared once a second at most
  (burst 3); its removal is not limited, so a copy cannot be left behind. Mirrored entity ids
  stay within the budgets (64 people, 32 cars), and a host can't have a joiner make story leads
  as its people.
- **Versions:** the protocol version is in every sealed frame and in the joiner's hello. It is
  **7 now** (this release): a joiner can share an empty car it made, and the host mirrors that
  car to everyone except its owner. 6 was quantised player states, the mirrored world per joiner
  with its interest mask and acknowledgements. 5 brought the stronger pass keys, the hello that
  proves the pass and the host's instance number. A protocol 6 player and a protocol 7 player are
  told "version mismatch" with both numbers. A frame of another version is
  never parsed; the joiner is told "version mismatch" with both numbers and who must update, and
  the host is told once that someone with another version tried to join.

### Shared cars (protocol 7)

A car made through the trainer menu is not made by the game's normal traffic spawner. The
joiner watches `spawn-journal.txt` beside the trainer's `worldsmith.log` (the trainer writes `try <model>`
then `ok <model>`) and looks for a new car of that model next to itself. It sends `ShareCar`
with a stable, nonzero `u16` id, the model and the place. The host makes one local copy. The
world mirror sends that copy with its owner slot; `send_entities` leaves it out for that owner
only, so the owner does not get a second car. The owner sends `UnshareCar` when it enters,
destroys or removes the car, or leaves. One copy per `(owner, id)`; a repeated message does not
make or move a car. Six local cars per player and sixteen host copies are kept; the oldest host
copy is deleted and its owner is told `SharedCarGone`.

### Wire format of movement (protocol 7)

Plaintext of every frame, little endian: `"AM"`, version (7), sender session (u32), counter (u64,
top bit set for datagrams), type (u8), body. The body is checked field by field and trailing bytes
are refused (`src/proto.rs`).

**Player state** (`State` type 13 from a joiner, `States` type 14 from the host: a count, then
slot and state each), about 30 bytes for a player walking, 72 in protocol 5:

| Field | Bytes | Encoding |
|---|---|---|
| position | 3 x 3 | signed 24 bit, 1/128 m (up to 65 km; refused past 50 km) |
| heading | 2 | 65536ths of a turn |
| velocity | 3 x 2 | signed 16 bit, 1/64 m/s (refused past 500 m/s) |
| move | 1 | move kind, top bit "in the air" |
| flags | 1 | which of anim, weapon, vehicle, outfit, ride, aim follow (others are zero) |
| health | 2 | |
| anim, weapon, vehicle, outfit | 4, 4, 8, 4 | each only when its flag is set, and then never zero |
| ride, seat | 2 + 1 | only when either is set |
| aim, aim point | 1 + 3 x 2 | only when aiming: 1 or 2, then the point from the position in 1/64 m (an aim point past 512 m is not sent; the host drops one past 80 m anyway) |
| shots, sender clock | 1 + 4 | |

Errors from quantising: under 0.4 cm in position, 0.008 m/s in velocity, 0.003 degrees in heading.
The walker simulations (slope, slow puppet, other ground, jumps, floors) and the car simulation
at 100 ms one way, 40 ms jitter and 4 % loss feed on quantised states and still give 0 snaps
(`game::tests`, `interp::tests`).

**Mirror frame** (`Mirror`, type 25, host to one joiner): replaces protocol 5's `Peds` and `Vehs`
(16, 17), which went to every joiner alike.

| Field | Bytes | Encoding |
|---|---|---|
| t | 4 | host clock (ms) of the snapshot |
| seq | 2 | the joiner's own frame number, for acknowledgements |
| anchor | 3 x 2 | signed, 2 m units, near the joiner |
| people mask, cars mask | 8 + 4 | a bit per stream id: the joiner's whole interest, sent or not. A mirror not in it goes at once |
| count | 1 | up to 64 entities, filled to about 900 bytes |
| per entity | 12 to 29 | see below |

Per entity: one byte (id in 6 bits, car, full), then either the full fixed part (model u64; for a
car the mirrored driver u8, 0xff none, and the paint 2 x u32) or a check byte of the model; then
the position from the anchor (3 x i16, 1/64 m), heading (u8, 256ths of a turn) and velocity (3 x
i8, 1/8 m/s for people, 1/2 m/s for cars). A person moving costs 12 bytes (39 in protocol 5), a
car 12 (48). The parser refuses an id out of the budgets, an entity outside the frame's mask or
twice in one frame, a driver out of the budget and an anchor past the world.

**Mirror acknowledgement** (`MirrorAck`, type 26, joiner to host, a datagram at most 5 times a
second): the newest frame number got and a 32 bit mask of the 32 before it.

Every mirror frame reads on its own: it carries its anchor and the whole interest, and an entity
whose fixed part the joiner has not acknowledged goes in full. What is acknowledged is the base
of the next frames: the model, driver and paint go only until the joiner has them, and an
entity whose quantised state equals the last one the joiner acknowledged is left out. Every
entity in the interest goes in full at least every 2 s, so a lost frame or a joiner that lost
track can never keep a stale or wrong mirror for long (`mirror::tests::loss_never_leaves_a_stale_or_wrong_mirror`:
never another entity's model or a wrong position at 4 % and 20 % loss, and at 4 % never a moving
mirror more than 1.5 s old).

### The mirrored world per joiner

The host streams up to 56 people and 28 cars within 150 m of any player (`src/world.rs`; the
other 8 and 4 ids are for those that just dropped out). What it streams stays streamed: an
entity already streamed ranks as if it were half as far and 10 m nearer, and stays to 160 m, so
it gives its place only to a newcomer much nearer than it. Ids are kept 5 s after an entity drops
out, then go to whoever waits, the id given up longest ago first. Round 26 showed why: the pick
was the nearest 64 and 32 to any player afresh each snapshot, so as the bots walked, people at
about 80 m and parked cars at about 40 m (the cut point on a car lot) dropped out and came back,
an id came back after exactly its 2 s hold under another entity, and every joiner deleted and
made about 230 entities a minute. Each joiner gets only those near it (`src/mirror.rs`):

| Ring | People | Cars | Rate |
|---|---|---|---|
| near | under 40 m | under 70 m | the link's mirror rate |
| middle | 40 to 120 m | 70 to 150 m | a third of it |
| far | beyond | beyond | none: out of the interest, removed on the joiner |

An entity already in the interest keeps its ring until it is 10 m past the edge, so one walking
along an edge is not removed and made again on the joiner over and over. It leaves the interest
only when a snapshot has it past that, or when snapshots have left it out for 3 s (the pick
dropped it, a scan failed, the game took it away); meanwhile it is named in every frame and not
sent. What left comes back within 12 s only into the near ring, so a car grazing the far edge is
not made again. A joiner's game drops a mirror only when an interest leaves it out, or after 5 s
of hearing nothing of it at all (1.5 s before, which 20 % loss of the keep frames could reach). A
frame that arrives after a newer one does not take the newer interest back.

What is due goes most relevant first (longest overdue, then nearest, cars before people at the
same distance) until the joiner's byte budget is spent (`mirror_budget_kb`, 16 KB/s by default);
what did not fit is more overdue next time, so nothing starves. The mirror rate is
`mirror_rate_direct` (10 a second) on a direct link and `mirror_rate_relay` (5) on a relayed one,
or a direct one that lost more than 3 % of its packets lately or whose round trip is over 250 ms
(measured once a second from QUIC's own counts). A link that turned poor counts as good again only
after 5 s under 1.5 % and 200 ms in a row, so a link around a threshold does not switch the rate
every second. `/players` shows each joiner's path, round trip and measured loss (0.0 % too) and,
on the host, its world rate.

The bot's `--lag`, `--jitter` and `--loss` act above the link, so the host's QUIC counters see a
perfect one. To try the lower rate in a test, the host's settings `sim_link_loss` (percent) and
`sim_link_rtt` (ms) tell the rule every joiner's link is at least that bad, without touching
the link; `/players` then shows both, as `direct 2 ms, 0.0 % lost (simulated 300 ms, 4.0 % lost),
world 5/s`. They are for tests only.

The bot with `BOT_MIRROR_LOG=1` logs each mirrored person or car appearing and being removed
(id, kind, distance from the bot), and every 30 s and at the end how many appeared, were removed,
and came back within 10 s of being removed (churn), how many came back as another model under
the same id (replaced), and the spawns and deletes a minute a joiner's game would do for them
(it follows the game's rules, its 5 s timeout included): a live round checks interest
management by it.

`/mpdebug` has a mirror cost line since the last `/mpdebug`: on the host the natives a second of
its snapshots and what the last one streamed, on a joiner the mirrored people and cars spawned
and deleted a second and a minute.

`/mpdebug` and the bot's log have a line per link: bytes a second out and in over the last second,
split into player states, the world (mirror frames and acknowledgements) and the rest, as sealed
frames and with an estimate of 48 bytes per frame for QUIC, UDP and IP.

### Bandwidth, measured

From the unit harness (`session::tests::bandwidth_report`, `party_traffic`): a party of 8, 20 s.
"Town": the host and 3 joiners in one place, 4 joiners a kilometre away, 64 people (a quarter
standing) and 32 cars (a fifth parked) over both places. "Crowd": all 8 within 10 m of one spot,
every person and car moving within 35 m of it (the worst case). Sealed frame bytes a second per
joiner, and about that plus 48 bytes a frame on the wire:

| Case | Host to one joiner | of which players / world | Joiner to host |
|---|---|---|---|
| Protocol 5, any link, town or crowd | 56.2 KB/s (about 59.5 on the wire) | 12.8 / 43.4 | 2.6 KB/s (about 3.5) |
| Protocol 6, direct, town | 8.1 to 10.1 KB/s (9.8 to 12.2) | 6.1 / 2.0 to 4.0 | 2.0 KB/s (3.2) |
| Protocol 6, relayed, town | 7.5 to 8.7 KB/s (9.3 to 10.8) | 6.1 / 1.4 to 2.7 | 2.0 KB/s (3.2) |
| Protocol 6, direct, crowd | 19.7 KB/s (22.4) | 6.1 / 13.6 | 2.0 KB/s (3.2) |
| Protocol 6, relayed, crowd | 13.2 KB/s (15.3) | 6.1 / 7.1 | 2.0 KB/s (3.2) |

Measured again on mp9 (the round 26 churn fix) and on mp8 before it: the same bytes in every row
(the town rows above were from an older build; mp8 and mp9 both give these). The harness feeds
the town and the crowd with fixed ids, so it never had the churn. The churn harness
(`session::tests::churn_run`, report: `churn_report`) puts the host's own pick in the loop, 60 s,
mirror frames lost at 0, 4 and 20 %:

| Case | Spawns / deletes a joiner a minute | Churn (all joiners) | Deletes of something that never left | World to a joiner |
|---|---|---|---|---|
| Lot of round 26, mp8 pick | 162 / 68 | 448 to 462 | 460 to 476 | 1.5 KB/s |
| Lot of round 26, mp9 pick | 84 / 0 (the first minute's 84 are joining) | 0 | 0 | 1.2 KB/s |
| Town, fixed ids, mp8 | 40.7 / 3.7 | 3 (cars grazing the far edge) | 0 | 2.9 KB/s |
| Town, fixed ids, mp9 | 40.6 / 3.7 | 0 | 0 | 2.9 KB/s |
| Crowd, fixed ids, both | 96 / 0 | 0 | 0 | 13.6 KB/s |

"Lot": the host and joiner 1 stand, joiners 2 to 7 walk legs of 6 to 14 m as the bots did, 90
people and 45 cars stand within 95 m (more than the host streams). The host's scan costs about
2,000 natives a second there (the clock and weather, a heading and a velocity per entity, a
driver per car, 10 snapshots a second), 2,231 with the mp8 pick that streamed 94 entities and
1,990 now with 84; a joiner's game spawned and deleted 230 entities a minute before and none
after joining now.

The protocol 5 row going back is the joiner's 20 states a second of 128 sealed bytes; the harness
counted each twice then (its clock ran ahead of the state timer), so it is given from the frame
size. A crowd of 7 joiners stays within each joiner's world budget at 16, 6 and 4 KB/s, direct
or relayed (`session::tests::seven_joiners_in_a_crowd_stay_within_the_budget`).

### The relays

With `relay=default`, iroh uses n0's public relays. They are free, best effort and rate limited,
and n0 can change or stop them. A relay forwards encrypted QUIC packets only: it never sees game
data, and it can't read it.

Settings in `%LOCALAPPDATA%\worldsmith\plugins\altify_mp.settings.txt`:

```
relay=default        # n0's public relays: default, off, or custom (only `relays`)
relays=              # self-hosted iroh relays, comma separated (RELAY.md)
dns=on               # n0 DNS / pkarr lookups
dns_server=          # your own pkarr server instead of n0's (https://.../pkarr)
dht=on               # BitTorrent mainline DHT lookups
relay_only=0         # 1: relay only, no IP socket at all (hides the IP from other players)
mdns=on              # mDNS on the LAN
port=27015           # the host's UDP port (a free one is used if taken)
lan_port=27016       # the LAN probe port
mirror_rate_direct=10  # host: mirror samples a second near a joiner on a direct link (1 to 20)
mirror_rate_relay=5    # host: the same on a relayed, lossy or slow link (1 to 20)
mirror_budget_kb=16    # host: mirrored world per joiner, KB a second (2 to 200)
```

With `relay=off`, `dns=off` and `dht=off`, the plugin runs in LAN / VPN only mode and says so.

**Self-hosting a relay, later.** n0 publishes the relay server as the `iroh-relay` crate (the
`server` feature) in the iroh repository. RELAY.md walks through it on a small VPS; players then
add `relays=https://your-relay.example.com`. See also https://docs.rs/iroh-relay and
https://www.iroh.computer/docs.

### Threat model, honestly

- **The pass is the membership.** Anyone with the pass can join, read the world's traffic and
  chat.
- **Anyone with the pass can also impersonate the host.** The host's iroh key comes from the
  pass, so a pass holder can run an endpoint with the host's node id. What happens then: the
  relay serves the newest endpoint with an id (the older one is put aside), and n0's DNS and
  the DHT keep the newest record, so new joiners, and joiners on a relay path that lose their
  link and rejoin, land in the impostor's world. Joiners on a direct path stay. A second layer
  can't fix this: everything the host can prove, any pass holder can prove too. The instance
  number makes it visible (a rejoin says "new world on this pass"; two hosts on one LAN are
  listed), not impossible. Treat the pass like a key to your house.
- **Collisions.** Two unrelated parties on the same pass are the same thing by accident: they
  take each other's joiners. With thousands of parties a pass like `12345678` would collide
  daily; common passes are therefore refused (`crypto::is_common`), short ones get a note, and
  `/host` alone makes one of 2^40.
- **Outsiders can do nothing.** Without the pass they can't derive the node id, read frames,
  forge frames or answer LAN probes. Someone who learns the node id anyway (a relay operator, a
  DHT node storing the record, someone on the LAN) can dial the host but can't prove the pass,
  so they get no place in the party; at most they use up handshake slots, which are bounded per
  source and in all.
- **Offline guessing.** The node id (and the LAN probe's room id) are public while hosting and
  both are derived from the pass by Argon2id with a fixed salt. One dictionary run can therefore
  be checked against every host seen, so the per guess cost (64 MiB, 3 passes) and the pass
  rules are what protect a pass. A made pass (5 words of 256) needs on average 2^39 Argon2id
  runs.
- **Relays and lookup services** see IP addresses, node ids, timing and sizes, never content.
  n0's DNS and the DHT get only the host's node id and its relay URL (iroh's default
  `AddrFilter::relay_only`); IP addresses are not published. Joiners publish nothing.
- **A hostile host** can show its joiners any world it likes (clock, weather, up to 64 people and
  32 cars near them) and hurt them; it can't run anything, spawn beyond the budgets, put long or
  odd text in their chat (its last words are cleaned and cut to 160 bytes) or reach their files.
- **A hostile joiner** can move, dress, arm and animate only its own puppet and car, at the
  rates above; its chat is shown with its name, never run.
- **Joiners can't impersonate each other** to the host or to other joiners. The host labels each
  joiner's frames with the joiner's slot, and joiners accept world messages from the host only.
- **Replays** inside one connection are refused by the counters. After a reconnect, the session
  starts over.
- **Weak passes** can be guessed offline from the node id, which is public while hosting. Argon2id
  (19 MiB, 2 passes) slows this down but can't stop it for short passes. The plugin requires at
  least 8 characters; 4 or more random words are recommended.
- **No code or files are ever sent.** Messages are fixed binary records: positions, model names,
  chat text. They have strict length limits, character checks, bounded counts, finite floats and
  no trailing bytes (`src/proto.rs`). Every peer has rate limits, and a party holds at most 8
  players (`PARTY_CAP`).

### LAN / VPN probe

The host listens on UDP `lan_port`. A joiner sends `"AMLP" room nonce` for about 2 s to
255.255.255.255 and to the subnet broadcast of every IPv4 interface, virtual VPN adapters
included. Only a host with the same pass answers, and it seals the answer over the nonce with the
pass key. The joiner then dials the host's iroh port at the answer's source IP. Tests:
`lan::tests::loopback_discovery` and `answers_only_the_same_pass_and_only_this_nonce`.

## The research behind the choice

### ZeroTier (libzt): not used

- **libzt** (the SDK, userspace, no driver): Business Source License 1.1. Its Additional Use
  Grant forbids linking it into a commercial product that isn't under an OSI licence, among other
  restrictions. Each version converts to Apache-2.0 on its Change Date (2026-01-01, or four years
  after that version's first release, whichever comes first).
  Source: https://github.com/zerotier/libzt/blob/main/LICENSE.txt
- **ZeroTierOne**: the core (`node/`, `osdep/`) is under MPL, with a `nonfree/` part under its
  own source-available licence, and `ext/` code under its original licences.
  Source: https://github.com/zerotier/ZeroTierOne/blob/dev/LICENSE.txt
- **Network model:** ad-hoc networks (ids starting `ff`) need no controller of ours. But every
  node still depends on ZeroTier's root servers, and peers would still need to find each other's
  node ids, which is the same rendezvous problem iroh solves directly.
- **Verdict:** the licences are workable for a free GPL plugin (after the change date, or through
  MPL file-level terms). Still, they need care per version, and the user chose not to use
  ZeroTier. iroh does the same job under MIT / Apache with no root servers of its vendor
  required, since the DHT and LAN lookups work without n0.

### Alternatives considered

- **iroh** (chosen): direct connections by public key, hole punching, relay fallback, and
  pluggable lookups (DNS / pkarr, mainline DHT, mDNS). MIT / Apache. https://github.com/n0-computer/iroh
- **libp2p (rust-libp2p)**: MIT. It has DCUtR hole punching, circuit relay v2 and a Kademlia
  DHT, but public relays are community-run, and the stack is larger and harder to configure for
  a one-to-many game session. It is the next best option. https://github.com/libp2p/rust-libp2p
- **Nebula**: MIT, but it needs lighthouse servers someone runs, and it creates a TUN device
  (admin rights) unless embedded through its userspace mode. Not a no-server, no-admin fit.
- **WireGuard userspace (boringtun) plus public STUN**: BSD-3. It solves encryption, not
  rendezvous or relaying: we would rebuild what iroh already has.
- **BitTorrent mainline DHT plus our own hole punching**: needs no server of ours, and iroh
  already does this through `iroh-mainline-address-lookup` (pkarr records on the DHT). There is
  no relay when punching fails, which is why iroh's relay stays the fallback.

## Phase plan

1. Players, chat, skins: done, tested live (the game hosting up to 7 bots).
2. Time and weather from the host: done, tested live (the game joining a bot host; the clock
   each second, the weather when it changes, frozen while joined and unfrozen after).
3. Mirrored ambient peds and vehicles: done, tested live. The host streams up to 64 peds and 32
   vehicles within 150 m of any player, nearest first, with stable ids (the game streams the full
   budget). Joiners set their own people and traffic density to 0 and show interpolated puppets.
4. Player vehicles: done, tested live with a bot. A driving player shows as a vehicle puppet of
   the model they drive; their person puppet waits hidden under it. Next: a joiner's spawned car
   becomes a host request (`Request::SpawnCar` is in the protocol), so the host makes it in its
   world and streams it like any vehicle.
5. Damage: hit events from joiners to the host, and health from the host.

Done since: vehicle drivers and colours in the stream, outfits and body sliders, QUIC datagrams
for movement (protocol 3), shots.

## Scale: thousands of parties

What each party puts on shared infrastructure, from the code's rates (a party of 8, near traffic):

| Service | Per party | 1,000 parties | What breaks first |
|---|---|---|---|
| Relay (n0's by default) | Only links that can't punch through: per relayed joiner about 10 KB/s on the wire from the host in town (15 KB/s in a crowd; protocol 5: 60 KB/s) and 3 KB/s back | If a fifth of links need the relay (a guess: CGNAT and symmetric NATs do): about 1,400 relayed joiners, about 18 MB/s in and out in town, 26 MB/s if everyone stood in crowds (protocol 5: 85 MB/s) | **Still this, later.** n0's public relays are free, rate limited per client and best effort. A host whose 7 joiners are all relayed pushes about 70 KB/s through one relay connection in town and 110 KB/s in a crowd (protocol 5: 420 KB/s) |
| n0 DNS (pkarr) | The host republishes its relay URL every 5 minutes (iroh's default) and when its relay changes; each join is one lookup. Joiners publish nothing | About 3 publishes a second | Not soon; n0 may still ask heavy users to run their own (`dns_server=`) |
| Mainline DHT | The host puts its record about once an hour (iroh's default); each join is one lookup | About 0.3 puts a second, spread over millions of DHT nodes | Not soon. Every player with `dht=on` runs a small DHT client while in a world |
| mDNS, LAN probe | Local network only | None | Nothing shared |

Idle hosts republish no more than these defaults: the record holds the relay URL only, so a
change of IP address or NAT mapping causes no extra publish. Failover: give several relays
(`relays=a,b`); iroh picks the nearest that answers as its home relay and moves to another when
it stops answering, and the player is told when none answers for 20 s. RELAY.md says how to run
relays and a DNS server and make them the release default (`net::DEFAULT_RELAYS`,
`net::DEFAULT_DNS_SERVER`).
