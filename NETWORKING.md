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
- **Datagrams** (QUIC datagrams, unreliable): player states (20 a second) and the mirrored world
  (10 a second, in frames of at most 24 people or 20 cars so each fits one datagram). A lost one
  is replaced by the next; nothing waits for a retransmit. If the path carries no datagrams, or
  a frame is too big for one, it goes down the stream instead.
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
  Seven joiners at the rate limit cost the host about 340 frames and 170 KB a second of relaying
  (`session::tests::a_full_party_at_the_rate_limit_costs_the_host_a_bounded_amount`).
- Per player and kind (`src/session.rs`): states 40 a second; chat 1 a second (burst 5); looks
  and actions 2 a second; skins (a respawn in every game) one per 5 s (burst 3); a change of car,
  outfit or weapon one a second (burst 4), beyond which the last ones are kept; car requests one
  per 5 s, within 30 m of the player asking; hits only between players within 1 km of each other;
  aim points within 80 m of the player. Mirrored entity ids stay within the budgets (64 people,
  32 cars), and a host can't have a joiner make story leads as its people.
- **Versions:** the protocol version (5 now: the stronger pass keys, the hello that proves the
  pass, the host's instance number) is in every sealed frame. A frame of another version is
  never parsed; the joiner is told "version mismatch" with both numbers and who must update, and
  the host is told once that someone with another version tried to join.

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
| Relay (n0's by default) | Only links that can't punch through: per relayed joiner about 60 KB/s from the host (states 13 KB/s, mirrored world 50 KB/s) and 3 KB/s back | If a fifth of links need the relay (a guess: CGNAT and symmetric NATs do): about 1,400 relayed joiners, 85 MB/s in and out | **This.** n0's public relays are free, rate limited per client and best effort. A host whose 7 joiners are all relayed pushes 420 KB/s through one relay connection, and is the first to stutter |
| n0 DNS (pkarr) | The host republishes its relay URL every 5 minutes (iroh's default) and when its relay changes; each join is one lookup. Joiners publish nothing | About 3 publishes a second | Not soon; n0 may still ask heavy users to run their own (`dns_server=`) |
| Mainline DHT | The host puts its record about once an hour (iroh's default); each join is one lookup | About 0.3 puts a second, spread over millions of DHT nodes | Not soon. Every player with `dht=on` runs a small DHT client while in a world |
| mDNS, LAN probe | Local network only | None | Nothing shared |

Idle hosts republish no more than these defaults: the record holds the relay URL only, so a
change of IP address or NAT mapping causes no extra publish. Failover: give several relays
(`relays=a,b`); iroh picks the nearest that answers as its home relay and moves to another when
it stops answering, and the player is told when none answers for 20 s. RELAY.md says how to run
relays and a DNS server and make them the release default (`net::DEFAULT_RELAYS`,
`net::DEFAULT_DNS_SERVER`).
