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

### Round 3 (20:38), after CS2

Same setup, with the round guard running: it mutes every 30 s, and if cs2.exe appears it closes
the round within 2 minutes and restores the settings.

- **Host streaming:** the game hosts and a probe bot joins. In 30 s the bot saw 64 ped ids and 32
  vehicle ids (the full budget) and a sample vehicle key, `f1f7ff01f23fe089`.
- **Game joins a bot host** (fake world: fast clock, changing weather, 4 peds, 2 cars):
  - the game finds the bot host by LAN discovery and joins; the host's puppet is live;
  - 4 of 4 mirrored peds are live; the host's clock and weather are applied (22:42 at night,
    05:31 at dawn; screenshot mp-r3-mirrors-hud);
  - with density 0 the roads empty out.
- **Mirrored vehicles:** they first failed. The host's script spawn timed out on an ordinary car
  ("not done in time, status 7"). Fixed in the host (worldsmith `259ad99`): plugin cars now use
  the trainer's own car spawn, which loads the model first. After that, 2 of 2 are live.
- **HUD screenshots:** the host draws the overlay only while the game window has the focus (by
  design), and a hidden test game never has it. New: `mpshot <file.bmp> <w> <h>` renders the HUD
  to a picture, and F:\gta6-work\tools\shot-hud.ps1 lays it over a capture of the game. Verified:
  the player list (`BotHost  direct`) and chat both ways show (mp-r3-hud-hud.png).
- **Jason found:** `player_story000_01` spawns Jason (checked with the trainer's `spawnped`,
  mp-r3-story.png). "jason" puppets now resolve that name on the player's machine; the
  `jason_key` setting still overrides it.
- **Hot swaps:** the plugin, and then the core with it, unloaded and reloaded several times while
  joined. The bot host saw "GameHost left", the puppets were gone after each unload, and
  rejoining worked each time.
- **Host quits** (bot process killed): the game noticed after about 16 to 19 s (the 15 s
  silence limit) and cleared its puppets and mirrors. Cut the limit to 8 s, with a 1 s keepalive
  from joiners, so a quiet joiner isn't taken for gone. The weather the host froze is now
  unfrozen after leaving.
- **Wrong pass:** `join the wrong pass` next to a bot host with the right one: no join, and the
  host saw nobody.
- **Player vehicles:** a bot reports driving `f1f7ff01f23fe089`, and the game spawns a vehicle
  puppet for it and drives it along the bot's path (`mpdebug`: `car Live(...)`). The person
  puppet waits hidden under it.
- 20 minute load test with 7 bots against the game host: running (round3-soak.log).
- **20 minute load test** (21:01 to 21:22), the game hosting with 7 bots:
  - no crash, and no bot dropped; each bot received about 154,800 states;
  - all 7 puppets live in every 2 minute sample;
  - when the bots ended their run, the game removed their puppets;
  - the HUD showed "hosting (8 players)", all `direct`, with chat and name tags
    (mp-r3-load-hud.png).
- **perf under that load:** the script-thread frame cost 205 ms/s with 8 players (236 us
  average, 867 calls/s over 1,157 s), against about 10 ms/s with one bot. Two causes:
  - the plugin's tick ran on every frame of every script thread;
  - the host scanned for nearby entities around each player, 10 times a second.

  Fixed: the tick runs at most about 100 times a second, and players within 60 m of each other
  share one scan. Same load afterwards: 69 ms/s (51 us average, 120 s window), all 7 puppets live.
- **Tags vs list:** a name tag could sit on top of the player list; tags inside the list's box
  are skipped while it shows.
- Round ended 21:26: game closed unsaved, settings restored from the `.user-backup` copies,
  bots and guard stopped. Installed: core = worldsmith main `259ad99`, plugin = this build.
- **Host test flake:** `chat::tests::chat_key_setting` failed once out of 6 runs. It is an
  existing chat test that shares the chat key with another test, not related to the plugin API.

### Internet path, bot to bot (21:30)

- **Lookup only** (joiner `--no-lan`: no LAN probe, no mDNS): the joiner found the host by pass
  through n0's DNS service and the DHT, and was in the world after 2.6 s. The path was direct
  with a 2 to 6 ms round trip; both ends are on this PC, so the host's published local
  addresses work directly.
- **Relay only** (joiner `--relay-only`: no direct IP paths at all): in the world after 2.2 to
  2.6 s through n0's relay, with a 130 to 300 ms round trip.
- **Bug found and fixed:** over the relay the link died 8 to 20 s after connecting, with no
  QUIC close reason. Cause: `read_frame` ran inside `tokio::select!`, so whenever the tick or a
  send won, the half-read frame was dropped along with the bytes already read, and the stream
  fell out of step. Frames now come from a reader task of their own. After the fix: 2 minutes
  stable over the relay, about 19 states a second.
- **Limits of this test:** both ends are on one PC and one network. It proves the lookup and
  the relay fallback, not hole punching through two real NATs.

### Puppets walk (22:00 to 22:25), from the user's report

The user saw stiff puppets that floated and twitched in place (one standing on a pickup's bed),
all facing one way. Causes and fixes:

- **Stiff and twitching:** every frame the puppet was put on the spot with SET_ENTITY_COORDS
  while the trainer's stand-still task held it. That fought the game's own physics and
  animation, and froze the pose. Now the game moves it: a go-to task toward where the remote is
  heading, at the remote's pace (continuous walk, run and sprint blend, plus a catch-up boost
  when it trails), and the idle animation with a turn to the remote's heading when it stands.
  It is put on the spot only when more than 4 m off (rare), and nudged out of any car it
  spawns in.
- **Tasks did nothing at first:** the game ignores tasks given from a script thread other than
  the one that owns the ped (the trainer always tasks its peds through its ped thread). The
  host got API 1.3 `ped_move` (worldsmith `7e93e79`), which applies the latest order per ped on
  the owning thread. `TASK_GO_STRAIGHT_TO_COORD` still did not move the ped (its two pointer
  arguments are unknown in this game); `TASK_GO_TO_COORD_ANY_MEANS` does.
- **Bots:** the new `person` script walks 25 to 45 m legs (or `BOT_ROUTE`), sometimes runs,
  stops, looks around, faces where it goes, and can emote (`BOT_EMOTE`).
- **Result** (`mpdebug`, one walker): 0 snaps, error under 1.3 m while walking, and the height
  follows the ground. Clip mp-run1.mp4 with mp-run1-zoom.png: the Jason puppet runs across the
  lot mid-stride with its shadow on the ground, and a second puppet strides in the distance.

### Round 5, close clips (22:13)

- New test camera, `mpcam <slot> [angle dist height]`: a scripted camera that follows a puppet,
  yaw eased so the shot doesn't jerk.
- **Clip a** (mp-clip-a2.mp4, sheet mp-clip-a2-sheet.png): a Jason puppet followed from 5 m
  over 24 s, on a 30 to 40 m route. It crosses a road facing its way, passes a food truck,
  walks across a lot, turns, stops into its idle and sets off again. At 10 fps
  (mp-clip-a2-feet.png) the walk cycle alternates and the feet stay planted against the road
  markings: no foot sliding, popping or facing errors seen.
- **Clip b** (mp-pass2-sheet.png, HUD composited): two line bots walking a 30 m line from
  opposite ends. Seen: name tags sat about a line too high and off to the side, because they
  were drawn at the target position instead of where the puppet really is. Fixed: tags use the
  puppet's own position, just above the head, and follow it.
- worldsmith `ddc82bf`: the flaky `chat_key_setting` test is fixed (the two tests that set the
  chat key run one at a time); 5 green runs in a row.

### Round 5 continued, damage, shared cars, drivers, paint (00:12 to 00:30)

Resumed after the usage limit cut the session: the test game (pid 29216) still answered
devcmds within 1 s, so the round went on with it. Host API 1.4 (`vehicle_paint`,
`set_vehicle_paint`, `ped_seat`) is installed.

- **Damage on the host's player:** a bot (`BOT_HIT=20`) hit the host's player every 5 s; the
  game player's health dropped (138 after a few hits).
- **Hits on a puppet:** `mphurt 1 30` damaged the bot's puppet in the game; the plugin saw the
  health drop, healed the puppet and sent the hit on, and the bot logged "hit by #0 for 30".
- **Shared car:** the bot's `/mpcar` request (`BOT_CAR=f1f7ff01f23fe089`) made the host spawn
  the car in its world (`shared cars 1`), streamed to everyone like any car.
- **Drivers and paint:** a joiner received 64 peds and 32 cars, 7 of them with their driver
  linked to a streamed ped and all 32 with a paint hash.
- **Death:** a dead player's puppet must lie down. Health 0 set from our thread did not take,
  for the same thread-ownership reason as tasks, so the puppet now plays the trainer's
  `play_dead` action (mp-death.png, left: lying on the ground) and gets up when the player
  respawns (mp-respawn2.png).
- **Not tested live yet:** seating a mirrored driver in a mirrored car, and repainting the
  mirrored car on a joiner. That needs the game as a joiner of a world with real traffic (the
  bot host now streams seated drivers and `BOT_PAINT` for it).
- **Outfits** (host API 1.5 `ped_outfit`, worldsmith `271bdc1`): the outfit hash rides in every
  player state, and a puppet is dressed whenever it changes. Live: the bot's outfit reached the
  game and was put on its puppet (`mpdebug`: `outfit ae2449ef worn ae2449ef`). But the player's
  own look reads as 0: `GET_EQUIPPED_OUTFIT_FOR_PED` on the player returns 0 (checked with
  `nat`), because the player's look is built from individual worn items, not one outfit. Syncing
  real players' clothes needs a host API that reads and puts on the worn item list (outfit.rs
  already has `worn`).
- **Body and face sliders:** not synced. The trainer keeps them per model (`body_sizes=<model>:...`)
  and its skeleton hook scales every ped of that model, so one player's sliders on their puppet
  would reshape every other ped of that model too. It needs a per-ped size table in the trainer
  first; the plugin side would be a small message carrying the slider code.
- Round 5 ended 00:47: game closed unsaved, settings restored from `.user-backup`, bots stopped.

### Rounds 6 and 7, second soak (00:26)

- **Round 6:** the game hosted 7 person bots with everything on (bots die for 5 s of every 30,
  hit the host for 1 every 5 s, one asks for a shared car). The game crashed about 10 s after
  the 7 puppets spawned: a breakpoint trap in the game (larp-image+0x3bf4) called from the core.
  All 7 were Jason, a story character the trainer caps at 5 near the player because "they are
  heavy", and the plugin spawn path skipped that cap; earlier soaks used other models and
  survived.

  Fix: at most 3 puppets use Jason's story model at once; the rest get the neutral person. The
  round guard now also restores the settings and stops the bots when the game exits on its
  own (crash). The crash's core frames are not symbolized (no symbolizer for the PDB here), so
  the cause is inferred from the timing and the trainer's own cap.
- **Round 7:** same load with the cap. The game was still up 40 s after all 7 joined; the 20
  minute soak is running (round7-soak.log).
- **Round 7 soak result** (00:31 to 00:52, 1,280 s): host plus 7 person bots with everything on.
  - No crash and no bot dropped; all 7 puppets live in every sample (63 of 63 over 9 samples).
  - perf: the script-thread frame cost 176 ms/s (192 us average, 918 calls/s); the worker
    tick 180 ms/s.
- **Tried and backed out:** steering people only 20 times a second. The script-thread cost
  stayed about the same (170 ms/s; much of that frame time is the host's own per-frame work),
  and snaps rose to 25 to 38 per puppet in 3 minutes (some from the bots' 5 s deaths). Not kept;
  the soak-tested code stays.
- **Night end** (01:00): game closed unsaved, settings restored from `.user-backup`, bots and
  guards stopped. Installed: core = worldsmith main `271bdc1` (API 1.5); `altify_mp.dll` from
  altify-mp `7204da4`, the build that passed the soak.

### Rounds 8 and 9: per-ped body sizes, looks, joiner traffic (01:07 to 01:30)

- **Per-ped body sizes** (worldsmith `815d4fe`, crash fixed in `476bac6`):
  - bodyscale now has 6 size slots after you and the partner, keyed by the ped itself, so a
    puppet carries its player's body and face sliders without reshaping other peds of its model;
  - the early-out for unscaled peds is unchanged.
- **Plugin API 1.6:** `player_look` (your size code and worn kits) and `ped_look` (sizes, then
  undress and put on the kits).
- **Looks over the network:** each player's look is sent when it changes, and to everyone who
  joins later.
- **Live:**
  - the game's own look reached a bot (sizes plus 2 kits, 87 bytes);
  - a bot claiming arms, forearms and hands at 7.5x and head, neck and feet at 2x got exactly
    that on its puppet only (mp-look-arms2.png: big head, thick forearms, huge hands). The diag
    line showed slot 0 with the hook hitting it (795, then 989 hits) and factors
    [1.5, 7.5, 7.5, 2.0].
- **Crash found and fixed** (round 8): a hot swap aborted the game. The per-body sex table in
  bodyscale was still sized 2, so the hook went out of bounds on plugin slot 2. That poisoned
  the hook's lock, and the unload then aborted on the poisoned lock ("non-unwinding panic"). Both
  fixed; the fixed core was installed before the next launch.
- **Joiner-side drivers and paint:** the game joined a bot host streaming 4 peds and 2 cars
  whose drivers are peds 0 and 1, with paint `feca9f48`. On the game: 4 of 4 peds and 2 of 2
  cars live, both drivers seated in their cars, both cars painted `feca9f48`. The overhead shots
  (mp-traffic-top.png) cannot tell mirrored cars from local traffic, so the counts are the proof.
- **Name tags no longer overlap:** tags that would cover each other stack a line apart (unit
  tested).
- **Riding a shared car together:** a player reports the streamed car they sit in (its stream id
  and seat), and everyone seats that player's puppet in their own copy of the car (the host in
  the real shared car, joiners in their mirror) instead of making a separate car puppet. Getting
  out remakes the puppet on foot. Live: the game hosted and spawned a shared car (`mpcar`); a bot
  rode it in seat 0; the game seated the bot's puppet there (`ride Some((1, 0))`, mp-ride.png:
  the puppet sitting at the car's seat, a dark foggy night).
- **The round 6 crash (7 Jason puppets), confirming the cause:** not confirmed. With a new
  `story_puppets` setting raising the cap to 7, the same game took 7 live Jason puppets for
  150 s without a crash. A second run with round 6's exact load (deaths, hits, a shared car
  request) also ran 150 s without one. Differences from round 6: those puppets spawned about
  30 s after a fresh world load. The cap of 3 stays as a precaution (the trainer itself caps
  story characters at 5 because they are heavy), but the crash cause is still unknown; the core
  frames in that crash could not be symbolized here (no PDB tool, and that build was since
  replaced).

### Round 10, third soak (01:34 to 01:55)

- **Load:** host plus 7 person bots with everything on, in a fresh launch:
  - each bot sends a size look;
  - each bot dies for 5 s of every 30 and hits the host for 1 every 5 s;
  - the game spawned a shared car, and every bot rides it. The bots of one swarm share their
    ride choice, so all 7 claim seat 0 of the same car, a harder seating test than intended.
- **Result** (1,280 s): no crash, no bot dropped, all 7 puppets present in every sample (63 of
  63), seated in the shared car the whole time (`ride Some((1, 0))` in every sample).
- **perf:** the script-thread frame cost 42 ms/s (46 us average, 911 calls/s; seated puppets need
  no steering); the worker tick 189 ms/s.
- **Night end** (01:56): game closed unsaved, settings restored from `.user-backup`, bots and
  guards stopped. Installed: core = worldsmith main `476bac6` (API 1.6); `altify_mp.dll` from
  altify-mp `fb96f87`, the build that passed this soak.

### Round 11: real models, emotes, weapons, seats, party commands (02:00)

Host API 1.7 (worldsmith `df03218`): `ped_weapon`, and `ped_action` also takes dance variants
(`twerk:3`) and the names `/e` matches.

- **Real models:** with no skin chosen, each player sends the model they really play. The game
  host played Lucia, and the bot saw "Player joined (6b13b6b43f959856)", Lucia's key, not
  "jason". Jason and Lucia keys count toward the story cap.
- **Lucia's look:** the bot received the host's look (sizes plus 2 kits). Seeing it on a Lucia
  puppet in the game was not possible here: this game runs the trainer's partner swap, which
  maps Lucia's key to the partner model.
- **Emotes:** `chat e wave` in the game reached the bot as action "wave". The plugin watches
  `/e` lines and lets the trainer still play them locally.
- **Weapons:** after `/giveweapon` the bot saw the host's weapon `a856495a`. A bot reporting
  that weapon got its puppet `ped_weapon` orders (the guards' weapon collections, then that
  weapon). Unconfirmed in screenshots: a close shot shows the puppet's hand raised but no clear
  weapon. No aiming or shooting pose: the game's named natives have no aim or shoot task (only
  `TASK_COMBAT_PED`, which needs a target ped).
- **Seats:** bots of a swarm now each take their own seat (bot 1 seat 0, bot 2 seat 1, ...).
  Seat changes are warps (SET_PED_INTO_VEHICLE), with no enter or exit animation.
- **Party commands:**
  - `/host` while hosting and `/join` while hosting both reply "you are hosting a world:
    /leave first, then /host again" (or `/join again`);
  - `/kick <name>` (host) and `/name <name>` (saved), unit tested;
  - the cap refused 2 bots while 2 killed bots still held their slots for the 8 s silence limit,
    then let them in.
- **Host leaving:** the party ends, and joiners get "the host closed the world" or "the host
  left". No host migration; documented in the README.
- The README is now a full player guide (install, host, join, commands, what is and is not
  shared, troubleshooting, security, verifying the build).

### Soak 4 (02:06 to 02:29)

- **Load:** host plus 7 person bots that walk, hold weapon `a856495a`, play `twerk:2` at stops,
  send a size look, die for 5 s of every 30 and hit the host lightly.
- **Result** (1,302 s): no crash, all 7 puppets present in every sample (63 of 63). The only
  closes were 2 "party full" refusals at the start, while two killed bots still held their slots
  (expected).
- **perf:** the script-thread frame cost 185 ms/s (156 us average, 1,184 calls/s), with 7 walking
  puppets as in soak 2; the worker tick 195 ms/s.
- **Round end** (02:30): game closed unsaved, settings restored, bots and guards stopped.
  Installed: core = worldsmith main `df03218` (API 1.7); plugin built from altify-mp `1fed1ce`
  (later commits change only the bot, the README and the log).

### Round 12: weapons in hand, aiming, emotes, car doors (02:41 to 03:24)

Host API 1.8 (worldsmith `94fc7aa`): `ped_aim` and `ped_leave`, and the devcmd probes `pnat <hash>
[args]` (a native on every plugin ped, on the ped thread) and `plugaim`. Bot options for these
tests: `--script stand` with `BOT_EMOTES=a,b,c` (and `BOT_EMOTE_EVERY`), `BOT_AIM=dx,dy,dz`,
`BOT_FIRE=1`, `BOT_RIDE_CYCLE=N`. One launch; the core and the plugin were hot swapped in between.
Note for hot swaps: the loader looks at the core copy's time, so after copying the same core
again, set its LastWriteTime to now.

- **Why puppets did not show a weapon:** the weapon was given, but drawing it
  (SET_CURRENT_PED_WEAPON) ran on the main script thread. The game ignores that for a ped the ped
  thread owns, the same rule as for tasks. With `pnat` on the ped thread the weapon came out at
  once. Now the ped gets the guards' loadout the first time (the game's loadout task, as for
  bodyguards), then the weapon itself if it lacks it, then it is drawn on the ped thread, retried
  until the ped is armed. Log: `5dd5e66d had, in hand 5595784f armed true after 2 tries`.
  Unarmed puppets get no loadout (it drew a rifle).
  Shots: r12-weapon-rifle-hud.png (rifle in both hands), r12-weapon-b-zoom.png (the earlier
  `a856495a`, a bat-like weapon, in the right hand).
- **Aiming works.** There is no TASK_AIM_GUN_AT_COORD or TASK_SHOOT_AT_COORD in rvamap.tsv, by
  name or by their GTA V or RDR hashes. TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD (13 cells) does
  aim: walking, the ped raises its weapon at the point (r12-aim-b-hud.png, IS_PED_AIMING 1).
  Standing, a target on the spot drops the aim at once; pace 0 toward a point 4 m along the aim
  keeps the ped in place, weapon up. The aim point and a firing flag now ride in every player
  state (`aim`, `aim_at`: where the camera looks, 40 m out; protocol version 2). A bot with
  `BOT_AIM` showed its puppet aiming through the whole sync path (r12-aim-sync2-hud.png).
- **Firing: not achieved.** The aim task's fire flag, `_SHOOT_TRIGGER_AT_COORDS`,
  `TASK_COMBAT_PED_AT_COORDS`, a full auto firing pattern and an infinite clip: IS_PED_SHOOTING
  stayed 0 in every sample. `_SET_PED_FORCE_AIM` and `_SET_GAME_AIM_TARGET_FOR_PED` did not aim
  either. Not tried: combat against a hidden target ped (it would fire real bullets in every
  viewer's world, on top of the shared hits). The flag is sent, so firing can follow if a native
  turns up.
- **Emotes:** none played on puppets before. The actions ran their tasks on the main script
  thread (ignored, as above), and `twerk:5` never even arrived: the protocol and the sender only
  allowed letters, digits and `_` in action names, so every variant (`twerk:2` in soak 4 too) was
  dropped. Both fixed: actions on plugin peds run routed to the ped thread, and names may carry
  `:variant`. Scenario actions still do not start on puppets, so for them `/e dance` plays the
  `dance_sexy_techno` clip and `/e wave` (a bone pose on the player) the `cheer_gesture` clip.
  Clip videos\mp-r12-emotes.mp4, sheet mp-r12-emotes-sheet.png: the dance with arms over the
  head, then `twerk:5` (Standing A, base), then the wave gesture, each logged as played.
- **Car doors:** seating a puppet within 12 m of the car now uses TASK_ENTER_VEHICLE, and getting
  out TASK_LEAVE_ANY_VEHICLE (the puppet is no longer remade on foot). Sampled every 0.5 s on a
  bot that rides 15 s and stands 15 s: the enter task ran about 3.7 s before the puppet was in
  (a warp is instant), then it got out and was steered again. Clip videos\mp-r12-seats3.mp4,
  sheet mp-r12-seats3-sheet.png: the puppet walks round a parked pickup to the car behind it,
  sits, climbs out and walks back. The door itself is hidden behind the pickup in that clip.
- Tests: worldsmith core 353 passed; altify-mp 30 unit tests and the loopback pass.
- Round end (03:24): game closed unsaved (nosave on), settings restored from `.user-backup` by
  the guard and checked by hash, no bots or guards left. Installed: core = worldsmith `94fc7aa`,
  `altify_mp.dll` from this commit. Backups: mods-custom\worldsmith_core.dll.bak-df03218 and
  F:\gta6-work\altify_mp.dll.bak-1fed1ce.

## 2026-12-09, round 13: hardening

Core: worldsmith `41258c9` on top of `94fc7aa` (plugin API 1.9: `ped_shoot`; a deleted plugin ped
leaves no order behind). Protocol version 3. One launch (10:22), the core and the plugin hot
swapped in between. Tools: `F:\gta6-work\tools\mp-launch.sh`, `mp-end.sh`, `mp-swap.sh`, `dc.sh`
(a devcmd and what the log says after), `mpcargo.sh` (cargo, pinned, output on
`F:\gta6-work\cargo-target-mp`).

### Audit: what was wrong, and what was done

- **Movement shared one ordered stream with everything else.** A lost packet held back every
  newer position until the retransmit came (about a round trip plus 100 ms). Player states and
  the mirrored world now travel as QUIC datagrams; chat, joins, looks and hits stay on the
  stream. The two lanes have their own counters (protocol 3), so a late datagram is dropped and
  never blocks a chat line. Entity frames are cut to 24 people or 20 cars so each fits one
  datagram.
- **Puppets were timed by arrival.** Jitter, the host's 50 ms batching and repeated states (the
  host sends the newest state it has in every batch, so the same one often came twice) all
  shook the track. Every state now carries the sender's clock; receivers play back on that
  clock, behind by two sample intervals plus the jitter seen (100 to 600 ms), between samples
  along a curve through positions and velocities. Repeats are dropped.
- **Vehicles were put on the track's spot every frame**, so every correction was a jump. A
  smoothing step now carries the shown pose along the velocity and blends only the remaining
  error (150 ms); it snaps past 15 m only.
- **Unbounded queues:** each joiner's send queue and each connection's read queue had no limit.
  Now: 1,024 reliable frames per joiner (a joiner that stops reading is dropped), 256 frames read
  ahead (then QUIC's flow control slows the sender), 300 frames a second per joiner into the
  session, 32 connections waiting to say hello, 8 car requests waiting, a car request every 5 s
  per player.
- **Version mismatch** was "refused a frame: version" in the log and a 30 s wait for "no host
  answered". Now the joiner closes at once with "version mismatch: the host runs protocol X, you
  run Y" and who must update; the host is told once in chat.
- **A kicked player could join again** on the same connection (the kick only dropped it from the
  roster). The slot now stays refused and the connection is closed 400 ms after the reason went.
- **A player dropped for silence stayed a ghost:** it kept seeing everyone and nobody saw it. It
  is now told ("timed out") and rejoins by itself.
- **Host drop:** a joiner whose host vanished had to type `/join` again. It now tries 4 times, 6 s
  apart, and says so; `/leave` stops it.
- **Stale handles:** a puppet the game removed was still placed, tasked and read forever. The
  tick now checks that each puppet exists (players every tick, mirrors every 250 ms); a lost one
  is forgotten here and in the trainer and made again. In the trainer, deleting a plugin ped
  now also drops its waiting orders and its "armed" and "aiming" notes (the game reuses handles,
  and the next ped with that handle came out armed).
- **Killing blow sent many times:** a dead puppet reported the full hit on every tick until the
  worker replaced it (up to 15 a second). Once per puppet now.
- **A remade puppet kept old notes:** seat, health base and aim were not cleared, so a respawned
  rider was never seated again. All cleared on spawn; a rider is seated again when our copy of
  its car is made anew.
- **Leaving:** the joiner's own clock and weather are saved when the host's are first put on and
  given back on leaving (before, only the weather freeze was lifted). The car we sit in is not
  deleted under us when its world ends; it goes once we are out. The test camera is let go.
  Unloading gives the weather, the clock and the camera back too.
- **Density natives are this-frame natives** but ran behind the 9 ms tick throttle, so a game
  faster than about 110 frames a second would have skipped frames. They now run on every script
  frame.
- **Chat lines were said while the shared state was locked** (the script thread waits on that
  lock every frame). They are collected and said after.
- **No panic on network input:** the two `expect`s on peer lookups are gone; the parser has
  random and mutation tests (20,000 noise frames, 2,000 mutations of every message), and the
  session takes 5,000 junk frames.
- **Tests and bots opened sockets on every interface**, which made Windows Firewall ask about
  each newly built test program. `NetConfig::local_only()` (the tests, and bots with `--local`)
  now binds 127.0.0.1 only: iroh, the LAN responder and the LAN probe.

### Offline results

- `cargo test`: 45 unit tests, 5 loopback tests (all on 127.0.0.1). Core: 354 pass.
- Smoothness, simulated (a car at 25 to 31 m/s on a winding road, 60 s, 10 seeds, a watcher at
  100 frames a second; "lurch" is the worst difference between a frame's step and the car's real
  step):

  | rate | one-way lag | jitter | loss | lurch, track alone | lurch, smoothed | snaps |
  |---|---|---|---|---|---|---|
  | 20/s | 20 ms | 0 | 0 % | 2.0 cm | 0.1 cm | 0 |
  | 20/s | 50 ms | 20 ms | 2 % | 32.0 cm | 2.9 cm | 0 |
  | 20/s | 100 ms | 40 ms | 3 % | 31.7 cm | 3.1 cm | 0 |
  | 20/s | 150 ms | 60 ms | 5 % | 31.5 cm | 3.2 cm | 0 |
  | 20/s | 150 ms | 100 ms | 10 % | 34.6 cm | 4.4 cm | 0 |
  | 10/s (mirrors) | 100 ms | 40 ms | 5 % | 31.3 cm | 3.3 cm | 0 |

  A frame's own step at that speed is 25 to 31 cm, so the track alone stalls or doubles a frame
  now and then; smoothed, the worst is about a tenth of a step.
- Loopback with a simulated bad link (100 ms each way, 30 ms jitter, 5 % loss): the join works,
  over 80 % of states arrive and never out of order, the lost ones are simply missing, and every
  chat line arrives in order.
- Bot host plus 8 bots on a bad link (120 ms, 40 ms jitter, 4 % loss): 7 in, the 8th told the
  party is full, about 2,100 states each in 25 s.

### Live (the game hosting unless said; bots on a simulated bad link where noted)

- **Chat feedback**, read from the trainer log (every `[MP]` chat line is now also logged as
  `chat: ...`): `/players` and `/say` out of a world say so; `/host` and `/join` while hosting say
  to `/leave` first; `/leave` says "closed your world (1 player sent home)"; joining says
  "looking for the host...", "connecting (LAN / VPN)", "joined BotHost's world (2 players). Y to
  chat, /players for the list, /leave to go"; no host: "could not join: no host with that pass on
  this network (LAN / VPN only mode ...)"; "Shooter joined (2 in the world)".
- **A walker on a bad link** (100 ms each way, 40 ms jitter, 4 % loss, 2 minutes): 0 snaps, the
  puppet's delay settled at 160 to 170 ms. Clip videos\mp-r13-walk-lag.mp4, sheet
  mp-r13-walk-lag-sheet.png (mid-stride in every frame, the camera following).
- **A driver on the same bad link** (a winding 25 m/s loop): 0 snaps; the worst lurch of the car
  puppet in a 20 s window was 10.8 cm, then 6.2 cm (a frame's own step is about 25 cm). Clip
  videos\mp-r13-drive-lag.mp4. The bot's road is a circle through buildings, so the clip shows
  only that the camera stays on the car.
- **Shooting works.** `_TASK_FORCE_SHOOT_AT_COORD_WHILE_AIMING` (0xF3B516B4BECDC0B1: ped, point,
  ms, firing pattern, 1), found in the native table and not among the five tried in round 12,
  makes an aiming ped fire one real shot per call: IS_PED_SHOOTING is true for a tick and
  IS_BULLET_IN_AREA sees the bullet. Host API 1.9 `ped_shoot` runs it on the ped thread; before a
  ped's first shot its damage is set to nothing (SET_PED_TO_PLAYER_WEAPON_DAMAGE_MODIFIER and
  _SET_AI_PED_DAMAGE_MODIFIER at 0) and its clip made endless. Players count their shots in every
  state (a held trigger counts on every 110 ms), and the puppet fires as many. Seen:
  mp-r13-shoot2-zoom.png, first row, sixth frame: the orange flash at the rifle's muzzle, and
  the rifle kicking between frames. `/mpdebug` counts per puppet the shots ordered, the ticks the
  game said it was shooting, and the ticks a bullet was near it.
  Tried first and dropped: SHOOT_SINGLE_BULLET_BETWEEN_COORDS from the puppet's chest. It makes
  bullets (IS_BULLET_IN_AREA) but no flash, no recoil and no sound from the gun.
- **Open on shooting:** about a third to a half of the ordered shots show as shooting ticks on
  Jason puppets and almost none on the neutral person (the puppets past the story cap), in the
  same test. Not found why yet: the weapon is in hand on both (`armed true`).
- **Aiming on the move.** The game's aiming walk pauses at every new order and walks slower than
  a player: with the aim kept up, walking puppets fell 4 m behind again and again and were put on
  the spot (about 15 snaps a minute per puppet in the first soak). Now a puppet whose player
  moves raises its weapon only to fire, drops it when more than 2.5 m behind until it has caught
  up, gets a sprint when over 3 m behind, and keeps a run's room (what the player covers in
  1.5 s, at most 12 m) for 3 s after the run. In the trainer, an aim change no longer makes a
  walking ped stand. `snap_log=1` in the settings logs every snap with its numbers.
- **The game as a joiner** of a bot host: 4 of 4 people and 2 of 2 cars live, both drivers
  seated, both cars painted, the clock from the host (12:32 against our own 09:00).
  - The host process killed: "lost the host (the host went quiet): trying to rejoin, /leave to
    stop", "rejoining (1 of 4)...", and when a host with the same pass was back, "joined
    BotHost's world".
  - The host closing its world: "disconnected: the host closed the world"; our clock was back at
    09:00 and the weather hash as before the join; no puppet left (`to delete 0`).
- **Hot swaps:** the plugin, and the core with it, were swapped about 15 times while hosting with
  bots in. Every unload was clean and hosting again worked each time.
- **Found on the way:** a bot killed without a goodbye kept its place at the link level until
  QUIC's own timeout, so a swarm restarted 11 s later was told "the party is full". A player
  dropped for silence is now told and its connection closed (loopback test
  `a_crashed_joiner_frees_its_place`).
- **The host died during the first soak:** 7 bots each hitting the host for 1 every 5 s killed
  it; the game respawned it by the water, 500 m away, where puppets waded and fell behind. The
  second soak ran without the hits, on the flat lot.

### Soaks

- **Soak 5** (11:03 to 11:33, 30 minutes, plugin `bc2a0df` minus the aim fixes): the game hosting
  7 person bots on a bad link (60 ms each way, 30 ms jitter, 3 % loss) that walk, run, hold a
  rifle, aim, fire 1.5 s of every 4 s, die 5 s of every 30 s, hit the host and emote.
  - No crash, no bot dropped, 7 of 7 puppets live in all 16 samples, `lost 0`, `to delete 0`.
  - Handles 2,097 at the start, 2,111 at the end; threads 182 to 179. Private memory 22.4 GB at
    the start, 23.3 to 24.2 GB from minute 8 on with no trend in the second half (23.9 GB at the
    end). Log: F:\gta6-work\round13-soak.log.
  - About 4,030 shots ordered per puppet. But about 450 snaps per puppet: the aiming walk
    (above). That is what the fixes after it are for.
- **Soak 6** (12:24, the final build `8490370` with core `823963a`, the same load without the
  hits on the host): cut short at 12 minutes by the session's usage limit, so **the 30 minute
  soak of the final build is still to do**. Until then: no crash, 7 of 7 puppets live, handles
  2,134 to 2,143, private memory 24.9 to 25.2 GB flat. Snaps: 6 to 24 per puppet in 10 minutes
  (about 2 a minute, against 15 before), all from armed puppets that fire while walking or start
  a run from a standstill. Plain walkers and drivers on a bad link: 0 snaps. Log:
  F:\gta6-work\round13b-soak.log.

### Still open

- The 30 minute soak of the final build.
- Armed puppets that fire on the move still fall behind now and then (about 2 snaps a minute
  per puppet under the bot load, whose bots go from 0 to 4.5 m/s in one step).
- Part of the ordered shots do not show as fired, mostly on the neutral person model.
- Scenario emotes on puppets, `twerk:5` (its clip is a base pose by its data: "Standing A,
  base"; the moving variants are the scenarios 1 to 4 and the idle clips from 15 on): not
  reached. To try: `_REQUEST_SCENARIO_TYPE_FOR_PED` (0x1E5C6769E414BD3C) before the start,
  TASK_START_SCENARIO_AT_POSITION, and a female model (the twerk scenarios have only female
  clips).
- The crash with 7 story puppets: not reproduced or explained (no record of it in crashes.log).
  The cap of 3 stays.
- Clothes across models: not worked on.
- Not seen live: version mismatch, a full party and a kick (unit and loopback tests only).

Round end (12:36): game closed unsaved (nosave on), settings.ini and options.ini restored from
`.user-backup` and compared, the test settings file of the plugin removed (shipped defaults), no
bots, guards or samplers left. Installed: core = worldsmith `823963a` (API 1.9), `altify_mp.dll`
from `8490370`. Backups: mods-custom\worldsmith_core.dll.bak-94fc7aa and
F:\gta6-work\altify_mp.dll.bak-fb6230c.

## 2026-12-09, round 14: soak of the final build and the cases not seen live

Core: worldsmith `a972625` (merge of the fixes, API 1.9), later `f7085b0`. Plugin `8490370` for the soak. One launch
(15:12 to 16:56). Bots from `F:\gta6-work\altify-mp-bot.exe`, `--local`. Shots in F:\gta6-work\shots.

### Soak 7 (16:09 to 16:39, 30 minutes, plugin `8490370`)

The game hosting 7 person bots on a bad link (60 ms each way, 30 ms jitter, 3 % loss) that walk, run, hold a rifle, aim,
fire 1.5 s of every 4 s and die 5 s of every 30 s. Log: F:\gta6-work\round14-soak.log, bots round14-swarm.log.

- No crash, no bot dropped, 7 of 7 puppets live in all 16 samples, `lost 0`, `to delete 0`, `last err 0`.
- Handles 2,129 at the start, 2,125 at the end (2,123 to 2,129). Threads 180 to 183. Private memory 25.1 GB at the start,
  25.1 to 25.5 GB through the run, 25.3 GB at the end, no trend.
- About 2,600 shots ordered per puppet. Shooting ticks: 176 to 226 on the three Jason puppets, 0 on the four neutral
  people (as in round 13, still open).
- Snaps: 295 to 573 per puppet. Not comparable with round 13: the spot (-7333, 1791, beside the railway) is a slope, and
  most snap lines carry a height difference of 1.5 to 4.5 m (`dz -4.0`): the bots walk a flat plane at the host's height
  and the puppets stand on the ground. The flat lot of round 13 was not found again. The rest are the known ones of armed
  puppets firing on the move (`4.x m behind, dz 0.1`).

### Seen live now

- **A full party:** 8 bots dial, 7 get in (`Full4 joined (8 in the world)`), the 8th is told `closed: the party is full
  (8 players)` 0.07 s after dialing.
- **Kick:** `kick Full2`: the host's chat says `Full2 was removed from the party`, `Full2 left`, `/players` goes from 8 to
  7; the bot gets `closed: the host refused: kicked by the host`.
- **Version mismatch** (a bot built with protocol 4, kept aside as round14\altify-mp-bot-v4.exe): the joiner is told at
  once (0.2 s): `closed: version mismatch: the host runs protocol 3, you run 4 (the host needs to update Altify MP)`.
  **Found:** the host was told nothing. The joiner gave up on the host's first frame before it had sent anything of its
  own, so the host never saw the other version. Fixed (`48ee856`): the joiner sends its hello once before it closes. With
  that the host's chat says `a player with another Altify MP version tried to join (protocol 4, yours is 3): update your
  Altify MP to play with them`, once per try of the joiner (the bot tries 4 times).
- **Puppets firing:** a standing bot that aims and fires, camera behind it (r14-62-shoot-17.png): the puppet stands in the
  aiming stance with the rifle up, and there is a small orange spark at the rifle. A walking soak bot raises the rifle to
  aim and lowers it to walk (r14-61-burst-sheet.png, first and last row). No clear muzzle flash was caught in these
  frames; the counters are the evidence for shots (`shooting` above).

Round end (16:56): game closed unsaved (nosave blocked 6 saves in the last core session alone), settings.ini and options.ini equal to
their `.user-backup` copies, the test settings file of the plugin removed, no bots, guards or samplers left. Installed:
core = worldsmith `f7085b0`, `altify_mp.dll` from `48ee856` (hosting checked with 2 bots after the install). Backups:
mods-custom\worldsmith_core.dll.bak-823963a and F:\gta6-work\altify_mp.dll.bak-8490370.

## 2026-12-09, offline work after round 14 (no game run)

Branches `mp2` (plugin) and `corefix2` (worldsmith core), not merged, not installed. Tests: plugin 53 unit and 6
loopback (127.0.0.1 only); core 411.

### Where puppet shots were lost (read from the code)

1. **A shot the trainer did not take was counted off anyway.** `ped_shoot` answers 0 when 4 shots already wait for
   that ped; the plugin had lowered `shots_due` before asking. Fixed: the shot stays owed and is asked for again
   (`refused` in `/mpdebug`). Confidence that this lost shots: high (code), how many: needs the counters live.
2. **The aiming task was given again right under the shots.** A standing puppet's aim was sent again when the firing
   flag changed (so at the start and the end of every burst), when the point moved 1 m (at 40 m that is 1.4 degrees),
   and every 700 ms. In the trainer every aim order and every move order of an aiming ped gives
   TASK_GO_TO_COORD_WHILE_AIMING_AT_COORD anew, and the shot command of the same batch ran in the same script frame
   right after it. Round 12 and 13 found that a new aiming order pauses the task and that only an aiming ped fires.
   Fixed on both sides: the plugin leaves the aim alone while shots are owed (again only past 6 m or 3 s, never for
   the flag alone) and waits 250 ms after every aim order, not only the first; the trainer (core `c065b3b`) holds a
   ped's shots until its aiming task has run 250 ms, one per batch, and drops a shot after 1.5 s without an aiming
   task. Confidence that this is the main loss: medium to high; it fits "a third to a half" on a standing shooter.
3. **Shots at a run were never ordered** (rule 0 lowers the weapon above 2.6 m/s and forgets the shots). By design
   then; `armed_rule=1` below changes it.
4. Not a loss: the counter in the state survives lost datagrams (the difference is taken, it wraps), tested.
5. **Not explained by the code:** the neutral person at 0 shooting ticks, and round 14's 176 to 226 ticks for about
   2,600 orders. Guesses to check live: the game's own rate of fire (two orders inside one weapon cycle make one
   shot; `shot_gap_ms` tests it), the 3000 ms window of the shot command swallowing the orders that follow, and the
   neutral model not really aiming (IS_PED_AIMING on the puppet was never sampled).

### Armed puppets on the move: `armed_rule=1` (off by default, untested live)

The weapon no longer decides how a puppet travels. Standing: up whenever the player aims. Moving: up only for a
burst (the player fires or shots are owed), at any speed; down as the burst ends. A puppet 3.5 m behind lowers the
weapon until within 0.8 m. After aiming it has 8 m of room for 4 s before it is put on the spot, and it closes a gap
at its player's speed plus gap / 1.2 s (`chase`), instead of the step to a sprint at 3 m. Owed shots wait 0.8 s for
the weapon. A standing puppet sent the last bit to its spot is turned once it is there.

### Scenario emotes on puppets: static look at the start command (partial)

TASK_START_SCENARIO_IN_PLACE_HASH (handler rva 0x44C85F0) only unpacks its cells and calls rva 0x5E528C0. That
function, as far as it was read:
- looks the scenario hash up (rva 0x4A56A0); an unknown hash returns without a word (confidence high);
- returns silently too when the type's index falls in a second range of the type table (count at +0xC, a second
  count at +0x9C of the table at rva 0xAB83D78): a class of scenario types this command refuses (confidence medium;
  which class was not read, vehicle or group scenarios by the usual layout);
- builds the scenario task, then resolves the ped handle. No test of "is the player", ped type or population type
  was seen in this function (confidence medium: the callees were not read);
- with the ped found it reads a thread or script id at ped + 0x9C and asks rva 0x4E238F0 about it; on yes the task
  goes through an object at +0x650 of what that id resolves to, otherwise it is given to the ped directly
  (rva 0x1A5F680, priority 0xB6). This is the same owner rule seen with tasks and weapons: who owns the ped decides
  the path. Confidence medium.
Reading: the likeliest causes on puppets are the type refusal (the twerk variants may be of the refused class, or
need their type streamed in first) and the conditions inside the scenario task itself (model or sex clip sets),
not a player only check. Not read: the task constructor (rva 0xA737D0) and the scenario type's condition data.

### The crash with 7 story puppets: not analysed

No time was left for the per-model data of the story characters. One finding from the trainer's code that touches
it: body size slots for plugin peds were 6 while a full party has 7 puppets (now 8, core `b583d08`), and a ped going
back to 1x undid the other peds' recorded pose writes from its own skeleton update (core `2588660`). Neither is
proven to be the crash. The cap of 3 stays.

### Live test plan (devcmd lines; settings in altify_mp.settings.txt before hosting)

1. Shots, standing: bot `--script stand` with `BOT_AIM=10,0,0 BOT_FIRE=1`, 60 s, then `chat /mpdebug` and
   `plugaim`. Expect `shots` near the bot's 135, `refused` small, `forgot` 0, and in `plugaim` "told to the game"
   equal to "taken" minus "dropped". Compare `shooting` with round 14.
2. The same with `shot_gap_ms=150` and `shot_gap_ms=300`: if `shooting` per order rises, the weapon's own rate
   merges orders.
3. `pnat 4A3021953243129D` (IS_PED_AIMING) while a Jason puppet and a neutral puppet stand aiming: does the neutral
   one aim at all.
4. `armed_rule=1`, `snap_log=1`, the soak load on the flat lot, 10 minutes: snaps per puppet against about 2 a
   minute, and `forgot` against rule 0.
5. Scenario: `pnat 1E5C6769E414BD3C h<scenario name> ...` then `pnat EDD6EAB0ADB4ABC9 h<scenario name> i0 i1 i0 f-1 i0`
   on a female puppet, once with a scenario the player can start by `/e` and once with a twerk variant.

## 2026-12-09, round 16: the offline branches live (20:13 to about 23:40)

Core: worldsmith main (merge of `corefix2`) plus the round's event commits, hot swapped about 20 times. Plugin: main
`f355ac2` (merge of `mp2`), no code change this round. One launch. Bots from `F:\gta6-work\altify-mp-bot.exe`, `--local`.
Logs and scripts: F:\gta6-work\round16 (mp.sh, mp5.sh, mps.sh, mp-*.txt, bot-*.log).

**No pictures this round.** From this round on the test game's window is kept minimized (owner's rule; tools\min-watch.ps1,
SW_SHOWMINNOACTIVE, started by mp-launch.sh). A minimized window has no client area, so shot.ps1, burst.ps1 and shot-hud.ps1
capture nothing. Everything below is from the counters and the log; the muzzle flash picture asked for was not taken.
The game starts minimized too: `press a 200` gets it past the title screen and `press b 200` out of the resume prompt.

Settings are read when the plugin loads: write `plugins\altify_mp.settings.txt`, then reload (mp.sh does it by touching the
core copy). The first run of the round had `snap_log=1` in the file and no snap lines for that reason.

### The spot matters more than the rule

- The airport point of the landmark list (-1856, -986) has no floor where the bot stands: a standing puppet fell 4 m and
  was put back every second (`snap: 0.0 m behind, dz -4.2`), 64 snaps a minute, and it never fired (`shooting 0`). The
  put-back gives the aiming task again each time.
- The car dealership lot (-580, 1468, 2.8) is flat where the host stands: a standing puppet had 0 snaps in every run. The
  person bots' 25 to 45 m legs leave the flat part (cars, a kerb, a 4 m drop somewhere), so the soaks below still carry
  height snaps (`dz` over 1.5 m: 182 of 481 lines with rule 1, 195 of 757 with rule 0). A truly flat lot is still not found.

### Shots, standing (plan steps 1 and 2)

One bot, `--script stand`, `BOT_AIM=10,0,0 BOT_FIRE=1 BOT_WEAPON=5dd5e66d`, 62 s, puppet in Jason's model:

| shot_gap_ms | ordered | refused | forgot | told to the game | dropped | shooting ticks | bullet ticks |
|---|---|---|---|---|---|---|---|
| default | 139 | 0 | 0 | 139 | 0 | 72 | 145 |
| 150 | 134 | 0 | 0 | 134 | 0 | 70 | 140 |
| 300 | 134 | 0 | 0 | 134 | 0 | 73 | 143 |

Every shot the bot counted was ordered, taken and told to the game, none forgotten. About half the orders show as a
shooting tick and every order has a bullet tick (round 14: 176 to 226 shooting ticks for about 2,600 orders). The gap
between shots changes nothing, so the weapon's own rate was not what merged orders; the fix was leaving the aim alone
under the shots. `waited for the aim` was 5 to 8 per run.

### The neutral person still does not fire (plan step 3)

Five standing shooters at once (mp5.sh): puppets 1 to 3 are Jason, 4 and 5 the neutral person (the cap of 3 story models).
Ordered 90 to 96 each, `forgot 0`, all told to the game. Shooting ticks 41, 44, 36 on the Jasons, 0 and 0 on the neutral
ones. Sampled on all five with `pnat` while they stood aiming: IS_PED_AIMING 1, IS_PED_WEAPON_READY_TO_SHOOT 1, IS_PED_ARMED
(7 and 4) 1, not reloading, selected weapon `5dd5e66d` on every one. So the neutral person holds the weapon and aims like
the others, and the forced shot does nothing on it. Same in both soaks (0 shooting ticks on puppets 4 to 7). Cause not found;
the spawn setup in the trainer is the same for both models, so it is something in the model's own data. Open.

Tried on the neutral puppets while they stood aiming, with `pnat` on all five, shooting ticks read before and 8 and 16 s
after: SET_PED_SHOOT_RATE 1000, SET_PED_ACCURACY 100, SET_PED_FIRING_PATTERN full auto, SET_PED_COMBAT_ABILITY 2,
SET_PED_COMBAT_ATTRIBUTES 5 and 46, and (second run) the Jason puppets' relationship group `a448ef1c` in place of the
neutral model's `ad7b8c13`. The Jasons went on firing (29 to 83 ticks), the neutral two stayed at 0. Accuracy reads 35 on
all five.

### `armed_rule=1` against the old rule (plan step 4)

The soak load (7 person bots, 60 ms each way, 30 ms jitter, 3 % loss, rifle, aim, fire 1.5 s of every 4 s, dead 5 s of every
30 s), `snap_log=1`, host on the dealership lot, 10 minutes each, the same spot and load. Per puppet at 480 s:

| | snaps (7 puppets) | sum | shots ordered | forgot | shooting ticks (Jasons) |
|---|---|---|---|---|---|
| `armed_rule=1` | 37, 24, 73, 76, 71, 89, 28 | 398 | 6,219 | 1,140 (18 %) | 51, 64, 52 |
| rule 0 | 64, 39, 108, 105, 88, 81, 41 | 526 | 4,080 | 3,444 (84 %) | 45, 53, 38 |

Snap lines of the whole run: 481 with rule 1 (182 of them height), 757 with rule 0 (195 height); without the height ones
299 against 562. So with rule 1 a puppet is put on the spot about half as often for being behind, and it forgets a fifth
of its player's shots where the old rule forgot most of them (shots at a run are ordered now). No crash, no bot lost,
`last err 0` in both. Neither run is near the 2 snaps a minute of round 13's flat lot: this lot is not flat for walkers.
The rule stays off by default until someone has looked at a running, firing puppet by eye; by the numbers it is the better one.

### Not done

- Muzzle flash picture or clip: no capture is possible with the window minimized.
- Scenario emotes on puppets (plan step 5): not run.

Round end (23:16): game closed unsaved (nosave on, saves blocked), settings.ini and options.ini equal to their
`.user-backup` copies, `plugins\altify_mp.settings.txt` removed, no bots, guards or watchers left. A second short launch
(23:11 to 23:15) checked the launch tool with the minimize watch and the trainer's `perf` after a load. Installed: core =
worldsmith `083395b`, `altify_mp.dll` = main (`f355ac2` code). Backups: mods-custom\worldsmith_core.dll.bak-9ffc8b9 and
F:\gta6-work\altify_mp.dll.bak-48ee856. Plugin tests: 53 unit, 6 loopback, all pass.
## 2026-12-09, offline work on branch `mp4` (no game run)

Branch `mp4` from `f355ac2`, not merged, not installed. Tests: 64 unit and 8 loopback, all on 127.0.0.1.
**Protocol 4**: every player of a party needs this build. The bot kept aside as `round14\altify-mp-bot-v4.exe`
no longer mismatches; a mismatching bot is not needed any more (the loopback test below plays one).

### Height snaps on slopes

Cause (`steer`, game.rs): a puppet more than 4 m above or below the height its player reported was put on the
spot, whatever its distance. A puppet on foot is walked by the game and stands on the ground of this world, so on
a slope a puppet a few metres behind is rightly lower or higher, and with the round 14 bots (a flat plane over a
slope) the two heights never agreed. The spot it was put on was the player's own height, so it fell or sank and
snapped again.

Now height is handled apart from distance (`plan`, game.rs, pure and tested; `steer` only carries it out):

- A grounded player's puppet keeps the ground of our world. The reported height is not forced on it.
- States carry "in the air" (`IS_ENTITY_IN_AIR`, the top bit of the move byte). A player in the air more than
  1.5 m above or below its puppet has the puppet carried along the track, all axes blended (0.3 s, the part the
  track's own velocity leaves at most 20 m/s), until it is on ground again. A jump is left to the puppet.
- A grounded player's puppet that stays more than 2.5 m off for 1 s and is within 2.5 m of its spot may be on
  another floor: only when our world has ground at the player's height under the puppet (`ground_z`) is it brought
  there, at most 12 m/s. With no such ground it is left alone.
- A height error alone is a snap only past 30 m (under the map, a teleport). A snapped puppet of a grounded player
  is stood on our ground at that spot when there is some within 6 m below or 8 m above the reported height.
- `Track::at` no longer travels the line between two samples that are a teleport apart (10 m plus 200 m/s): one
  teleport was up to 6 snaps along the way, now 1.
- Vehicles (`Smooth`): distance over the ground and height are judged apart, each against the 15 m limit.
- `/mpdebug` shows `height blends`; `snap_log=1` logs them too. Bot: `BOT_FLY=height,period`.

Simulated (a walker that strolls, runs and stands, 0 to 4.5 m/s, 120 s, 8 seeds, 100 ms one way, 40 ms jitter,
4 % loss; the puppet a simulated body that walks to where it is sent and stands on its ground):

| case | snaps | puppet put anywhere | the 4 m rule would have fired |
|---|---|---|---|
| the same hillside in both worlds (slopes to 70 %) | 0 | never | 0 ticks |
| round 14: a flat plane against a slope 4.5 m up and down | 0 | never | over 1,000 ticks |
| a 1.2 m hop every 3 s | 0 | never | |
| 10 s off the ground to 8 m, every 20 s | 0 | carried once per flight, no step over 15 cm a tick | |
| the puppet a floor below (3.5 m) | 0 | brought up after the 1 s wait, at most 12 cm a tick | |
| a 300 m teleport | 1 | on our ground there | |

### Version mismatch, end to end (loopback)

`another_version_is_told_on_both_sides_and_takes_no_place`: a joiner one protocol number above and one below, each
staying connected after it was told. The joiner gets its one message with both numbers and who has to update
within 6 s, the host one notice per try, nobody joins or leaves, the third player sees nothing, the party then
fills to 8 with players of our version and they chat. **Found:** the joiner's connection kept one of the host's 7
connection places for as long as it stayed. Fixed: the host closes a connection that sent another version.

### Things that could hang a join or a leave (session.rs, net.rs)

1. **A place given back was reported gone after its next holder was reported present** (`host_conn`, net.rs): the
   slot was freed under the lock and "gone" was sent after it. A connection that took the slot in between was
   forgotten by the session and by the other joiners: its join was never answered (30 s, then "no host answered")
   and nobody saw it. Now freed and reported in one step, and "present" under the same lock.
2. **As many connections as party places.** A player dialing while others were on the way out was told "the party
   is full (8 players)" by the link (found by the new test `places_change_hands_without_losing_a_newcomer`, 1 of 5
   newcomers in most runs). The link now holds 15 connections; who is in the party is the session's business, and
   it says the same words when the party really is full.
3. **Connections that never join** held a place for ever (the session's silence rule covers only players in the
   party): a build of another version, a client that said hello and nothing else, a player that left the party
   and kept the connection. Seven of them and nobody could join. The host now closes a connection that is not in
   the party 20 s after it came or left (`join_within`), and one of another version at once.
4. **A joiner's write to the host had no time limit** and ran inside the loop that also reads (`joiner_conn`): a
   host that stopped reading stalled everything on that link, and a failed write ended the link without a word to
   the session (it waited out 8 or 30 s and named the wrong cause). Now 5 s, with a reason; test with a host that
   takes the hello and reads nothing more.

Read and found bounded: binding (10 s), dialing (25 s), the hello (15 s), no host (30 s), silence (8 s), the LAN
probe (2 s), closing (about 3 s), the responder thread (100 ms). No lock is held across an await. Not changed: the
inbox between the link and the session has no limit while the worker does not poll (memory, not a hang).

### The crash with 7 story puppets

Static analysis in `F:\gta6-work\mp-7jason-analysis.md`. The crash address (`larp-image+0x3bf4`) is the game's own
free trapping on a pointer that none of its heaps owns: a bad free, not a full table. The game treats every ped
with Jason's or Lucia's model as a lead in 99 functions, by model alone (talk between leads among them), but no
table that 7 leads overflow was found. Cause still open; the plan there starts with logging the freed pointer and
the stack at that address.

### Live checks wanted

1. Slope: the round 14 soak at the same spot (-7333, 1791) with `snap_log=1`: snaps per puppet against 295 to 573,
   and no `dz` snaps at all.
2. Does a puppet keep walking while it is brought to another floor, and after it was carried (a bot with
   `BOT_FLY=6,20`)? `place_entity` on a walking ped was only ever used for snaps.
3. `IS_ENTITY_IN_AIR` on the player: false while walking, running down stairs and swimming, true in a jump, a
   fall and the trainer's flight.
4. The height of a standing ped over its ground (taken as 1.0 m).
5. Getting out of a car: the person puppet (it waits 40 m under the car) is on the spot at once.

## 2026-12-09, round 17: protocol 4 live (23:21 to 23:43, cut short by the usage limit)

Core: worldsmith `083395b`, unchanged. Plugin: main `5152dd0` (protocol 4), then the neutral model change of this round
hot swapped in. One launch, window minimized, so no pictures: everything is from the counters and the log. Bots from
`F:\gta6-work\altify-mp-bot.exe` (protocol 4), `--local`. Logs and scripts: F:\gta6-work\round17 (soak.sh, checks.sh,
air.sh, mp-slope.txt, slope-snaps.txt, checks.log, air.log, neu.log, bot-*.log).

### Slope soak (23:26 to 23:36, 600 s, `snap_log=1`)

The round 14 load (7 person bots, 60 ms each way, 30 ms jitter, 3 % loss, rifle, aim, fire 1.5 s of every 4 s, dead 5 s
of every 30 s) at -7333, 1791. The host stood at height 7.02 there (the teleport's ground probe said 32).

- No crash, no bot lost, `last err 0`, `lost 0`, 7 of 7 puppets live at every sample.
- Snaps per puppet at 480 s: 45, 16, 36, 33, 9, 17, 16 (172; 212 snap lines in the 600 s). Round 14 had 295 to 573
  per puppet in 30 minutes, so 79 to 153 in 8 minutes: about a fifth to a third of that now.
- **`dz` snaps are not gone.** 26 of the 212 lines are height alone, all with `dz -30`: the puppet had fallen 30 m
  under its spot and the 30 m rule put it back, again and again on some legs (twice `dz -257` and `-286` after a
  death). 186 are distance snaps (4.0 or 6.8 m behind); 80 of them at the same height, 70 with the puppet more than
  1.5 m below its spot, 36 above.
- **Cause found: the ground of our world is never asked.** Every one of the 212 lines says `put at [.., .., 7.0196]`,
  the bot's own height, also where the puppet stood level with it. `plan` gets its ground from `Host::ground_z`, and
  the trainer's `ground_z` answers "wrong thread" on the script thread, which is where the plugin's tick runs. So the
  parts of `mp4` that need the ground (standing a snapped puppet on our ground, bringing a puppet to another floor) did
  nothing in this round: a puppet whose bot walks a plane through the hillside is put inside the hill at the bot's
  height and falls out of the world. The parts that need no ground worked (no 4 m height rule, blends in the air).
  A fix is on branch `mp5`, not tested live (see below).

### The mp4 checks

One party of 7: five standing shooters of five models, one bot with `BOT_FLY=6,20` walking a circle, one with the new
`BOT_DRIVE_CYCLE=8` (in a Sultan 8 s, out of it 8 s), 60 s.

- **Walking while carried:** the flying bot's puppet had 3 height blends for its 3 flights and 0 snaps, `walk pace 1`
  at all three samples, worst error 2.49 m. Blend lines: `height blend: 0.5 m behind, dz -1.5, in the air true`. So it
  is carried without a snap and is still on a walking order after; whether the walk looks right was not seen.
- **Getting out of a car:** 4 exits in 60 s, 4 snaps, each one line at the moment of the exit: `snap: 0.0 m behind,
  dz -39.0, put at` the spot. The puppet is on the spot in the same tick, one snap per exit.
- **IS_ENTITY_IN_AIR on the player** (`nat B68DFF497791C813`): standing 0. Falling from 43 m over the spot: 1 at every
  sample of the fall (heights 48, 38, 21, 6.3), 0 from the first sample on the ground. **Trainer flight: 0.** With
  noclip on and the player held 24 m over the ground the game says "not in the air", three samples. So a flying
  player is sent as grounded, and with protocol 4 a grounded player's puppet keeps our ground: the puppet of a flying
  player walks under it until the 30 m rule. Protocol 3 put it up at 4 m (and it fell again). Fixed on `mp5`, not live.
- Jump: `press x 300` gave 0 three times; nothing says the press made a jump with the window minimized. Not known.
- Stairs and swimming: not done. The height of a standing ped over its ground: not measured (no ground reading on
  the script thread, see above).

### The neutral person: the model was the cause

Five standing shooters, one model each, about 132 shots ordered each, all told to the game:

| model | key | shooting ticks |
|---|---|---|
| Jason (`player_story000_01`) | | 43 |
| `s_m_x_aa_navycombat_00`, the neutral person so far | 3fdca8bfd9f800ae | 6 (all in the first 20 s, then none) |
| `ci_up_mmcops_m_00` | b6a8ec0ea3e41801 | 45 |
| `a_m_y_aa_criminalinnercity_casual_mixed_low_00` | be87b459db325423 | 65 |
| `cs_sam_billysgang` | 5d040bc4a4cfce56 | 61 |

Three other models fire like Jason's with the same spawn, weapon, aim and shot orders, so it is the navy model's own
data, not the trainer's setup. What in its data was not looked for (ped type, combat data and clip sets were not
compared: no time). The neutral person is now the inner city model. With the cap of 3 and five "jason" bots after the
change: shooting ticks 46, 40, 21 on the Jasons and 25, 22 on the two neutral ones (90 to 98 shots each), 0 snaps.

Bot: `BOT_MODELS=a,b,c` (the model each bot of a swarm says it plays) and `BOT_DRIVE_CYCLE=N` (with `--drive`).

### Not done

The 7 Jason crash runs and the trap logging (the trainer has no exception handler of its own to add it to).

### Branch `mp5` (offline, after the game was closed; not installed, not tested live)

- `Host::ground_z` asks the game's ground command itself when it is called on the script thread.
- Our player counts as in the air when the game says so or when it stands more than 2.5 m over our ground (trainer
  flight). `snap_log=1` logs `own state: in the air ..` when that changes.
- To check live: the slope soak again (the `put at` heights must differ from the bots' 7.02 and the `dz -30` lines
  go), a host in noclip seen from a bot, and that a puppet on a bridge or a second floor is not pulled to the wrong level.

Round end (23:43): game closed unsaved (nosave on), settings.ini and options.ini equal to their `.user-backup`
copies, `plugins\altify_mp.settings.txt` removed, no bots, guards or watchers left. Installed: core `083395b`,
`altify_mp.dll` = main (protocol 4 with the new neutral model). Backup of the protocol 3 plugin:
F:\gta6-work\altify_mp.dll.bak-9beedd1; the protocol 3 bot: F:\gta6-work\round17\altify-mp-bot-v3.exe.

## 2026-12-09, round 18: the ground fix of `mp5` live (23:49 to 00:05)

Core: worldsmith `083395b`, unchanged. Plugin: `mp5` `601a6c8`, installed before the plugins loaded. One launch, window
minimized, so no pictures: everything is from the counters and the log. Bots from `F:\gta6-work\altify-mp-bot.exe`
(protocol 4, the build of round 17: `mp5` changes only `game.rs` and `ws_api.rs`), `--local`. Logs and scripts:
F:\gta6-work\round18 (soak.sh, fly.sh, mp-slope.txt, slope-snaps.txt, fly.log, bot-*.log).

### Slope soak (23:52 to 23:58, 360 s, `snap_log=1`)

The same load as round 17 (7 person bots, 60 ms each way, 30 ms jitter, 3 % loss, rifle, aim, fire, dying) at
-7333, 1791.

- No crash, no bot lost, `last err 0`, `lost 0`, 7 of 7 puppets live at every sample.
- Snaps per puppet at 360 s: 9, 8, 14, 13, 20, 11, 12 (87; 90 snap lines). At 240 s: 6, 6, 11, 8, 15, 8, 8 (62);
  round 17 had 36, 9, 26, 18, 7, 7, 9 (112) at 240 s. About half.
- **No `dz -30` snap, no snap for height alone** (round 17: 26 of 212). All 90 are distance snaps (4.0 or 6.8 m
  behind). The largest height difference in a snap line is 8.0 m; 41 at the same height (within 1.5 m), 14 with the
  puppet below its spot, 35 above. No puppet fell out of the world.
- **The ground is asked now.** The `put at` heights run from 2.08 to 14.95 and none of the 90 is the bots' 7.02
  (round 17: all 212). So `ground_z` answers on the script thread and a snapped puppet is stood on our hillside.
- `height blends 0` on all seven: nobody was in the air.

### One flying bot (`BOT_FLY=6,20`, circle, 66 s)

3 flights, 3 height blends, 0 snaps, `walk pace 1` at all three samples, worst error 0.94, 1.20, 1.47 m. At the
samples the puppet stood at 13.10, 13.05 and 12.98 with the bot at 11.95, 11.91 and 11.86 and the ground there at
about 7: it is held in the air and does not fall through. Blend lines as in round 17
(`height blend: 0.7 m behind, dz -1.5, in the air true`).

### Not done

A host in noclip seen from a bot (the `own state: in the air` line never came up: the host stood on the ground the
whole round), a puppet on a bridge or a second floor, stairs, swimming, the jump.

### Result

Better than `da4dc44` on both counts, so `mp5` is main now (fast forward). Round end (00:00): game closed unsaved
(nosave on, 3 saves blocked), settings.ini and options.ini equal to their `.user-backup` copies,
`plugins\altify_mp.settings.txt` removed, no bots, guards or watchers left. Installed: core `083395b`,
`altify_mp.dll` = main `601a6c8` plus this log. Backup of the round 17 plugin: F:\gta6-work\altify_mp.dll.bak-da4dc44.

## 2026-12-10, round 19: distance snaps, the armed rule, flight, emotes, looks, cars (01:12 on)

Core: worldsmith `083395b`, then `814e9fc` (scenario emotes as clips on puppets) hot swapped. Plugin: main from `359670a`,
hot swapped about six times (each build below). One launch, window minimized, so no pictures: everything is from the
counters and the log. Bots from `F:\gta6-work\altify-mp-bot.exe`, `--local`. Logs and scripts: F:\gta6-work\round19
(soak.sh, mp-*.txt, snaps-*.txt, bot-*.log, fly.sh, emote.sh, look.sh, veh.sh, story.sh).

### Distance snaps under the soak load

The soak load: 7 person bots, 60 ms each way, 30 ms jitter, 3 % loss, rifle, aim, fire 1.5 s of every 4 s, dead 5 s of
every 30 s, 360 s. The snap line now also says where the puppet was against its player's way (`along`, + ahead, - behind,
and `across`), its own speed, and how long ago its player came back from the dead and changed pace.

What the baseline snaps were (rule 0, 96 lines at the slope spot -7333, 1791 and 142 on the dealership lot):
- **Not closing.** Almost all were puppets well behind (`along` -4 to -7) whose own speed was low: under 0.5 m/s in 86 of
  the 142 on the lot. They stood or crept (a kerb, a car, the slope, another puppet) while their player walked on.
- **Just after a revive.** 37 of 142 came within 4 s of the player's revive: the puppet was still lying or getting up.
- **Overshoot.** A few puppets were ahead of their player (`along` +4) and still sprinting: the old soft band sprinted at
  3 m from the spot whichever side it was on.
- **A harness fault, found and fixed.** A bot whose first host state came more than 2 s after it joined walked around the
  world origin (0, 0) for the whole run: 52 of the 142 lot snaps were that one puppet. The bot now moves to the host when
  its state comes in late.
- The dealership lot is not flat for walkers either: the host stands 2.2 m above where the puppets walk (`dz -2.2`).

Changes (plugin, `game.rs`, all tested in the simulation and live):
1. `follow`: a puppet ahead of its player goes a little slower than its player, never a sprint away from it; behind, the
   speed matched `chase` for both rules (the old step to a sprint at 3 m is gone).
2. A puppet past its room is snapped only when it stays past it for 1.2 s while not closing the gap (closing rate under
   0.4 m/s, smoothed over 0.2 s), or at once past the hard limit (1.75 times the room, 10 to 14 m). A teleport is still
   one snap.
3. After a revive a puppet has 10 m of room for 4 s, counted from when the worker has really stopped its dead pose (the
   worker gives one action per step, and the bots die together).
4. `/mpdebug` shows `pace kept walk .. run ..`: the puppet's own ground distance over its player's, in steady going.

Results, same spot and load each time (per puppet at 360 s):

| run | build | rule | snaps per puppet | sum | per puppet a minute |
|---|---|---|---|---|---|
| slope base0 | old | 0 | 11, 9, 18, 17, 11, 18, 11 | 95 | 2.3 |
| lot flat0 | old | 0 | 12, 14, 19, 8, 17, 15, 54 (origin bot) | 139 | 2.1 without #7 |
| lot flat1 | old (a copy onto the loaded DLL failed silently) | 0 | 11, 13, 13, 11, 12, 11, 10 | 81 | 1.9 |
| lot flat2 | follow and closing | 0 | 10, 11, 15, 12, 11, 17, 9 | 85 | 2.0 |
| lot flat3 | plus 1.2 s over the room | 0 | 6, 6, 8, 6, 5, 7, 7 | 45 | 1.07 |
| lot flat4 | the same | 1 | 5, 2, 5, 1, 3, 4, 2 | 22 | 0.52 |

The closing test alone did little (flat2): the snapped puppets were not closing. The time over the room halved them.

### `armed_rule=1` on protocol 4

flat3 against flat4 (same build, same load): rule 1 had half the snaps and forgot 1,138 of 5,453 shots (21 %) where rule
0 forgot 2,703 of 5,604 (48 %). No error, nothing lost, all puppets live. Round 16 said the same (398 against 526, 18
against 84 %). **Rule 1 is the default now** (`bda0bd0`); `armed_rule=0` gives the old rule.

`pace kept` with rule 1 (flat4): walking 1.02 to 1.14 on all seven (the game walks a puppet at or a little over its
player's speed, the chase included), running 0.43 to 1.10 (few samples; a puppet that raises its weapon for a burst
slows down). It is measured only while the puppet is within 3 m of its spot, so it leaves out the puppets that had already
fallen behind. Within that, the walk task is not slower than the player; what puts puppets behind is standing at
obstacles and the start of each leg.

Later runs with the final steering build (`75dc32f` and on, rule 1 by default):

| run | snaps per puppet | sum | per puppet a minute |
|---|---|---|---|
| lot flat5 | 4, 2, 7, 4, 7, 5, 3 | 32 | 0.76 |
| slope slope1 (the spot and load of base0) | 1, 1, 3, 6, 5, 3, 2 | 21 | 0.50, against 2.3 in base0 |

`pace kept` in flat5: walking 1.03 to 1.20, running 0.88 to 1.35 (two puppets had no steady run to measure). Both runs
under the target of 1 snap a minute per puppet on foot, `last err 0`, `lost 0`.

### Flight, jump, upper floor, swimming (plan step A1)

- **Flight seen from a bot** (fly2.sh): host in the trainer's noclip held at 32 m and then 61 m over the slope spot.
  `/mpdebug` now shows what the flag is made of: `air (true, true, 26.3 m over)` at 32 m and `air (true, false, 55.3 m
  over)` at 61 m, where the game itself says "not in the air" and the ground test catches it. The bot logged
  `host in the air true at [-7333.0, 1791.0, 33.442]` and, after noclip off, `host in the air false at [.., 7.21]`. The
  first try of this step (fly.sh) had a 6 letter pass and formed no party (`the pass needs at least 8 characters`): our
  side said `own state: in the air true (the game says false, 27.3 m over the ground)` without anyone to send it to.
- **Jump:** `chat /e jump` gave `own state: in the air true (the game says true, 2.1 m over the ground)` and false 0.35 s
  later once; a second try sampled 0.2 s after showed nothing. A short tp drop gave the same pair (2.3 m). So a jump is
  sent as a short "in the air" while the game says so; the puppet's side leaves a hop under 1.5 m to the puppet.
- **Upper floor** (floor.sh, the shared safehouse floor at 66.9 m): a follow bot beside the host and a walker with
  2 to 4 m legs. Both puppets stood at 66.83 the whole minute, against their players' 66.88: on the floor, never pulled
  to the street below. One snap of the walker (5.1 m behind, inside the rooms). No height blend was needed.
- **Swimming:** not settled. IS_ENTITY_IN_WATER (V hash `CFB0A0D8EDD145A3`) is not a native of this game (`None`), and
  none of six points off Keys beach made our player count as in the air; whether any of them was water is not known.
- Stairs and a bridge: not done.

### Scenario emotes on puppets (A4)

The live plan's check natives are not in this game: IS_PED_USING_ANY_SCENARIO (`57AB4A3080F85143`) and
IS_PED_ACTIVE_IN_SCENARIO (`AA135F9482C82CC3`) answer `None`. TASK_START_SCENARIO_IN_PLACE_HASH by hand on a puppet ran
(`Some([0..])`) with and without a clear first; whether the scenario started cannot be read. So the mapping was built
instead (core `814e9fc`, `ebca35c`, new `puppetclips.rs`): every scenario that the emote lists and the dance variants use
(130 of 132) is played on a puppet as its own base clip, `ambient@scenarios@<path>@<female|male>_a@average@base` /
`base`, chosen by the puppet's sex (IS_PED_MALE), the other sex's clip where one is missing (twerk), lying, sitting on the
ground, squatting and kneeling clips held on the ground. Generated from the game's anim dictionary names
(openrage/assets). No clip: `teeter`, `dps_stand_itemuse` (they still start as scenarios).

Live (emote2): a Lucia and a Jason puppet, `smoke`, `dance_hiphop_low`, `sit_bench`, `lie_side`, `twerk`, `lean_wall`:
`actions: puppet scenario 0x53c5566f as the clip ambient@scenarios@stand@smoke@female_a@average@base base (male false)`
and the male one for Jason, the same for every emote, and every one answered `1 people` (the dictionary loaded; an
unknown one answers "the animation did not load"). Not seen by eye.

### Looks across models (A5)

Four standing bots of four models (Lucia, Jason, the inner city person, the Billy's gang model), all sending the host's
own Lucia look (`S=7474..;K=49400ca6:44e21c90,5d8591e`), then two more with a junk look (`S=9999..;K=deadbeef:..`) and an
outfit hash no model has (`deadbeef`). Every puppet stayed live for its whole stay, no error, no crash, all left cleanly.
The trainer logs nothing for a look it applied or refused, so what each puppet wore is not known.

### Cars (A6)

- Two bots driving the 25 m/s loop over the bad link, three runs: 0 snaps, car lurch (the largest step off the
  predicted path in one tick) 4 to 28 cm.
- **Riding with the host:** the host's own car is not streamed to joiners (`17 vehicle ids seen`, none the host's), so
  a rider found nothing. With the car shared first (`mpcar` with no model shares the car you sit in): `a shared car is in
  the world`, and the rider bot sat in it, `ride Some((1, 0, ..))`, seat 0 beside the host, for the whole minute.
- Getting out: `press y` answers true but IS_PED_IN_ANY_VEHICLE is not a native here either, and the host's position did
  not change; not known whether the host got out. Not tested further.
- **A destroyed car:** `mpboom <slot>` (new test verb). EXPLODE_VEHICLE is not a native here; an explosion at the car
  (ADD_EXPLOSION, type 7) and then health 0 did not wreck a car moving at 25 m/s (same handle, lurch normal). A car
  puppet whose health is 0 is now dropped and made fresh (`c05d415`); healthy cars were never touched by that check in
  three runs, but the wrecked case itself is untested.

### Seven story puppets (A7, last)

`story_puppets` raised step by step (story.sh), 7 standing bots that never die, one party per step on the slope spot:
4, 5, 6 and 7 for 60 s each, then 7 twice more for 50 s. No crash, every puppet live, `last err 0`. In the last run
GET_ENTITY_MODEL (`6DEF2C9A2589560C`) on all seven puppets read `fbf1dae41545b75d`: seven Jason story models at once.
Then 7 with the soak load but no deaths (walking, aiming, firing, bad link), 180 s: no crash, 15 snaps, `lost 0`.
crashes.log unchanged (last entry 2026-12-08). The cap of 3 stays the default until a long run with deaths has passed
(below).

The round 6 condition at 7 (story7die, story7long): the full soak load with deaths (dead 5 s of every 30, bad link,
firing), `story_puppets=7`, 180 s and then 600 s: no crash, `last err 0`, `lost 0`, 12 and 34 snap lines, crashes.log
unchanged. With protocol 4 a death plays the dead pose instead of deleting the puppet, so the deletion path of the
analysis (mp-7jason-analysis.md, section 4.2) no longer runs on every death; that may be why. Not changed in code: the
default cap stays 3 this round. Raising it to 7 is now backed by about 20 minutes of seven Jason puppets in five
runs with no crash.

### Events (Part B)

See mod-src\EVENTS.md, round 19: no progress on the road events (drivebyplayer and vehiclehitsquad end after 0.5 to
0.8 s on failed test 0, hopoutambush has no thread), freewayprotests likely runs as program 0xE236ABC5, dronerace
nothing, `force` on a running cooldown still not exercised.

### Not done or open

- Stairs and a bridge; swimming (no water test native found).
- Getting out of a car (no in-vehicle native here); a wrecked car puppet (could not wreck a moving one).
- What each puppet showed for a foreign look, and the clip emotes, by eye: no pictures with the window minimized.

Round end (03:25): game closed unsaved (nosave blocked every save), settings.ini and options.ini equal to their
`.user-backup` copies, `plugins\altify_mp.settings.txt` removed, no bots, guards or watchers left. Installed: core
worldsmith `ebca35c` (mods-custom\worldsmith_core.dll; backup of `083395b` beside it as .bak-083395b), `altify_mp.dll` =
main `c05d415` code (backup of the round 18 plugin: F:\gta6-work\altify_mp.dll.bak-359670a). Bot rebuilt from the same
tree (protocol 4, unchanged wire format). Plugin tests: 67 unit, 8 loopback; core tests: 415.

## Round 22 (protocol 5, mp6 build 0a5f961, live)

Game minimized and silent, log evidence only (no pictures), bots on 127.0.0.1 from the ruled bot path, core worldsmith
`0d808f2`.

- `/host` alone: hosting about 250 ms after the command, the made pass is only in the chat box. The core used to log
  every chat and devcmd line with its answer, so the pass reached worldsmith.log; core `3d3d7d8` and `0d808f2` keep
  host and join lines and any answer holding a word of the pass out of the log. After that fix: not in the log.
- `/host 12345678`: refused with the too common message.
- Typed pass and 3 bots (swarm, person script, 200 s): all joined, three jason puppets live and walking for 3 minutes,
  `/players` 4 players at each look, no error lines (only the guarded stale handle refusals). Hosting 724 ms after the
  command, Argon2id at 64 MiB included.
- Wrong pass straight at the host address, 7 tries: tries 1 to 5 fail the handshake, 6 and 7 are refused by the host
  (shut out for a minute), never a slot. The host itself logs nothing for this; the evidence is the bot side.
- Protocol 4 bot: by discovery "no host with that pass on this network"; by address the handshake fails before any
  version check (the keys differ). Host unaffected.
- `relay_only=1` in `plugins\altify_mp.settings.txt`, read at plugin load (a reload is needed): 2 bots joined,
  `/players` shows `relay 125 ms` and `relay 129 ms`, UDP port 0. Settings file removed after.

Round end: game closed unsaved (5 saves blocked), settings.ini and options.ini equal to `.user-backup`, no bots, guards
or watchers left. Installed: `altify_mp.dll` from mp6 (backup of the protocol 4 plugin in F:\gta6-work\round22), bot
at F:\gta6-work\altify-mp-bot.exe is the mp6 build (protocol 4 bot kept as round22\altify-mp-bot-v4.exe). Plugin tests:
84 unit, 8 loopback.

## 2026-12-12, 0.2.4 player blips (headless only)

No game was running. The new blip presentation is unit tested only.

- `cargo test --release --locked`: 135 unit tests (7 of them `player_blip_tests`), 4 ignored, 9 loopback; all pass.
  `cargo build --release --locked` passes.
- `player_blip_tests` cover one marker per peer with eight distinct measured GTA VI colour keys, the
  car and downed icons changing in place, a failed icon or removal retry, re-adding a marker the game
  removed, ped/car fallback, and the friendly style/add arguments.
- Not seen live: the minimap and pause-map rendering, the measured colour keys through
  `0xB8122E322D15FD34`, icon sprites, and scale 0.8. No real pause menu was opened.
