# Altify MP test log

## 2026-12-08

### Headless (no game)

- `cargo test`: 25 unit tests and the iroh loopback (host + 2 joiners, direct paths, wrong pass
  refused) pass.
- Bot swarm against the bot host, loopback, `--local`: 8 bots dial a party of 8 (host + 7). The
  7 get in with direct paths, and the 8th gets "the party is full (8 players)" each time it
  tries. Each bot saw about 2,170 states in 16 s (7 peers at 20 Hz), chat reached the host,
  and everyone left cleanly. Logs: F:\gta6-work\bot-host.log, F:\gta6-work\bot-swarm.log.
- Fixed: bots and the bot host waited for each other's position before moving. Bots now start
  from `BOT_AT` (x,y,z) or the origin after 2 s.

### Live round 1, game hosts (20:09)

Setup: light settings (720p), core = worldsmith main `ddb43a7` (API 1.2), plugin installed,
settings LAN only (relay, dns, dht and mdns off), the game muted, below normal priority.

- The plugin loads in the game (`Altify MP 0.1.0 ... ready in 7 ms`), next to Altify M.A.P and
  the Lua Executor.
- `host mptest round one` from devcmd. A bot (`--local`) finds the game by LAN discovery in
  under 2 s, with a direct path, and gets the game's real clock and weather (14:16, then 14:22,
  14:27 as the game clock runs).
- `players`: `Bot1 [jason] direct`. `say hello from the game` reaches the bot.
- The puppet spawns and is placed every script frame (`mpdebug`: thousands of placements, no
  errors). It moves around the circle the bot walks (screenshots mp-r1-a to d in
  F:\gta6-work\shots). Its tag position (0.75, 0.40) matches the head on screen. Screenshots
  can't show the HUD: shot.ps1 captures the game window, not the overlay window above it.
- **Problem:** the "jason" fallback is the player's own model key. The trainer's partner swap
  maps Lucia's key to the partner model, so the puppets come out as the partner (blonde). Jason's
  64-bit key is in neither the host nor the data lists. Added a `jason_key` setting; the real
  key is still to be found.
- Hot swap mid-session (renamed the plugin aside, copied the new one, re-triggered the core
  reload): the game unloads Altify MP cleanly, the bot gets "the host closed the world", and the
  plugins load again. Hosting again works.

### Round 2, 7 more bots (20:13)

- A swarm of 7 against the game host (Bot1 already in): 6 get in (slots 2 to 7), and the 7th
  gets "the party is full (8 players)". The real host enforces the cap of 8.
- `mpdebug`: 7 live puppets, all placed every frame. A 20 minute soak is running
  (F:\gta6-work\round2-soak.log).
- About 6 minutes into the soak, with the host and 7 bots: no crash, all 7 puppets live and
  placed every frame. When the bots switched skin to the soldier key, the game respawned their
  puppets (new handles). The odd `place_entity` -2 was the old handle placed once after it was
  deleted on a respawn; fixed by clearing the puppet first.
- **Problem:** the puppets came out as the partner model and oversized. The trainer's per-model
  body sliders and the partner swap apply to every copy of the player's own model key. "jason"
  now becomes a neutral person (the trainer's soldier key) unless `jason_key` is set.
- The round was interrupted at 20:15: the coordinator closed the game for the user's CS2
  session and restored settings.ini and options.ini. The bots and watchers are stopped. The
  latest plugin build is installed for the next round.

### Not yet tested live

- The game as a joiner of the bot host: density at 0, clock and weather from the host,
  mirrored peds and vehicles.
- Player vehicles (phase 4, now in code): a vehicle puppet while a player drives, with the
  person hidden under it.
- The 20 minute load test (it got to about 6 minutes).
