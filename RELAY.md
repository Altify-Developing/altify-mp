# Running your own iroh relay

The relay only helps when two players can't reach each other directly. It forwards encrypted
packets and never sees game data. n0's public relays are used by default; a relay of your own
removes their rate limits and keeps the traffic on a machine you control.

## A small VPS

Any Linux VPS with a public IPv4 address works: 1 vCPU, 512 MB of RAM, and a domain name pointing
at it (an A record, for example `relay.example.com`).

1. Install Rust (https://rustup.rs) and build the relay from crates.io, using the iroh version
   that Altify MP pins (see NETWORKING.md):

   ```
   cargo install iroh-relay --version 1.6.0 --features server
   ```

2. Open the firewall: TCP 80 (certificate challenge), TCP 443 (relay), UDP 7842 (QUIC address
   discovery).

3. Write `relay.toml`:

   ```toml
   enable_relay = true
   http_bind_addr = "[::]:80"
   enable_quic_addr_discovery = true

   [tls]
   hostname = "relay.example.com"
   cert_mode = "LetsEncrypt"
   contact = "you@example.com"
   prod_tls = true
   ```

4. Run it, for example as a systemd service:

   ```
   iroh-relay --config-path /etc/iroh-relay/relay.toml
   ```

   Check that `https://relay.example.com/` answers.

The option names change between iroh versions: compare with `iroh-relay --help` and the example
config in the iroh repository (`iroh-relay/`) for the version you built.

## Using it

Every player in the party adds the relay in `mods\worldsmith\plugins\altify_mp.settings.txt`:

```
relays=https://relay.example.com
```

That adds it next to n0's relays. To use only your relays, also set `relay=custom`. Several
relays can be listed, separated by commas. Players should share at least one relay, or a link
that needs a relay can't be made.
