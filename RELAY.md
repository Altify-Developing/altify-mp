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

Every player in the party adds the relay in `%LOCALAPPDATA%\worldsmith\plugins\altify_mp.settings.txt`:

```
relays=https://relay.example.com
```

That adds it next to n0's relays. To use only your relays, also set `relay=custom`. Several
relays can be listed, separated by commas. Players should share at least one relay, or a link
that needs a relay can't be made.

**Failover.** With several relays listed, iroh measures them, uses the nearest that answers as
its home relay, and moves to another when it stops answering. When none has answered for 20 s
the player reads "no relay answers (...)" in the chat, and "a relay answers again" when one is
back. Run at least two, in different places, so one can be down for maintenance.

## Your own DNS (pkarr) server

Hosts publish which relay they use under their id, and joiners look it up. n0 runs that service
(`dns.iroh.link`) by default. To run it yourself, n0 publishes `iroh-dns-server` in the iroh
repository (MIT OR Apache-2.0): build the version that matches iroh 1.6, run it behind HTTPS (its
pkarr endpoint is `https://<your domain>/pkarr`), and give every player:

```
dns_server=https://dns.example.com/pkarr
```

With it set, hosts publish there and joiners look up there instead of n0's server. The DHT stays
as a second way unless `dht=off`. A host and its joiners must use the same server.

## Switching the default for everyone

Settings are per player. To make your relays and DNS server what every player uses without a
settings line, change two constants in `src/net.rs` and ship a release:

```rust
pub const DEFAULT_RELAYS: &[&str] = &["https://relay1.example.com", "https://relay2.example.com"];
pub const DEFAULT_DNS_SERVER: Option<&str> = Some("https://dns.example.com/pkarr");
```

With `DEFAULT_RELAYS` set, players use only those relays unless their settings say `relay=default`
(n0's as well) or list other `relays=`. Players on an older release keep using n0's relays: a host
and its joiners must share a relay, so switch in a release that every player takes (a protocol
bump makes that explicit). The pkarr record names the host's relay, so a joiner on the new
release finds a new host's relay through it either way.

## How big

Measured in the unit harness (NETWORKING.md, "Bandwidth, measured"), on the wire with QUIC, UDP
and IP, a joiner whose link to the host is relayed costs, through the relay twice (in and out):

| | Protocol 5 | Protocol 6, town | Protocol 6, crowd (worst case) |
|---|---|---|---|
| Host to one relayed joiner | 60 KB/s | 10 KB/s (players 7, world 3) | 15 KB/s (players 7, world 8) |
| One relayed joiner to the host | 3.5 KB/s | 3.2 KB/s | 3.2 KB/s |
| A party of 7 relayed joiners, at the relay, in and out each | 0.44 MB/s | 0.09 MB/s | 0.13 MB/s |
| 1,000 parties, a fifth of links relayed (1,400 joiners), each way | 88 MB/s | 18 MB/s | 26 MB/s |
| The same over a month, each way | 230 TB | 48 TB | 67 TB |

"Town": players spread over two places with ordinary people and traffic around them. "Crowd":
everyone in one spot with every person and car moving near them. Re-measured after the round 26
churn fix (mp9): the same bytes to the byte, since the fix changes what the host picks and when
an entity leaves, not how it is sent; where the host's own pick is in the loop (the lot of round
26, more people and cars than it streams) the world to a joiner fell from 1.5 to 1.2 KB/s, as
nothing is deleted and sent again in full. Plan for bandwidth, not CPU. A 1 vCPU VPS forwards a few hundred Mbit/s; several relays behind one list
share the load, as each player picks the nearest. The DNS server's load is small (a publish per
host every 5 minutes, a lookup per join).

Since protocol 6 the host sends each joiner only the world near it, quantised, and sends a
relayed joiner the world half as often (`mirror_rate_relay=5`). If relay bandwidth becomes the
limit again, the next savings are a lower `mirror_rate_relay` or `mirror_budget_kb` on the hosts,
and fewer player states a second on relayed links.
