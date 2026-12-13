# Changelog

All notable changes to Altify MP are listed here. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/) and the version numbers follow
[Semantic Versioning](https://semver.org/). The commit messages and [TESTLOG.md](TESTLOG.md) hold
the details.

Two numbers matter: the release version (`Cargo.toml`) and the wire protocol (`proto::VERSION`).
Menu > Plugins and `worldsmith.log` show both, for example `Altify MP 0.1.0 (protocol 5)`. Every
player of one party needs the same protocol.

How each entry was tested:

- **seen live**: in the game, with the game hosting and test bots joining over 127.0.0.1 on one
  PC, mostly read from the logs (a few rounds also took screenshots);
- **loopback**: the headless tests in `tests/loopback.rs` and the unit tests, no game;
- **untested**: built and unit tested at most.

Two real players on two PCs and two networks have not played together yet. Hole punching through
two real routers is untested.

## [0.2.5] - 2026-12-13

Still protocol 7.

### Fixed

- Player blip colours: the colour is a blip modifier applied on the sync after the blip is made, so each player gets their own colour on the minimap and the pause map. Seen in game.

## [0.2.4] - 2026-12-13

Protocol 7. A protocol 6 player cannot join a protocol 7 party, so every player updates together.

### Added

- An empty car spawned through the trainer menu now appears for every player, and goes when it is removed, destroyed, or its owner gets in. The trainer writes the spawned model to `spawn-journal.txt` beside its `worldsmith.log` (the trainer folder, one up from `plugins`); the joiner finds the new car next to itself, sends a stable share id to the host, and the host's copy is mirrored to everyone except the owner. Host-made cars already came through the world mirror and keep working. Bounded to 6 cars per player and 16 host copies; one share a second per player (removals are not limited). By Ggfortnite99. Unit and session tested; not seen live.
- `/tp` teleports you, and your car, beside the nearest player; `/tp <name>` beside the one whose name starts with or contains it. `/tp x y z` stays the trainer's own. Unit tested.
- Dev link for the maintainers: `/mpdev <text>` notes to every player, `/mpdiag` diagnostic
  snapshots answered by each game, and a build line (version, protocol, DLL hash prefix) each way
  on join, all written to `altify_mp-devlink.log` beside the plugin. Data only, cleaned, at most
  3000 bytes a message and 5 a second per player, `devlink=0` turns it off. A new message type in
  protocol 7 (0.2.4 is protocol 7 for the shared cars, so a 0.2.3 player cannot join anyway). Unit and loopback tested; not yet seen live.
- Actions started with `/act` now play on the other players' puppets too, like `/e` and `/anim`, by
  Ggfortnite99. The action still runs on your own game; `/act` is not taken over. Unit tested.
- Improved player blips on the minimap and the pause map, by Ggfortnite99: each player has their own colour, in the
  same order as the name tags and player list, a car icon while driving, a downed icon at zero health, and a
  slightly larger marker. A blip falls back to the player's ped or car if the other puppet is not
  ready, changes icon in place, and is checked every 250 ms and made again if the game removes it.
  Seen live: the car icon and the walking player's marker on the minimap and the pause map, and
  (after a fix) the per-player colours: the colour keys are blip modifiers (BLIP_ADD_MODIFIER),
  not the unnamed override native, which hid the dot; red, yellow, pink and teal dots were seen
  with a bot. The downed icon is not verified live.
- Automatic revive after a fatal multiplayer hit, by Ggfortnite99: when another player's hit kills you, the game gets 15 seconds to respawn you itself; if you are still dead then, Altify MP restores your full health where you are, trying once a second up to 5 times. Nothing is pending after you leave a world or the plugin unloads. A failed health read is not taken for a death. Unit tested; not verified in a live multiplayer death. The wire protocol is unchanged.
- Host pause, by Ggfortnite99: while you host with at least one friend in the world, a script pause
  (`SET_GAME_PAUSED`, for example the Altify M.A.P "game paused" hold) no longer pauses the shared
  world, and remote puppets snap to where their players really are when you close your pause menu
  (Esc or P) instead of catching up slowly. `host_pause=0` turns the forced unpause off (not verified live). The
  game's own pause menu still stops your game: it stops every script, so no native can keep your
  traffic, clock and own player moving under it (seen live, see below).

### Fixed

- From the first two-PC session (joiner on a relay, 200 ms): a world that ended while the game
  stood still said nothing, because ending deletes the puppets first and each delete waits for the
  game; the reason is now said first, deletes wait while the game runs no scripts (the worker
  and the network never stall on them), and a stop of the game's scripts over 5 s is written to
  the log once. The 30 s game hang in that session was in the game's own main loop (no plugin or
  trainer frame in it; the plugin's worker was only waiting on it). Unit tested.
- A `/mpcar` asked for by a joiner is made at the joiner's ground height there, and a parked
  mirrored car (no driver, slower than 0.5 m/s) is set on the joiner's own ground: the host's world
  may not have the ground loaded where the joiner is, so the car floated about 1.5 m up. Unit
  tested; not seen live yet.
- A player's car (or person) could stay invisible on a joiner's screen: the trainer lets a plugin
  keep at most 64 people and cars, and refuses more without a word, and a joiner's mirrored world
  (up to 64 people and 32 cars) used all of it. The mirrored world now leaves room for every
  player's puppet and car, and a player's puppet takes the place of a mirrored one when the cap
  is full. Seen in the second two-PC session (the host's car stayed invisible); unit tested.
- `/tp` beside a player could land on a roof: it now picks a spot 2.5 m around the player whose
  ground is on the player's own level, or the player's spot itself. Unit tested.
- A player's puppet showed undressed on a Play-as body (cs_mandy, seen live): the trainer strips
  the puppet before it puts on the worn items, and those wardrobe items do not go on that model.
  Clothes items now go only to Jason and Lucia puppets; any other body keeps the clothes its model
  spawned with (body sizes still go). An empty clothes list never strips a puppet.
- A stopped mirrored car with a driver is also set on the joiner's ground (two cars of the host's
  traffic hung 4 m up under a bridge, seen live); `/mpdebug` counts the cars set down. A moving
  mirrored car rides on the joiner's ground at its model's height (learnt when a car of that
  model stood still), within 4 m of the host's height: the host's game moves far traffic without
  physics and its height there was off by metres (700 corrections in 5 minutes, seen live). `/mpdebug` shows each player's look, and car sharing is logged.
- The build line sent on join hashes the file the running plugin was loaded from, not
  `altify_mp.dll` in its folder (a host loading its build from another file reported the hash of
  an old 0.2.3 file). Unit tested.
- Shared trainer cars: the spawn journal is read where the trainer writes it, beside its
  `worldsmith.log` (the larp installs keep it in `mods\worldsmith`, not `%LOCALAPPDATA%`); a
  car is looked for within 25 m, inside the host's own 30 m check, so the host no longer refuses
  a share the joiner counts as made; one of our own puppet or mirror spawns, which writes the
  journal too, is never taken for the player's car however long it blocks; the host holds at most
  6 copies per player, so one player cannot push the others' cars out; and when the host's copy
  goes, the player's own car stays in their game (it is only no longer shared). Unit tested.
- A paused host no longer drops its friends. While the game runs no scripts (your pause menu, a
  loading screen) Altify MP keeps only the network going and leaves out spawns and reads that
  wait for the game; before, a puppet spawn under the pause menu held the connection up to 10 s
  and the joiners left with "the host went quiet" and rejoined over and over. Seen live: two bots
  stayed in the world through a 95 s host pause, chatting and seeing each other move.
- Remote puppets snap to their newest state after any pause that stopped the game (a gap of 0.75 s
  in the script tick), however the menu was opened or closed (by design also a controller's Options button; seen live with the keyboard), on the host and on a joiner. Seen live: "snapped 2 remote players" on closing.
- Host pause: the game script thread made unpausable gets its pause back as soon as the last
  friend leaves, you leave the world, or the plugin unloads (unload waits for it); it runs every
  frame before the tick throttle; Esc that closes the trainer menu or another overlay no longer
  counts as a pause key; `/mpdebug` shows the host pause state.

## [0.2.3] - unreleased

Still protocol 6.

### Added

- Player markers like GTA V, by Ggfortnite99: a friendly map blip per player (on their car while they drive), name tags with the distance and [IN VEHICLE] or [DOWN], a colour per player in tags and the player list, and a check every 250 ms that a player's car puppet is visible. Blips are removed when you leave a world or the plugin unloads.

## [0.2.2] - 2026-12-12

Still protocol 6.

### Fixed

- A player's car stayed invisible for the others when its first spawn failed (often right after a far teleport, before the area was loaded): the car puppet was never tried again until the model changed. It is now tried again every 5 seconds, and each failure is logged. Seen in the first two-PC session; the fix is unit tested only.

## [0.2.1] - 2026-12-11

Still protocol 6: plays with 0.2.0.

### Added

- `/join <pass>` first checks the plugins folder against the official list (`mods.txt` in Altify-Developing/altify-mods). Missing or different plugins are named with their GitHub repository, and the same `/join <pass>` again within 5 minutes downloads them all, checks each SHA-256 and joins. Only addresses under github.com/Altify-Developing are accepted. Without GitHub the join goes on as before; `mod_check=0` turns the check off. Unit tested; the download was tested against the live GitHub list outside the game.

## [0.2.0] - 2026-12-11

Protocol 6. A protocol 5 player cannot join a protocol 6 party, so every player updates together.
Needs wstrainer-expanded with plugin API 1.9. Tested with bots and the headless tests only; this
is the first build meant for two players on two PCs.

### Changed

- Each joiner gets only the mirrored people and cars near it, under a byte budget, and is told at once what left its interest. Loopback and bots.
- Mirror frames are quantised against an anchor, send models only until acknowledged, leave unchanged entities out and refresh in full every two seconds. Loopback and bots.
- Relayed, lossy and slow links get the mirrored world less often (`mirror_rate_direct`, `mirror_rate_relay`, `mirror_budget_kb`). Loopback.
- Player states are quantised and skip zero fields, about 30 bytes for a walking player instead of 72. Loopback and bots.
- `/mpdebug` shows bytes per link split into player states, mirrored world and the rest.
- The players list always shows measured loss; a poor link earns the full world rate back after five good seconds.

### Fixed

- Mirrored people and cars no longer flicker in and out: the host keeps what it streams, a joiner keeps an entity a snapshot left out for 3 s, and ids wait 5 s before reuse. Loopback at 0, 4 and 20 percent loss.
- An entity walking along the edge of a joiner's interest stays until it is ten metres past.
- Player states keep their speed, move and heading through protocol 6, so walkers no longer snap.

## [0.1.0] - 2026-12-10

First release. Protocol 5. Needs wstrainer-expanded with plugin API 1.9.

### Added

- `/host [pass]`, `/join <pass> [ip[:port]]`, `/leave`, `/players`, `/kick <name>`: peer to peer over iroh, up to 8 players, found by the pass on the local network, through n0's DNS service and the BitTorrent DHT, with a relay fallback. Seen live (bots on one PC). The internet lookup and the relay path were seen live bot to bot on one PC; two real routers are untested.
- `/host` alone makes a pass of five words; common passes are refused and short ones get a note. Seen live.
- The pass goes through Argon2id (64 MiB, three passes, a new salt), and a joiner proves the pass in its hello before it gets a place; handshakes are bounded per source. Wrong passes against the host address were refused live (bot side).
- Puppets: each player shows as a person who walks, runs and sprints, drives, rides as a passenger in shared cars, emotes (`/e`, `/anim`), falls when hit and lies down when dead. Seen live with bots.
- Looks: body and face sliders and clothes item by item travel with the player; `/skin <model>` sets the model others see. Seen live with bots; clothes across different body models are not handled.
- Weapons in hand, aiming and shots on puppets, with harmless bullets. Seen live; some ordered shots do not show as fired, mostly on the neutral person model.
- The host's world: time, weather, and up to 64 people and 32 cars within 150 m of any player, with drivers and paint. Seen live with bots.
- Shared cars (`/mpcar`) that players ride in together. Seen live; driving a shared car together is not synced.
- Chat (`/say`, or the Y key), name tags, the player list, and a HUD layer that shares the screen with the trainer. Seen live; the on screen look was checked only from HUD screenshots of the overlay.
- `relay_only=1` hides a player's IP from the other players; joiners do not publish themselves to the DHT or DNS. Seen live with two bots.
- Your own relays and your own pkarr server instead of n0's (`relays=`, `dns_server=`; see RELAY.md). Untested against a self hosted relay.
- The player is told when no relay answers. Loopback.
- Joiners try to rejoin by themselves when the host drops (4 tries, 6 s apart). Loopback.
- Each hosting has an instance number, so two parties on one pass are listed on the LAN instead of merged, and a rejoin into another world is said. Loopback.
- The test bot `altify-mp-bot` (join, swarm, host a fake world, simulated lag, jitter and loss), used for every live round.
- Menu > Plugins and the log show the protocol number next to the version.
- Documentation: README, NETWORKING.md (threat model), RELAY.md (running your own relay), TESTLOG.md, INSTALL.md, RELEASE.md and THIRD-PARTY.md.

### Changed

- Protocol 5 turns the pass into keys differently from protocol 4: a protocol 4 player finds no host at all. Seen live with a protocol 4 bot.
- Movement travels as datagrams on the sender's clock with bounded queues, and the puppet delay follows the jitter (100 ms on a good link, up to 600 ms on a bad one). Seen live with simulated bad links.
- Armed puppets travel like unarmed ones and raise the weapon only to fire (`armed_rule=1`, the default). Seen live; such puppets still fall behind now and then.
- What one player sends reaches only its own puppet and only so often, and every message kind is fuzzed both ways in the tests. A host can no longer have a joiner make story leads as the people of its world. Loopback.
- At most 3 Jason or Lucia puppets at once (`story_puppets`); more use a neutral person. A crash with 7 story puppets was seen once and is not explained.

### Fixed

- Links over the relay dropped after 8 to 20 seconds because a half read frame was lost; frames now come from their own reader task. Seen live, 2 minutes stable over the relay.
- A joiner of another version now says hello before it gives up, so the host is told who has to update. Seen live with a protocol 4 bot (round 14).
- A crashed joiner gives its place back, and a slot given back is reported gone before it can be taken again. Loopback.
- The host holds more connections than party places, so a player dialing while another leaves is not told the party is full. Loopback.
- Puppets on foot keep the ground of the world they are in; a puppet far above or below its player is put on the spot at once. Seen live (round 18).
- A car puppet wrecked in one world is dropped and made fresh. Not seen live: no moving car puppet could be wrecked.

[Unreleased]: https://github.com/Altify-Developing/altify-mp/compare/v0.1.0...HEAD
[0.1.0]: https://github.com/Altify-Developing/altify-mp/releases/tag/v0.1.0
