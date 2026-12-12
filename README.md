# Altify MP

Unofficial community build based on
[Altify-Developing/altify-mp](https://github.com/Altify-Developing/altify-mp). This version adds
enhanced player markers and periodic visibility correction for remote player cars. It keeps the
upstream protocol version; it is not an official Altify-Developing release.

Multiplayer for **worldsmith-expanded**. One player hosts their world, and friends join it with a
pass. Every player runs their own game. The host's world sets the time, the weather, and the
people and traffic around the players. Everyone else appears as a real person in your world who
walks, runs, drives, rides, emotes and falls when hit, wearing their own clothes and body sliders.

No port forwarding, VPN or server is needed: `/host` and `/join <pass>` find each other through
the local network, public lookup services and relays.

Based on Altify MP 0.2.2, protocol 7 (Menu > Plugins shows both). Needs the
[wstrainer-expanded](https://github.com/Altify-Developing/wstrainer-expanded) trainer with plugin
API 1.9. Installing, updating, removing and reporting a bug: [INSTALL.md](INSTALL.md). What
changed: [CHANGELOG.md](CHANGELOG.md).

Paths below use `%LOCALAPPDATA%\worldsmith\`, the trainer's usual data folder. It is the folder
that holds `worldsmith.log`; [INSTALL.md](INSTALL.md) says how to find it if yours is elsewhere.

## Status

Every live test so far ran on one PC: the game hosting and test bots joining over 127.0.0.1,
read mostly from the logs ([TESTLOG.md](TESTLOG.md)).

| Part | Status |
|---|---|
| Host, join, leave, `/players`, kick, a full party, version mismatch | seen live with bots |
| Pass handling: made passes, common passes refused, wrong passes refused | seen live with bots |
| Puppets walking, running, driving, riding, emotes, falling, dying | seen live with bots |
| Looks (body sliders, clothes), `/skin` | seen live with bots; clothes across body models not handled |
| Player blips on the minimap and pause map: colours, car and downed icons | unit tested; not seen live |
| Weapons, aiming, shots on puppets | seen live; some shots do not show, armed puppets fall behind now and then |
| The host's time, weather, people and traffic | seen live with bots |
| Shared cars (`/mpcar`) | seen live riding; driving together is not synced |
| A trainer-spawned empty car reaching the other players | unit and session tested; not seen live |
| Internet lookup (n0 DNS, DHT) and the relay path | seen live bot to bot on one PC |
| Two real players on two PCs, hole punching through two real routers | untested |
| Your own relay or pkarr server (RELAY.md) | untested |
| A crash with 7 story puppets | seen once, not explained; capped at 3 |

## The four repositories

| Repository | What it is |
|---|---|
| [wstrainer-expanded](https://github.com/Altify-Developing/wstrainer-expanded) | The trainer that loads this plugin (fork of worldsmith by worldsmithh). |
| [altify-mp](https://github.com/Altify-Developing/altify-mp) (this one) | Multiplayer. |
| [altify-map](https://github.com/Altify-Developing/altify-map) | The F2 map with a 3D mode. |
| [altify-lua](https://github.com/Altify-Developing/altify-lua) | Lua scripts and the F4 Lua console. |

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
10. [Security and privacy](#security-and-privacy)
11. [Why antivirus may flag this, and how to verify the build](#why-antivirus-may-flag-this-and-how-to-verify-the-build)
12. [Build it yourself](#build-it-yourself)
13. [Credits](#credits) and [Licence](#licence)

## Install

The full steps, with updating, removing and bug reports, are in [INSTALL.md](INSTALL.md).

1. You need wstrainer-expanded (worldsmith-expanded) with plugin API **1.9** or newer. Menu > Plugins lists the
   plugins it loaded, with their versions. Every player needs the same plugin version: a
   player with another one is told "version mismatch" and who has to update. This version
   speaks protocol 7 (a joiner can share a car it made): a protocol 6 player and a protocol 7
   host are told "version mismatch". Protocol 5 turned the pass into keys differently from
   protocol 4, so a protocol 4 player doesn't find a newer host at all ("no host found"):
   everyone updates together.
2. This community repository currently publishes source only. Build `altify_mp.dll` yourself as
   described below; the upstream release DLL does not include these changes.
3. Put it in `%LOCALAPPDATA%\worldsmith\plugins\`.
4. Start the game. Menu > Plugins lists "Altify MP".

To uninstall, delete the DLL. It doesn't change your game files or saves.

## Host a world

1. Load your save and stand where you want to play.
2. Type `/host` alone: the plugin makes a strong pass of five words and shows it, for example
   `otter-moon-cliff-salt-ruby`. Or pick your own with `/host <pass>`: at least 8 characters,
   and not a common one (`12345678`, `password1`, `gta6gta6` and the like are refused, because
   other parties pick them too and would land in your world). A short pass is accepted with a
   note; four or more random words are best.
3. Give the pass to your friends, in a private message. Anyone with it can join, and the pass
   is also how they find you, so treat it like a key.
4. `/players` shows who is in and how each is connected (`direct` or `relay`, and the round trip).
5. `/leave` closes your world. When the host leaves, the party ends for everyone: they get "the
   host closed the world" and return to their own game, with their own clock, weather, people
   and traffic back. There is no host migration. To carry on, someone else hosts with a new
   pass and the others join them.

As host you can `/kick <name>` a player; they are told why, their connection is closed, and they
cannot come back on it (they can `/join` again, so change the pass if you mean it).

When you host and open your pause menu, your friends stay in the world: the connection keeps
going, they keep seeing and hearing each other, and chat works. Your own game is paused under the
menu (the game stops every script there), so for them your player, your traffic and the clock
stand still until you close it. When the menu closes, however it was opened or closed (keyboard
or controller), every remote puppet snaps to where its player really is instead of catching up
slowly; a joiner's puppets do the same after the joiner's own pause. While at least one friend is
in your world, script pauses (such as the M.A.P "game paused" hold) do not pause your game;
`host_pause=0` in the settings turns that off.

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
| `could not join: 2 parties on your network use this pass (...)` | Two hosts on your network picked the same pass. `/join <pass> <ip>` picks one; a longer pass avoids it |
| `note: this is a new world on this pass` | After a rejoin: the host restarted its world, or another party uses the same pass |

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
| `/host [pass]` | Opens your world to anyone with the pass; alone, it makes a strong pass and shows it |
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

A car you spawn from the trainer menu is shared automatically when the trainer's spawn journal says it is ready. An empty car stays in its creator's game until then; if it does not appear, `/mpcar <model key>` is the manual fallback.

Testing helpers (you don't need these to play): `/mpdebug` (puppets and links), `/mpcam <slot>`
(a camera on a player), `/mphurt <slot> <n>`, `/mpshot <file> <w> <h>` (the HUD as a picture).

### Dev link

For the maintainers (and their debugging helpers): text sent through the world's connection
into a log file beside the plugin, `altify_mp-devlink.log` in the trainer's plugins folder.

- `/mpdev <text>`: a note for every player in the world (the host relays it like chat). Each
  game writes it to its log and shows `[dev] name: text` in chat.
- `/mpdiag`: asks every player for a diagnostic snapshot. Each game answers by itself with its
  build, the trainer core version, its role and links (direct or relay, round trip, loss,
  bandwidth), its `/mpdebug` text and its last error lines. The snapshots go to the log only (in
  parts of up to 3000 bytes); chat says `[dev] diag from name saved`. Your own snapshot is saved
  beside them. A player answers one ask per asker every 10 seconds.
- On join, the joiner and the host each send one line: `Altify MP <version> protocol <n> dll
  <first 12 hex digits of the DLL's SHA-256>`. It goes to the log, and to chat when it differs
  from yours, so mismatched builds show at once.

A log line is the UTC time, the sender's name and slot, the sender's build line as it sent it,
the kind and the text; a snapshot's lines follow it, indented. The log moves to `.log.old` past
4 MB.

What arrives is only written down: it is never run, never read as a command and never acted on,
and control and text direction characters are removed before it reaches the log or the chat. A
message is at most 3000 bytes and each player may send 5 a second (10 at once); the rest is
dropped and counted (`dev link dropped` in a snapshot). It works only inside a world. Set
`devlink=0` to send nothing and ignore everything received. The dev link is a new message type in
protocol 7: older builds drop it with one line in their log, nothing else.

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
- **Emotes and actions:** `/e`, `/act` and `/anim`.
- **Damage:** shooting or hitting someone's puppet hurts them in their own game. A dead player's
  puppet lies down and gets up when they respawn. A fatal multiplayer hit gives the game 15
  seconds to respawn you naturally; if it does not, Altify MP restores your health at your current
  location and retries briefly if the game has not recovered yet.
- **From the host:** time of day, weather, and up to 64 people and 32 cars within 150 m of any
  player, with their drivers and paint. Joiners' own people and traffic are turned off, so
  everyone sees the host's.
- **Shared cars**: trainer-spawned cars (empty or occupied) appear for every player, and `/mpcar` makes one on demand. Riding in them together works; driving a shared car together does not.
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

- a friendly blip for each other player on the minimap and the pause map, in the same colour order
  as the name tags and player list: a car icon while they drive, a downed icon at zero health. A
  missing blip is checked for every 250 ms and made again;
- name tags with approximate range and down/vehicle status (stacked when close together);
- the last chat lines (left);
- the line you are typing;
- the player list, for 10 s after `/players`.

It shares the screen with the trainer and other plugins (a HUD layer) and draws nothing while
the menu is open. The game's own pause map still shows the player blips.

A locally modified DLL has a different hash from the official build. The `/join` mod check may
offer to replace it; accepting that repair removes these local marker changes.

## Settings

`%LOCALAPPDATA%\worldsmith\plugins\altify_mp.settings.txt` (created when you set something; every line
is optional):

```
name=YourName
relay=default        # n0's public relays: default (on), off, or custom (only your relays)
relays=              # your own iroh relays, comma separated (RELAY.md)
dns=on               # look the host up through n0's DNS service
dns_server=          # your own pkarr server instead of n0's DNS, https://.../pkarr (RELAY.md)
dht=on               # look the host up on the BitTorrent DHT
relay_only=0         # 1: never connect directly, so other players never see your IP (slower)
mdns=on              # mDNS on the local network
lan=on               # the LAN / VPN discovery before the internet
port=27015           # the host's UDP port
lan_port=27016       # the LAN / VPN discovery port
chat_key=59          # the chat key (hex virtual key, 59 = Y)
jason_key=           # a model key (16 hex digits) to show for "jason"; unset, Jason's story model
story_puppets=3      # Jason or Lucia puppets at once (more get a neutral person; they are heavy)
skin.<world id>=...  # your skin per world (set by /skin)
mirror_rate_direct=10  # host: people and traffic updates a second to a joiner on a direct link
mirror_rate_relay=5    # host: the same on a relayed, lossy (over 3 %) or slow (over 250 ms) link
mirror_budget_kb=16    # host: at most this many KB a second of people and traffic per joiner
host_pause=1           # host with friends in: script pauses do not pause your game (0: they do)
devlink=1              # the dev link (/mpdev, /mpdiag, the build line on join); 0: off both ways
```

## Troubleshooting

| Problem | What to do |
|---|---|
| "no host found with that pass" | Check the pass (it is case-sensitive, spaces count). Is the host still in the world, on the same Altify MP version? On a strict network, try the VPN recipe |
| "that pass is too common" | Pick a longer, unusual pass, or type `/host` alone for a made one |
| "no relay answers" | n0's relays or yours (`relays=`) can't be reached: friends who can't connect directly can't reach you. Check the internet connection and the `relays=` line |
| `/players` shows `relay` with a high round trip | Your routers don't allow a direct link. It still works, a little slower. The host can allow the game through the firewall, or use a VPN |
| "the party is full (8 players)" | The world has 8 players. Someone has to leave |
| Joined, but you can't see anyone | Stand near the host: people and traffic are streamed within 150 m. Check `/players` |
| A car I spawned is not on my friend's screen | The car you are in syncs automatically, and a trainer-spawned empty car is shared when the trainer's spawn journal says it is ready. If it still does not appear, use `/mpcar [model]` as the manual fallback. |
| My action is not on my friend's screen | Use `/e <action>`, `/act <action>` or `/anim <action>`. Actions started from the trainer menu are not sent. |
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
- The host streams at most 64 people and 32 cars within 150 m of any player. Each joiner gets
  the people within 120 m of it and the cars within 150 m, the nearest 40 m (cars 70 m) at the
  full rate and the rest a third as often, within its budget (`mirror_budget_kb`).
- `/mpdebug` ends with a `bandwidth` line per link: bytes a second out and in, split into
  player states, the world (people and traffic) and the rest.
- At most 3 Jason or Lucia puppets at once (`story_puppets`); more use a neutral person.

## Security and privacy

**The pass is the key to your world, and also its address.** Your host's address on the internet
is worked out from the pass. So:

- Anyone with the pass can join, and can also pretend to be your host: if they host with the same
  pass, new joiners and players who rejoin may land in their world instead of yours. Share the
  pass only with people you trust, and pick a new one if it gets out.
- Two parties that pick the same pass find each other's host. That is why common passes are
  refused. On a local network both hosts are listed and you pick one; over the internet you may
  simply land in the other world (a rejoin then says "new world on this pass"). `/host` alone
  makes a pass nobody else will have.
- Your host's address is public while you host, and anyone who sees it can try passes against it
  offline. Each try is made slow on purpose (Argon2id, 64 MiB), which makes long passes safe and
  short ones merely slow to guess. Four or more random words are plenty.
- Someone who knows the address but not the pass can't get in, can't take a place in your party
  and can't read or change anything.

**Nothing but game state crosses the network.** No code, no files, no commands. Every message is
a fixed record (positions, model ids, clothing codes, action names, chat text, clock, weather),
checked field by field, size by size, and rate limited per player. A player can only move and
dress their own puppet: chat from others is shown, never run as a command, and nobody can spawn
things in your world beyond their own puppet and car, a few times a second at most. A joiner can
ask the host for a car (`/mpcar`) next to itself only. Everything is encrypted with the pass on top of
QUIC's own encryption, so relays and lookup services can't read or change it.

**Who sees your IP address:**

| Who | Sees your IP? | When |
|---|---|---|
| The other players in your world | Yes | When your link to them is direct (`/players` says `direct`). Joiners connect only to the host, so a joiner's IP is seen by the host, not by the other joiners |
| The relay (n0's public relays, or yours) | Yes | Always while you are in a world: it is how a link starts. It never sees game data |
| n0's DNS service and the BitTorrent DHT | No IP is published there | The host publishes only which relay it uses, under its address. DHT and DNS servers do see the IP your lookups come from, like any lookup |
| Your router, by UPnP / NAT-PMP | It is asked to open a port | While you host or join, unless `relay_only=1` |
| Your local network | Yes | mDNS and the LAN discovery announce the host there |

**`relay_only=1`** in the settings never makes a direct link: the other players never learn your
IP, only the relay does. Every packet then goes through the relay, so movement is a little more
delayed (`/players` shows the round trip). It also turns off LAN discovery, mDNS and typed
addresses. If both sides want direct links, leave it at 0.

NETWORKING.md has the full threat model, and RELAY.md how to run your own relay so that the relay
is someone you trust.

## Why antivirus may flag this, and how to verify the build

Some antivirus tools flag DLLs that open network connections, punch through routers and use
encryption, all of which a peer-to-peer mod does. What the networking code does:

- It opens UDP sockets, but only after `/host` or `/join`. It talks only to:
  - the other players in your world;
  - n0's lookup and relay servers;
  - the BitTorrent DHT (to publish or find the host's address);
  - your local network (discovery).
- While hosting, it may ask your router to open a port (UPnP / NAT-PMP), as many games do (not
  with `relay_only=1`).
- It stops completely on `/leave` and when the plugin unloads. Nothing runs at startup until you
  host or join.
- It never sends, receives, downloads or runs files or code. Only game state and chat cross the
  network.

To verify:

1. Read the source: `src/net.rs` (transport), `src/lan.rs` (discovery), `src/proto.rs` (every
   message), `src/crypto.rs`.
2. Build it yourself (below), and compare its behaviour with the release.
3. Releases are built from the tagged public source with the two commands below, and each one
   comes with `SHA-256SUMS.txt`. Check the hash before installing:
   `certutil -hashfile altify_mp.dll SHA256`.

## Build it yourself

```
cargo test --release --locked
cargo build --release --locked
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
in the settings file put the same bad network on the game's own link. `sim_link_loss`
(percent) and `sim_link_rtt` (ms) on the host only tell the mirror rate rule each joiner's link is
that bad (NETWORKING.md), without touching the link.

## Credits

- Plugin API: "worldsmith by worldsmithh" (`src/ws_api.rs` is copied from its plugin ABI): see
  its NOTICE.md.
- Networking: iroh by n0 (MIT OR Apache-2.0), and the RustCrypto AEAD and Argon2 crates. Every
  dependency and its licence: [THIRD-PARTY.md](THIRD-PARTY.md).

## Licence

GPL-3.0-or-later (LICENSE).
