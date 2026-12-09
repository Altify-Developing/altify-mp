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
