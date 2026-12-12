# Installing Altify MP

This page is for players. Altify MP is a plugin: one DLL that the wstrainer-expanded trainer
loads. No game files are in this repository or in its releases.

## What you need

1. **Your own copy of the game**, installed and working.
2. **An emulator build (launcher) the trainer supports**: Darner, VIctory and its forks, Larp, or
   CNF Larp and the other larp builds.
3. **The trainer**, [wstrainer-expanded](https://github.com/Altify-Developing/wstrainer-expanded)
   0.1.0 or newer (plugin API 1.9), installed as its
   [INSTALL.md](https://github.com/Altify-Developing/wstrainer-expanded/blob/main/INSTALL.md) says.
4. **`altify_mp.dll`** and `SHA-256SUMS.txt` from the
   [Releases page](https://github.com/Altify-Developing/altify-mp/releases).

Everyone who plays together needs the same protocol number (Menu > Plugins shows it next to the
version, for example `0.1.0 (protocol 5)`). The simplest rule: everyone installs the same release.

## Install

1. Close the game.
2. Check the download: `certutil -hashfile altify_mp.dll SHA256` must print the hash written in
   `SHA-256SUMS.txt`.
3. Find the trainer's data folder: the folder that holds `worldsmith.log`. It is
   `%LOCALAPPDATA%\worldsmith` unless `WORLDSMITH_DATA_DIR` is set or that folder cannot be
   written (then `%USERPROFILE%\AppData\LocalLow\worldsmith`, or a `worldsmith` folder next to the
   trainer's DLL); the trainer's INSTALL.md has the details.
4. Make a `plugins` folder in it if there is none, and copy `altify_mp.dll` into it:
   `%LOCALAPPDATA%\worldsmith\plugins\altify_mp.dll`.
5. Start the game. About 10 seconds after you are in the world, Menu > Plugins lists
   `Altify MP  0.1.0 (protocol 5)`. If it says "not loaded", the reason follows (usually a trainer
   older than plugin API 1.9).

The first time you host, Windows Firewall may ask whether the game may use the network. Allow it
on private networks at least; without it, players on your network cannot find you and players on
the internet reach you only through a relay.

Settings (optional) go in `plugins\altify_mp.settings.txt` in the same data folder; see the
README, Settings.

## Update

Close the game, replace `altify_mp.dll` in `plugins`, check its hash, start the game and check
Menu > Plugins. A loaded DLL is locked, so it cannot be replaced while the game runs. Tell the
people you play with: a player on another protocol is told "version mismatch" (or, from protocol 4
to 5, finds no host at all).

## Remove

Close the game and delete `plugins\altify_mp.dll`. Delete `plugins\altify_mp.settings.txt` too if
you want your name and settings gone. The plugin changes no game files and no saves.

## Antivirus warnings

Altify MP is a DLL loaded into the game process that opens UDP connections, punches through
routers, may ask the router to open a port (UPnP or NAT-PMP) and encrypts everything. Antivirus
programs can flag that by behaviour. Why you can check it instead of trusting it:

- The source is public under the GPL. README, "Why antivirus may flag this", lists where the
  network code is (`src/net.rs`, `src/lan.rs`, `src/proto.rs`, `src/crypto.rs`).
- Release DLLs are built by GitHub Actions from the tagged source (`.github/workflows/build.yml`)
  and come with `SHA-256SUMS.txt`. You can also build it yourself (README, Build it yourself).
- Nothing runs on the network until you `/host` or `/join`, and it stops on `/leave`.

If your antivirus removes the DLL, restore it and add an exception for that one file, or build it
yourself. Do not turn your antivirus off.

## Logs

The plugin writes to the trainer's `worldsmith.log` (in the data folder), on lines starting with
`plugin Altify MP:`. A release trainer keeps only lines that look like problems, so a short log is
normal. The `/host` and `/join` lines and any answer holding a word of your pass are never written
to the log.

## Report a bug

Open an issue at <https://github.com/Altify-Developing/altify-mp/issues> with:

1. **Versions:** the first row of Menu > Plugins (the trainer's version) and the Altify MP row
   (version and protocol), for every player involved if you can. The launcher and its version.
2. **Log lines:** the `worldsmith.log` lines from that session, from every player if you can
   (lines with `plugin Altify MP:`, `plugin:`, `plugins:` and `error`).
3. **What happened:** how many players, on one network or over the internet, what `/players`
   showed (`direct` or `relay`, round trip), the chat lines you got (`could not join: ...`), and
   what you did just before.
4. **Never post your pass.** Read the log lines once before posting: they can hold your Windows
   user name in file paths.
