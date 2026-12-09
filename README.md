# Altify MP

Multiplayer for **worldsmith-expanded**. One player hosts their world and friends join it. Each
player runs their own game; the host's world is the reference for time, weather and the people
and traffic around the players. Remote players appear as people who move with them, with name
tags and chat.

## Requirements

- worldsmith-expanded with plugin API 1.5 or newer (Menu > Plugins lists the plugins it loaded).

## Install

1. Get `altify_mp.dll` from the Releases page (check its SHA-256, below), or build it.
2. Put it in `mods\worldsmith\plugins\`.
3. Start the game. Menu > Plugins lists "Altify MP".

The first time you host, Windows Firewall may ask whether the game may use the network. Allow it
on private networks at least, or nobody can reach your world directly. Players would then go
through a relay, or not connect at all on a LAN.

## Play

| Command | What it does |
|---|---|
| `/host <pass>` | Opens your world to anyone with the pass |
| `/join <pass>` | Joins the world with that pass |
| `/join <pass> <ip[:port]>` | Joins a host at that address (LAN or VPN without broadcast) |
| `/leave` | Leaves the world (the host closing it ends it for everyone) |
| `/players` | Who is in, and whether each link is `direct` or `relay` (also shown on screen for 10 s) |
| `/say <text>` | Chat (also: press **Y**, type, then Enter; Esc cancels) |
| `/skin <model>` | Your model as everyone sees it: a ped-models name or a 16-digit key. It is remembered per world |
| `/anim <action>`, `/anim stop` | Plays an action from the `act` list that the others see |
| `/mpname <name>` | Your name in worlds you join |
| `/mpcar [model key]` | A car for everyone: the host makes it in its world (the car you are in, or that model) |

The pass needs at least 8 characters; 4 or more random words are better. Anyone with the pass
can join, so share it only with people you trust. Remote players start as Jason until they
pick a skin.

### No port forwarding

`/join <pass>` tries these, in order:

1. **The address you typed**, if any.
2. **The local network or VPN**: about 2 s of discovery on every network adapter.
3. **The internet**: the host's address is looked up by the pass (n0's DNS service and the
   BitTorrent DHT), then both sides punch through their routers for a direct link.
4. **A relay**, when the routers don't allow a direct link. n0's public iroh relays forward the
   encrypted packets, rate limited and best effort.

Everything after the address you typed is automatic. NETWORKING.md explains how it works, with
the settings to turn the relay or the lookups off, or to use your own relay.

### Same VPN network recipe

If the internet path doesn't work for your group (a strict school or office network), or you
want a fully private setup:

1. Everyone installs the same VPN (ZeroTier, Tailscale, Radmin VPN or Hamachi) and joins one
   network.
2. The host types `/host <pass>`.
3. Friends type `/join <pass>`. Discovery runs on the VPN adapter too. If the VPN doesn't pass
   broadcasts, type the host's VPN address instead: `/join <pass> 10.147.17.5`. The default port
   is 27015.
4. For VPN only, set `relay=off`, `dns=off`, `dht=off` in the settings (below).

## What is shared

- Players: position, heading, pace (walk, run, sprint), health, the car they drive, their skin
  and outfit hash. Remote players are people the game walks and animates, not sliding
  statues; a dead player's puppet lies down until they respawn.
- Damage: shooting or hitting another player's puppet hurts that player in their own game.
- From the host: time of day, weather, and up to 64 people and 32 cars within 150 m of any
  player, with their drivers and paint. Joiners' own people and traffic are turned off.
- Shared cars (`/mpcar`), made in the host's world for everyone.

Not yet: the player's own clothes item by item (this game's player look is not one outfit),
body and face sliders (the trainer keeps them per model, not per person), driving a shared car
together.

## On screen

Altify MP draws only small things over the game, with no background: name tags over the other
players, the last chat lines (left), the line you are typing, and the player list for 10 s after
`/players`. It shares the screen with the trainer and other plugins (a HUD layer, plugin API
1.2), and draws nothing while the menu is open.

## Settings

`mods\worldsmith\plugins\altify_mp.settings.txt`:

```
name=YourName
relay=default        # n0's public relays: default (on), off, or custom (only your relays)
relays=              # your own iroh relays, comma separated (RELAY.md)
dns=on               # look the host up through n0's DNS service
dht=on               # look the host up on the BitTorrent DHT
mdns=on              # mDNS on the local network
port=27015           # the host's UDP port
lan_port=27016       # the LAN / VPN discovery port
chat_key=59          # the chat key (hex virtual key, 59 = Y)
jason_key=           # a model key (16 hex digits) to show for "jason"; unset, Jason's own story model
skin.<world id>=...  # your skin per world (set by /skin)
```

## Limits

- 8 players per party (the host and 7 others); the host answers anyone else with "the party is full".
- Chat: 200 characters per line, about 1 line a second per player. Names: 24 bytes. Model ids:
  32 letters, digits or `_`.
- About 20 updates a second per player; remote players are shown 100 ms behind and predicted for
  at most 250 ms.
- The host streams at most 64 people and 32 vehicles within 150 m of any player.

## Security

- **No code or files are ever sent.** Every message is a fixed binary record: positions,
  headings, speeds, model names, action names, chat text, clock and weather. The parser
  (`src/proto.rs`) checks every length, count, number and character, and drops anything else. It
  has a size cap and a rate limit per player.
- **End-to-end encryption with the pass.** Connections are QUIC with TLS (a fresh key per
  joiner). Inside, every message is also sealed with a key derived from the pass (Argon2id,
  XChaCha20-Poly1305), so relays and lookup services can't read or change anything.
- **Trust.** Anyone with the pass is a member and could pretend to be the host. NETWORKING.md
  has the full threat model.
- **What others learn.** While you host, your node id and IP addresses are published to n0's DNS
  service and the DHT. Anyone in the world sees your IP when the link is direct, as with any
  peer-to-peer game.

## Why antivirus may flag this, and how to verify it yourself

Some antivirus tools flag DLLs that open network connections, punch through routers and use
encryption, all of which a peer-to-peer mod does. What the networking code does:

- It opens UDP sockets, but only after `/host` or `/join`. It talks only to:
  - the other players in your world;
  - n0's lookup and relay servers;
  - the BitTorrent DHT (to publish or find the host's address);
  - your local network (discovery).
- While hosting, it may ask your router to open a port (UPnP / NAT-PMP), as many games do.
- It stops completely on `/leave` and when the plugin unloads. Nothing runs at startup until you
  host or join.
- It never sends, receives, downloads or runs files or code. Only game state and chat cross the
  network.

To verify:

1. Read the source: `src/net.rs` (transport), `src/lan.rs` (discovery), `src/proto.rs` (every
   message), `src/crypto.rs`.
2. Build it yourself (below), and compare its behaviour with the release.
3. Releases are built by GitHub Actions from the public source (`.github/workflows/build.yml`),
   and each one comes with `SHA-256SUMS.txt`. Check the hash with
   `certutil -hashfile altify_mp.dll SHA256` before installing.

## Build

```
cargo test
cargo build --release
```

Windows, Rust 1.91 or newer (`x86_64-pc-windows-msvc`). The output is
`target\release\altify_mp.dll`, about 14 MB. All dependencies come from crates.io at pinned
versions (NETWORKING.md lists them with their licences).

Tests include a headless loopback (`tests/loopback.rs`): a host and two joiners in one process
over 127.0.0.1, one joining by address and one by LAN discovery. It covers chat, state and skins
through the host, checks that every path is direct, and checks that a joiner with the wrong pass
is refused.

## Credits

- Plugin API: "worldsmith by worldsmithh" (`src/ws_api.rs` is copied from its plugin ABI): see
  its NOTICE.md.
- Networking: iroh by n0 (MIT OR Apache-2.0), and the RustCrypto AEAD and Argon2 crates.

## Licence

GPL-3.0-or-later (LICENSE).
