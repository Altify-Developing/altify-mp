# Altify MP

Multiplayer for **worldsmith-expanded**. One player hosts their world, and friends join it with a
pass. Every player runs their own game. The host's world sets the time, the weather, and the
people and traffic around the players. Everyone else appears as a real person in your world who
walks, runs, drives, rides, emotes and falls when hit, wearing their own clothes and body sliders.

There's nothing to set up: no port forwarding, no VPN, no server. `/host <pass>` and
`/join <pass>` are all you need.

## Contents

1. [Install](#install)
2. [Host a world](#host-a-world)
3. [Join a world](#join-a-world)
4. [Commands](#commands)
5. [What is shared, and what is not](#what-is-shared-and-what-is-not)
6. [On screen](#on-screen)
7. [Settings](#settings)
8. [Troubleshooting](#troubleshooting)
9. [Limits](#limits)
10. [Security](#security)
11. [Why antivirus may flag this, and how to verify the build](#why-antivirus-may-flag-this-and-how-to-verify-the-build)
12. [Build it yourself](#build-it-yourself)

## Install

1. You need worldsmith-expanded with plugin API **1.9** or newer. Menu > Plugins lists the
   plugins it loaded, with their versions. Every player needs the same plugin version: a
   player with another one is told "version mismatch" and who has to update.
2. Get `altify_mp.dll` from the Releases page and check its SHA-256 (see
   [below](#why-antivirus-may-flag-this-and-how-to-verify-the-build)), or build it yourself.
3. Put it in `mods\worldsmith\plugins\`.
4. Start the game. Menu > Plugins lists "Altify MP".

To uninstall, delete the DLL. It doesn't change your game files or saves.

## Host a world

1. Load your save and stand where you want to play.
2. Type `/host <pass>`. Pick a pass of at least 8 characters; four or more random words are
   best, for example `/host purple tiger river lamp`.
3. Give the pass to your friends, in a private message. Anyone with it can join.
4. `/players` shows who is in and how each is connected (`direct` or `relay`, and the round trip).
5. `/leave` closes your world. When the host leaves, the party ends for everyone: they get "the
   host closed the world" and return to their own game, with their own clock, weather, people
   and traffic back. There is no host migration. To carry on, someone else hosts with a new
   pass and the others join them.

As host you can `/kick <name>` a player; they are told why, their connection is closed, and
they cannot come back on it (they can `/join` again, so change the pass if you mean it).

If the host's game crashes or its connection drops, the joiners are told "lost the host" and
try to rejoin by themselves, 4 times, 6 seconds apart. Host again with the same pass and they
are back. `/leave` stops the tries.

The first time you host, **Windows Firewall** may ask whether the game may use the network.
Allow it on private networks at least. If you say no, players on your network can't find you,
and players on the internet only reach you through a relay, which is slower.

## Join a world

- `/join <pass>` finds the host by the pass:
  1. on your local network or VPN (about 2 s);
  2. else on the internet: it looks up the host's address, and both sides punch through their
     routers for a direct link;
  3. if the routers don't allow that, it goes through a relay (slower, still encrypted).
- `/join <pass> <ip[:port]>` dials a host at an address you know, for example on a VPN that
  doesn't pass broadcasts. The default port is 27015.

`/host` or `/join` while you're already in a world tells you to `/leave` first.

What the chat tells you on the way in:

| Line | Meaning |
|---|---|
| `looking for the host...`, then `connecting (LAN / VPN)` or `(internet lookup)` | The host was found that way |
| `joined <host>'s world (N players)` | You're in |
| `could not join: no host found with that pass` | Nobody hosts with that pass right now (or it is mistyped) |
| `could not join: the party is full (8 players)` | Someone has to leave first |
| `could not join: version mismatch: the host runs protocol X, you run Y` | It also says who has to update |
| `could not join: the host refused: kicked by the host` | The host removed you |

Two players with the same name are told apart: the second becomes `Name (2)`.

### A private VPN instead (optional)

For a strict school or office network, or a fully private setup:

1. Everyone joins the same VPN network (ZeroTier, Tailscale, Radmin VPN or Hamachi).
2. The host types `/host <pass>`; friends type `/join <pass>`, or `/join <pass> <host's VPN IP>`.
3. To keep the plugin off the internet completely, set `relay=off`, `dns=off` and `dht=off`
   ([Settings](#settings)).

## Commands

| Command | What it does |
|---|---|
| `/host <pass>` | Opens your world to anyone with the pass |
| `/join <pass> [ip[:port]]` | Joins the world with that pass |
| `/leave` | Leaves the world (the host leaving ends it) |
| `/players` | Who is in (you first), the link to each (`direct` or `relay`, round trip); also on screen for 10 s |
| `/say <text>` | Chat. Or press **Y**, type, Enter (Esc cancels) |
| `/name <name>` | Your name in worlds you join (saved; `/mpname` works too) |
| `/kick <name>` | Host: removes a player |
| `/e <emote>` | The trainer's emote, which now also plays on your puppet for everyone, twerk variants included (`/e twerk:3`); `/e stop` stops |
| `/anim <action>`, `/anim stop` | An action from the trainer's `act` list, played here and for everyone |
| `/skin <model>` | Your model as everyone sees it (a ped-models name or a 16-digit key), remembered per world. Unset, everyone sees the model you're really playing |
| `/mpcar [model key]` | A car for everyone: the host makes it in its world (the car you're in, or that model). Get in as a passenger and everyone sees you seated in it |

Testing helpers (you don't need these to play): `/mpdebug` (puppets and links), `/mpcam <slot>`
(a camera on a player), `/mphurt <slot> <n>`, `/mpshot <file> <w> <h>` (the HUD as a picture).

## What is shared, and what is not

**Shared:**

- **You:** position, heading and pace (walking, running and sprinting are animated, not sliding);
  your real model (Jason, Lucia, or whoever you play as) unless you chose a `/skin`; health; the
  weapon you hold, where you aim it and every shot you fire (your puppet fires the same number
  of shots, with the flash and the sound; its bullets are harmless, see Damage); the car you
  drive; the seat you sit in (puppets walk to the door and climb in and out).
- **Your look:** body and face sliders and the clothes you wear, item by item, including clothes
  you take off. Your puppet gets them, and other people of that model in their world are not
  changed.
- **Emotes and actions:** `/e` and `/anim`.
- **Damage:** shooting or hitting someone's puppet hurts them in their own game. A dead player's
  puppet lies down and gets up when they respawn.
- **From the host:** time of day, weather, and up to 64 people and 32 cars within 150 m of any
  player, with their drivers and paint. Joiners' own people and traffic are turned off, so
  everyone sees the host's.
- **Shared cars** (`/mpcar`), and riding in them together.
- **Chat**, and name tags over everyone.

**Not shared (yet):**

- **Driving a shared car together:** the driver's own copy is the one that moves, and the
  passengers ride in their copies of it.
- **Scenario emotes on puppets:** emotes that are scenarios do not start on puppets; `/e dance`
  plays a dance clip on them instead, and `/e wave` a gesture clip.
- **Missions, story progress, wanted levels, money and saves:** each player's own.
- **Mixed models:** clothes fit only on the same body model; a Lucia look on a Jason puppet
  can look wrong.
- **Lucia with the trainer's partner swap on:** a viewer with the swap sees Lucia's puppet as the
  partner model.

## On screen

Altify MP draws only small things over the game, with no background:

- name tags over the other players (stacked when they stand close together);
- the last chat lines (left);
- the line you are typing;
- the player list, for 10 s after `/players`.

It shares the screen with the trainer and other plugins (a HUD layer) and draws nothing while
the menu is open.

## Settings

`mods\worldsmith\plugins\altify_mp.settings.txt` (created when you set something; every line
is optional):

```
name=YourName
relay=default        # n0's public relays: default (on), off, or custom (only your relays)
relays=              # your own iroh relays, comma separated (RELAY.md)
dns=on               # look the host up through n0's DNS service
dht=on               # look the host up on the BitTorrent DHT
mdns=on              # mDNS on the local network
lan=on               # the LAN / VPN discovery before the internet
port=27015           # the host's UDP port
lan_port=27016       # the LAN / VPN discovery port
chat_key=59          # the chat key (hex virtual key, 59 = Y)
jason_key=           # a model key (16 hex digits) to show for "jason"; unset, Jason's story model
story_puppets=3      # Jason or Lucia puppets at once (more get a neutral person; they are heavy)
skin.<world id>=...  # your skin per world (set by /skin)
```

## Troubleshooting

| Problem | What to do |
|---|---|
| "no host found with that pass" | Check the pass (it is case-sensitive, spaces count). Is the host still in the world? On a strict network, try the VPN recipe |
| `/players` shows `relay` with a high round trip | Your routers don't allow a direct link. It still works, a little slower. The host can allow the game through the firewall, or use a VPN |
| "the party is full (8 players)" | The world has 8 players. Someone has to leave |
| Joined, but you can't see anyone | Stand near the host: people and traffic are streamed within 150 m. Check `/players` |
| No name tags or chat on screen | The HUD shows only while the game window has the focus and the menu is closed |
| Windows Firewall prompt | Allow on private networks (see [Host a world](#host-a-world)) |
| Antivirus warning | See [below](#why-antivirus-may-flag-this-and-how-to-verify-the-build) |
| Menu > Plugins shows Altify MP "not loaded" | The worldsmith core is too old for this plugin (it needs plugin API 1.9) |
| "version mismatch" | The host and you run different Altify MP versions. The line says who is behind: that player installs the newer DLL |
| "lost the host: trying to rejoin" | The host's game or connection dropped. Wait: you are taken back in when the host is hosting again with the same pass. `/leave` gives up |
| Players stutter on a bad connection | Movement adapts by itself: `/mpdebug` shows each player's `delay` (100 ms on a good link, up to 600 ms on a very bad one) |
| A puppet's clothes look wrong | Clothes fit only the same body model: ask the player for a `/skin` of the model they play |

## Limits

- 8 players per party (the host and 7 others).
- Chat: 200 characters per line, about 1 line a second per player. Names: 24 bytes.
- About 20 updates a second per player. Puppets follow 100 ms behind on a good link, and up to
  600 ms behind on a bad one (the delay follows the jitter by itself). Movement travels as
  datagrams, so a lost packet is skipped instead of holding the newer ones back. A puppet on
  foot is put on the spot only when it is more than 4 m off, a vehicle only past 15 m; smaller
  corrections are spread over a few frames.
- The host streams at most 64 people and 32 cars within 150 m of any player.
- At most 3 Jason or Lucia puppets at once (`story_puppets`); more use a neutral person.

## Security

- **No code or files are ever sent.** Every message is a fixed binary record: positions,
  headings, speeds, model ids, size codes, clothing kit ids, action names, chat text, clock and
  weather. The parser (`src/proto.rs`) checks every length, count, number and character, and
  drops anything else. It has a size cap and a rate limit per player.
- **End-to-end encryption with the pass.** Connections are QUIC with TLS (a fresh key per
  joiner). Inside, every message is also sealed with a key derived from the pass (Argon2id,
  XChaCha20-Poly1305), so relays and lookup services can't read or change anything.
- **Trust.** Anyone with the pass is a member and could pretend to be the host. Share the pass
  only with people you trust. NETWORKING.md has the full threat model.
- **What others learn.** While you host, your node id and IP addresses are published to n0's DNS
  service and the DHT. Anyone in the world sees your IP when the link is direct, as with any
  peer-to-peer game.

## Why antivirus may flag this, and how to verify the build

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
   and each one comes with `SHA-256SUMS.txt`. Check the hash before installing:
   `certutil -hashfile altify_mp.dll SHA256`.

## Build it yourself

```
cargo test
cargo build --release
```

Windows, Rust 1.91 or newer (`x86_64-pc-windows-msvc`). The output is
`target\release\altify_mp.dll`, about 14 MB. All dependencies come from crates.io at pinned
versions (NETWORKING.md lists them with their licences).

The tests include headless loopbacks (`tests/loopback.rs`): hosts and joiners in one process over
127.0.0.1. They cover chat, state and skins, a wrong pass, a bad network (lag, jitter and loss),
a host that drops and comes back, a kick, a flood of junk frames and a full party. Every socket
the tests and `--local` bots open is on 127.0.0.1 only, so they never make Windows Firewall ask.
The test bot (`altify-mp-bot`) can join, swarm or host a fake world for load tests, with a bad
network on purpose (`--lag`, `--jitter`, `--loss`); see the top of `src/bin/altify-mp-bot.rs`.

Armed puppets: a puppet travels like an unarmed one and raises its weapon only while it stands or
for a burst, at any speed, then closes the gap at a matched speed (`armed_rule=1`, the default since
round 19; `armed_rule=0` is the older rule that never fires at a run). `shot_gap_ms` (40 to 1000, default 80) sets how far
apart a puppet fires its waiting shots, and `snap_log=1` logs every puppet put on the spot and
every height blend.

Heights: a puppet on foot stands on the ground of the world it is in. The height its player
reports is used only while that player is in the air (a fall, a climb, flying: the puppet is then
carried along, blended) or to bring a puppet to another floor when this world has ground at the
player's height. A height difference alone puts a puppet on the spot only past 30 m. States say
"in the air" since protocol 4, so every player of a party needs this version or newer.

Testing settings (not for play): `sim_lag`, `sim_jitter` (ms, one way) and `sim_loss` (percent)
in the settings file put the same bad network on the game's own link.

## Credits

- Plugin API: "worldsmith by worldsmithh" (`src/ws_api.rs` is copied from its plugin ABI): see
  its NOTICE.md.
- Networking: iroh by n0 (MIT OR Apache-2.0), and the RustCrypto AEAD and Argon2 crates.

## Licence

GPL-3.0-or-later (LICENSE).
