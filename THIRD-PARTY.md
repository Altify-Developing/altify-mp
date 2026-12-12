# Third-party software in Altify MP

Every crate in `Cargo.lock`, with the licence its package declares (SPDX expression, from
`cargo metadata`). Where a crate offers a choice (`MIT OR Apache-2.0`), this project uses it
under either. The lock file also lists crates for other systems and for features that are
switched off. The last column says whether the crate is compiled when the Windows DLL is built
(normal and build dependencies for x86_64-pc-windows-msvc, from `cargo tree`; a build dependency
or macro crate runs at build time and is not linked into the DLL). The licence texts ship inside
each crate's source package on crates.io.

393 crates in the lock file, 274 of them compiled for the Windows DLL.

| Crate | Version | Licence | Compiled for the DLL |
|---|---|---|---|
| acto | 0.8.2 | Apache-2.0 OR MIT | yes |
| aead | 0.5.2 | MIT OR Apache-2.0 | yes |
| aes | 0.8.4 | MIT OR Apache-2.0 | yes |
| aes-gcm | 0.10.3 | Apache-2.0 OR MIT | yes |
| aho-corasick | 1.1.5 | Unlicense OR MIT | no |
| android_system_properties | 0.1.7 | MIT OR Apache-2.0 | no |
| arc-swap | 1.9.5 | MIT OR Apache-2.0 | yes |
| argon2 | 0.5.3 | MIT OR Apache-2.0 | yes |
| arrayvec | 0.7.9 | MIT OR Apache-2.0 | yes |
| async_io_stream | 0.3.3 | Unlicense | no |
| atomic-waker | 1.1.2 | Apache-2.0 OR MIT | yes |
| autocfg | 1.5.1 | Apache-2.0 OR MIT | yes |
| backon | 1.7.0 | Apache-2.0 | yes |
| base16ct | 1.0.0 | Apache-2.0 OR MIT | yes |
| base64 | 0.22.1 | MIT OR Apache-2.0 | yes |
| base64 | 0.23.1 | MIT OR Apache-2.0 | yes |
| base64ct | 1.8.3 | Apache-2.0 OR MIT | yes |
| bitflags | 2.13.2 | MIT OR Apache-2.0 | yes |
| blake2 | 0.10.6 | MIT OR Apache-2.0 | yes |
| blake3 | 1.8.9 | CC0-1.0 OR Apache-2.0 OR Apache-2.0 WITH LLVM-exception | yes |
| block-buffer | 0.10.4 | MIT OR Apache-2.0 | yes |
| block-buffer | 0.12.2 | MIT OR Apache-2.0 | yes |
| block2 | 0.6.2 | MIT | no |
| bumpalo | 3.20.4 | MIT OR Apache-2.0 | no |
| bytes | 1.12.2 | MIT | yes |
| cc | 1.13.0 | MIT OR Apache-2.0 | yes |
| cesu8 | 1.1.0 | Apache-2.0/MIT | no |
| cfg-if | 1.0.5 | MIT OR Apache-2.0 | yes |
| cfg_aliases | 0.2.2 | MIT | yes |
| chacha20 | 0.10.2 | MIT OR Apache-2.0 | yes |
| chacha20 | 0.9.1 | Apache-2.0 OR MIT | yes |
| chacha20poly1305 | 0.10.1 | Apache-2.0 OR MIT | yes |
| chrono | 0.4.45 | MIT OR Apache-2.0 | yes |
| cipher | 0.4.4 | MIT OR Apache-2.0 | yes |
| cmov | 0.5.4 | Apache-2.0 OR MIT | yes |
| cobs | 0.3.0 | MIT OR Apache-2.0 | yes |
| combine | 4.6.10 | MIT | no |
| const-oid | 0.10.3 | Apache-2.0 OR MIT | yes |
| constant_time_eq | 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | yes |
| convert_case | 0.10.0 | MIT | yes |
| cordyceps | 0.3.5 | MIT | yes |
| core-foundation | 0.10.1 | MIT OR Apache-2.0 | no |
| core-foundation-sys | 0.8.7 | MIT OR Apache-2.0 | no |
| cpufeatures | 0.2.17 | MIT OR Apache-2.0 | yes |
| cpufeatures | 0.3.1 | MIT OR Apache-2.0 | yes |
| crc | 3.4.0 | MIT OR Apache-2.0 | yes |
| crc-catalog | 2.5.0 | MIT OR Apache-2.0 | yes |
| critical-section | 1.2.0 | MIT OR Apache-2.0 | yes |
| crypto-common | 0.1.7 | MIT OR Apache-2.0 | yes |
| crypto-common | 0.2.2 | MIT OR Apache-2.0 | yes |
| ctr | 0.9.2 | MIT OR Apache-2.0 | yes |
| ctutils | 0.4.9 | Apache-2.0 OR MIT | yes |
| curve25519-dalek | 5.1.0 | BSD-3-Clause | yes |
| curve25519-dalek-derive | 0.1.1 | MIT/Apache-2.0 | yes |
| data-encoding | 2.11.1 | MIT | yes |
| data-encoding-macro | 0.1.21 | MIT | yes |
| data-encoding-macro-internal | 0.1.19 | MIT | yes |
| der | 0.8.3 | Apache-2.0 OR MIT | yes |
| deranged | 0.5.9 | MIT OR Apache-2.0 | no |
| derive_more | 2.1.1 | MIT | yes |
| derive_more-impl | 2.1.1 | MIT | yes |
| diatomic-waker | 0.2.3 | MIT OR Apache-2.0 | yes |
| digest | 0.10.7 | MIT OR Apache-2.0 | yes |
| digest | 0.11.3 | MIT OR Apache-2.0 | yes |
| dispatch2 | 0.3.1 | Zlib OR Apache-2.0 OR MIT | no |
| displaydoc | 0.2.7 | MIT OR Apache-2.0 | yes |
| dlopen2 | 0.8.2 | MIT | no |
| dyn-clone | 1.0.20 | MIT OR Apache-2.0 | yes |
| ed25519 | 3.0.0 | Apache-2.0 OR MIT | yes |
| ed25519-dalek | 3.0.0 | BSD-3-Clause | yes |
| embedded-io | 0.4.0 | MIT OR Apache-2.0 | no |
| embedded-io | 0.6.1 | MIT OR Apache-2.0 | no |
| enum-assoc | 1.4.2 | MIT OR Apache-2.0 | yes |
| equivalent | 1.0.3 | Apache-2.0 OR MIT | yes |
| errno | 0.3.15 | MIT OR Apache-2.0 | no |
| fastrand | 2.5.0 | Apache-2.0 OR MIT | yes |
| fiat-crypto | 0.3.0 | MIT OR Apache-2.0 OR BSD-1-Clause | no |
| find-msvc-tools | 0.1.17 | MIT OR Apache-2.0 | yes |
| fixedbitset | 0.5.9 | MIT OR Apache-2.0 | yes |
| fnv | 1.0.7 | Apache-2.0 / MIT | yes |
| foldhash | 0.2.0 | Zlib | yes |
| form_urlencoded | 1.2.3 | MIT OR Apache-2.0 | yes |
| futures | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-buffered | 0.2.14 | MIT | yes |
| futures-channel | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-core | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-executor | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-io | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-lite | 2.7.0 | Apache-2.0 OR MIT | yes |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-sink | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-task | 0.3.34 | MIT OR Apache-2.0 | yes |
| futures-util | 0.3.34 | MIT OR Apache-2.0 | yes |
| generator | 0.8.13 | MIT/Apache-2.0 | no |
| generic-array | 0.14.7 | MIT | yes |
| getrandom | 0.2.17 | MIT OR Apache-2.0 | yes |
| getrandom | 0.3.4 | MIT OR Apache-2.0 | yes |
| getrandom | 0.4.4 | MIT OR Apache-2.0 | yes |
| ghash | 0.5.1 | Apache-2.0 OR MIT | yes |
| gloo-timers | 0.4.1 | MIT OR Apache-2.0 | no |
| h2 | 0.4.21 | MIT | yes |
| hashbrown | 0.17.2 | MIT OR Apache-2.0 | yes |
| heck | 0.5.0 | MIT OR Apache-2.0 | yes |
| hickory-proto | 0.26.4 | MIT OR Apache-2.0 | yes |
| http | 1.6.0 | MIT OR Apache-2.0 | yes |
| http-body | 1.1.0 | MIT | yes |
| http-body-util | 0.1.5 | MIT | yes |
| httparse | 1.10.1 | MIT OR Apache-2.0 | yes |
| httpdate | 1.0.3 | MIT OR Apache-2.0 | yes |
| hybrid-array | 0.4.15 | MIT OR Apache-2.0 | yes |
| hyper | 1.13.1 | MIT | yes |
| hyper-rustls | 0.27.10 | Apache-2.0 OR ISC OR MIT | yes |
| hyper-util | 0.1.21 | MIT | yes |
| iana-time-zone | 0.1.65 | MIT OR Apache-2.0 | no |
| iana-time-zone-haiku | 0.1.2 | MIT OR Apache-2.0 | no |
| icu_collections | 2.4.0 | Unicode-3.0 | yes |
| icu_locale_core | 2.4.0 | Unicode-3.0 | yes |
| icu_normalizer | 2.4.0 | Unicode-3.0 | yes |
| icu_normalizer_data | 2.4.0 | Unicode-3.0 | yes |
| icu_properties | 2.4.0 | Unicode-3.0 | yes |
| icu_properties_data | 2.4.0 | Unicode-3.0 | yes |
| icu_provider | 2.4.0 | Unicode-3.0 | yes |
| identity-hash | 0.1.0 | Apache-2.0 OR MIT | yes |
| idna | 1.1.0 | MIT OR Apache-2.0 | yes |
| idna_adapter | 1.2.2 | Apache-2.0 OR MIT | yes |
| if-addrs | 0.16.0 | MIT OR BSD-3-Clause | yes |
| igd-next | 0.18.0 | MIT | yes |
| indexmap | 2.14.2 | Apache-2.0 OR MIT | yes |
| inout | 0.1.4 | MIT OR Apache-2.0 | yes |
| ipconfig | 0.3.4 | MIT/Apache-2.0 | yes |
| ipnet | 2.12.3 | MIT OR Apache-2.0 | yes |
| iroh | 1.6.0 | MIT OR Apache-2.0 | yes |
| iroh-base | 1.6.0 | MIT OR Apache-2.0 | yes |
| iroh-dns | 1.6.0 | MIT OR Apache-2.0 | yes |
| iroh-mainline-address-lookup | 0.6.1 | MIT OR Apache-2.0 | yes |
| iroh-mdns-address-lookup | 0.6.1 | MIT OR Apache-2.0 | yes |
| iroh-metrics | 1.0.3 | MIT OR Apache-2.0 | yes |
| iroh-metrics-derive | 1.0.1 | MIT OR Apache-2.0 | yes |
| iroh-relay | 1.6.0 | MIT OR Apache-2.0 | yes |
| itoa | 1.0.19 | MIT OR Apache-2.0 | yes |
| jni | 0.21.1 | MIT/Apache-2.0 | no |
| jni | 0.22.4 | MIT OR Apache-2.0 | no |
| jni-macros | 0.22.4 | MIT OR Apache-2.0 | no |
| jni-sys | 0.3.1 | MIT OR Apache-2.0 | no |
| jni-sys | 0.4.1 | MIT OR Apache-2.0 | no |
| jni-sys-macros | 0.4.1 | MIT OR Apache-2.0 | no |
| js-sys | 0.3.107 | MIT OR Apache-2.0 | no |
| lazy_static | 1.5.1 | MIT OR Apache-2.0 | no |
| libc | 0.2.191 | MIT OR Apache-2.0 | yes |
| litemap | 0.8.3 | Unicode-3.0 | yes |
| lock_api | 0.4.14 | MIT OR Apache-2.0 | yes |
| log | 0.4.35 | MIT OR Apache-2.0 | yes |
| loom | 0.7.3 | MIT | no |
| lru | 0.18.5 | MIT | yes |
| lru | 0.19.2 | MIT | yes |
| lru-slab | 0.1.3 | MIT OR Apache-2.0 OR Zlib | yes |
| mac-addr | 0.3.0 | MIT | yes |
| matchers | 0.2.0 | MIT | no |
| memchr | 2.8.4 | Unlicense OR MIT | yes |
| mio | 1.2.5 | MIT | yes |
| n0-dns-resolver | 0.1.2 | MIT OR Apache-2.0 | yes |
| n0-error | 1.0.3 | MIT OR Apache-2.0 | yes |
| n0-error-macros | 1.0.3 | MIT OR Apache-2.0 | yes |
| n0-future | 0.3.2 | MIT OR Apache-2.0 | yes |
| n0-mainline | 0.7.2 | MIT OR Apache-2.0 | yes |
| n0-watcher | 1.0.1 | MIT OR Apache-2.0 | yes |
| ndk-context | 0.1.1 | MIT OR Apache-2.0 | no |
| netdev | 0.48.1 | MIT | yes |
| netlink-packet-core | 0.9.0 | MIT | no |
| netlink-packet-route | 0.33.0 | MIT | no |
| netlink-proto | 0.13.0 | MIT | no |
| netlink-sys | 0.9.0 | MIT | no |
| netwatch | 0.20.3 | MIT OR Apache-2.0 | yes |
| noq | 1.6.0 | MIT OR Apache-2.0 | yes |
| noq-proto | 1.6.0 | MIT OR Apache-2.0 | yes |
| noq-udp | 1.6.0 | MIT OR Apache-2.0 | yes |
| nu-ansi-term | 0.50.3 | MIT | no |
| num-conv | 0.2.2 | MIT OR Apache-2.0 | no |
| num-traits | 0.2.19 | MIT OR Apache-2.0 | yes |
| num_enum | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | yes |
| num_enum_derive | 0.7.6 | BSD-3-Clause OR MIT OR Apache-2.0 | yes |
| objc2 | 0.6.5 | MIT | no |
| objc2-core-foundation | 0.3.2 | Zlib OR Apache-2.0 OR MIT | no |
| objc2-encode | 4.1.0 | MIT | no |
| objc2-security | 0.3.2 | Zlib OR Apache-2.0 OR MIT | no |
| objc2-system-configuration | 0.3.2 | Zlib OR Apache-2.0 OR MIT | no |
| once_cell | 1.21.4 | MIT OR Apache-2.0 | yes |
| opaque-debug | 0.3.1 | MIT OR Apache-2.0 | yes |
| openssl-probe | 0.2.2 | MIT OR Apache-2.0 | no |
| papaya | 0.2.5 | MIT | yes |
| parking | 2.2.1 | Apache-2.0 OR MIT | yes |
| parking_lot | 0.12.5 | MIT OR Apache-2.0 | yes |
| parking_lot_core | 0.9.12 | MIT OR Apache-2.0 | yes |
| password-hash | 0.5.0 | MIT OR Apache-2.0 | yes |
| pem-rfc7468 | 1.0.0 | Apache-2.0 OR MIT | yes |
| percent-encoding | 2.3.2 | MIT OR Apache-2.0 | yes |
| pharos | 0.5.3 | Unlicense | no |
| pin-project | 1.2.0 | Apache-2.0 OR MIT | yes |
| pin-project-internal | 1.2.0 | Apache-2.0 OR MIT | yes |
| pin-project-lite | 0.2.19 | Apache-2.0 OR MIT | yes |
| pkcs8 | 0.11.0 | Apache-2.0 OR MIT | yes |
| plist | 1.10.5 | MIT | no |
| poly1305 | 0.8.0 | Apache-2.0 OR MIT | yes |
| polyval | 0.6.2 | Apache-2.0 OR MIT | yes |
| portable-atomic | 1.15.0 | Apache-2.0 OR MIT | yes |
| portmapper | 0.20.3 | MIT OR Apache-2.0 | yes |
| postcard | 1.2.0 | MIT OR Apache-2.0 | yes |
| postcard-derive | 0.2.3 | MIT OR Apache-2.0 | yes |
| potential_utf | 0.1.6 | Unicode-3.0 | yes |
| powerfmt | 0.2.1 | MIT OR Apache-2.0 | no |
| proc-macro-crate | 3.5.0 | MIT OR Apache-2.0 | yes |
| proc-macro2 | 1.0.107 | MIT OR Apache-2.0 | yes |
| quick-xml | 0.42.0 | MIT | no |
| quote | 1.0.47 | MIT OR Apache-2.0 | yes |
| r-efi | 5.3.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | no |
| r-efi | 7.2.0 | MIT OR Apache-2.0 OR LGPL-2.1-or-later | no |
| rand | 0.10.4 | MIT OR Apache-2.0 | yes |
| rand_core | 0.10.1 | MIT OR Apache-2.0 | yes |
| rand_core | 0.6.4 | MIT OR Apache-2.0 | yes |
| rand_pcg | 0.10.3 | MIT OR Apache-2.0 | yes |
| redox_syscall | 0.5.18 | MIT | no |
| regex-automata | 0.4.19 | MIT OR Apache-2.0 | no |
| regex-syntax | 0.8.12 | MIT OR Apache-2.0 | no |
| reqwest | 0.13.5 | MIT OR Apache-2.0 | yes |
| ring | 0.17.14 | Apache-2.0 AND ISC | yes |
| rustc-hash | 2.1.4 | Apache-2.0 OR MIT | yes |
| rustc_version | 0.4.1 | MIT OR Apache-2.0 | yes |
| rustls | 0.23.48 | Apache-2.0 OR ISC OR MIT | yes |
| rustls-native-certs | 0.8.5 | Apache-2.0 OR ISC OR MIT | no |
| rustls-pki-types | 1.16.0 | MIT OR Apache-2.0 | yes |
| rustls-platform-verifier | 0.7.1 | MIT OR Apache-2.0 | yes |
| rustls-platform-verifier-android | 0.2.0 | MIT OR Apache-2.0 | no |
| rustls-webpki | 0.103.17 | ISC | yes |
| rustversion | 1.0.23 | MIT OR Apache-2.0 | yes |
| ryu | 1.0.23 | Apache-2.0 OR BSL-1.0 | yes |
| same-file | 1.0.6 | Unlicense/MIT | no |
| schannel | 0.1.31 | MIT | no |
| scoped-tls | 1.0.1 | MIT/Apache-2.0 | no |
| scopeguard | 1.2.0 | MIT OR Apache-2.0 | yes |
| security-framework | 3.7.0 | MIT OR Apache-2.0 | no |
| security-framework-sys | 2.17.0 | MIT OR Apache-2.0 | no |
| seize | 0.5.1 | MIT | yes |
| semver | 1.0.28 | MIT OR Apache-2.0 | yes |
| send_wrapper | 0.6.0 | MIT/Apache-2.0 | no |
| serde | 1.0.230 | MIT OR Apache-2.0 | yes |
| serde_bencode | 0.2.4 | MIT | yes |
| serde_bytes | 0.11.19 | MIT OR Apache-2.0 | yes |
| serde_core | 1.0.230 | MIT OR Apache-2.0 | yes |
| serde_derive | 1.0.230 | MIT OR Apache-2.0 | yes |
| serdect | 0.4.3 | Apache-2.0 OR MIT | yes |
| sha1_smol | 1.0.1 | BSD-3-Clause | yes |
| sha2 | 0.11.3 | MIT OR Apache-2.0 | yes |
| sharded-slab | 0.1.7 | MIT | no |
| shlex | 2.0.1 | MIT OR Apache-2.0 | yes |
| signal-hook-registry | 1.4.9 | MIT OR Apache-2.0 | no |
| signature | 3.0.0 | Apache-2.0 OR MIT | yes |
| simd_cesu8 | 1.2.1 | Apache-2.0 OR MIT | no |
| simdutf8 | 0.1.5 | MIT OR Apache-2.0 | yes |
| simple-dns | 0.13.1 | MIT | yes |
| slab | 0.4.12 | MIT | yes |
| slotmap | 1.1.1 | Zlib | yes |
| smallvec | 1.16.6 | MIT OR Apache-2.0 | yes |
| smol_str | 0.1.24 | MIT OR Apache-2.0 | yes |
| socket2 | 0.6.5 | MIT OR Apache-2.0 | yes |
| spez | 0.1.2 | BSD-2-Clause | yes |
| spin | 0.10.1 | MIT | yes |
| spki | 0.8.1 | Apache-2.0 OR MIT | yes |
| stable_deref_trait | 1.2.1 | MIT OR Apache-2.0 | yes |
| strum | 0.28.0 | MIT | yes |
| strum_macros | 0.28.0 | MIT | yes |
| subtle | 2.6.1 | BSD-3-Clause | yes |
| swarm-discovery | 0.6.6 | Apache-2.0 | yes |
| syn | 2.0.119 | MIT OR Apache-2.0 | yes |
| syn | 3.0.10 | MIT OR Apache-2.0 | yes |
| sync_wrapper | 1.0.3 | Apache-2.0 | yes |
| synstructure | 0.14.0 | MIT | yes |
| system-configuration | 0.8.0 | MIT OR Apache-2.0 | no |
| system-configuration-sys | 0.6.0 | MIT OR Apache-2.0 | no |
| thiserror | 1.0.69 | MIT OR Apache-2.0 | no |
| thiserror | 2.0.21 | MIT OR Apache-2.0 | yes |
| thiserror-impl | 1.0.69 | MIT OR Apache-2.0 | no |
| thiserror-impl | 2.0.21 | MIT OR Apache-2.0 | yes |
| thread_local | 1.1.10 | MIT OR Apache-2.0 | no |
| time | 0.3.55 | MIT OR Apache-2.0 | no |
| time-core | 0.1.9 | MIT OR Apache-2.0 | no |
| time-macros | 0.2.32 | MIT OR Apache-2.0 | no |
| tinystr | 0.8.5 | Unicode-3.0 | yes |
| tinyvec | 1.13.3 | Zlib OR Apache-2.0 OR MIT | yes |
| tokio | 1.54.1 | MIT | yes |
| tokio-macros | 2.7.2 | MIT | yes |
| tokio-rustls | 0.26.6 | MIT OR Apache-2.0 | yes |
| tokio-stream | 0.1.19 | MIT | yes |
| tokio-util | 0.7.20 | MIT | yes |
| tokio-websockets | 0.13.3 | MIT | yes |
| toml_datetime | 1.1.3+spec-1.1.0 | MIT OR Apache-2.0 | yes |
| toml_edit | 0.25.21+spec-1.1.0 | MIT OR Apache-2.0 | yes |
| toml_parser | 1.1.7+spec-1.1.0 | MIT OR Apache-2.0 | yes |
| tower | 0.5.3 | MIT | yes |
| tower-http | 0.6.11 | MIT | yes |
| tower-layer | 0.3.3 | MIT | yes |
| tower-service | 0.3.3 | MIT | yes |
| tracing | 0.1.44 | MIT | yes |
| tracing-attributes | 0.1.31 | MIT | yes |
| tracing-core | 0.1.36 | MIT | yes |
| tracing-log | 0.2.0 | MIT | no |
| tracing-subscriber | 0.3.23 | MIT | no |
| try-lock | 0.2.5 | MIT | yes |
| typenum | 1.20.1 | MIT OR Apache-2.0 | yes |
| unicode-ident | 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | yes |
| unicode-segmentation | 1.14.0 | MIT OR Apache-2.0 | yes |
| unicode-xid | 0.2.6 | MIT OR Apache-2.0 | yes |
| universal-hash | 0.5.1 | MIT OR Apache-2.0 | yes |
| untrusted | 0.9.0 | ISC | yes |
| url | 2.5.9 | MIT OR Apache-2.0 | yes |
| utf8_iter | 1.1.0 | Apache-2.0 OR MIT | yes |
| utf_types | 1.0.0 | Apache-2.0 OR MIT | yes |
| valuable | 0.1.1 | MIT | no |
| version_check | 0.9.5 | MIT/Apache-2.0 | yes |
| walkdir | 2.5.1 | Unlicense/MIT | no |
| want | 0.3.2 | MIT | yes |
| wasi | 0.11.1+wasi-snapshot-preview1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | no |
| wasip2 | 1.0.4+wasi-0.2.12 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | no |
| wasm-bindgen | 0.2.130 | MIT OR Apache-2.0 | no |
| wasm-bindgen-futures | 0.4.80 | MIT OR Apache-2.0 | no |
| wasm-bindgen-macro | 0.2.130 | MIT OR Apache-2.0 | no |
| wasm-bindgen-macro-support | 0.2.130 | MIT OR Apache-2.0 | no |
| wasm-bindgen-shared | 0.2.130 | MIT OR Apache-2.0 | no |
| wasm-streams | 0.5.0 | MIT OR Apache-2.0 | no |
| web-sys | 0.3.107 | MIT OR Apache-2.0 | no |
| web-time | 1.1.0 | MIT OR Apache-2.0 | no |
| webpki-root-certs | 1.0.12 | CDLA-Permissive-2.0 | no |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 | yes |
| widestring | 1.2.1 | MIT OR Apache-2.0 | yes |
| winapi | 0.3.9 | MIT/Apache-2.0 | no |
| winapi-i686-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | no |
| winapi-util | 0.1.11 | Unlicense OR MIT | no |
| winapi-x86_64-pc-windows-gnu | 0.4.0 | MIT/Apache-2.0 | no |
| windows | 0.62.2 | MIT OR Apache-2.0 | yes |
| windows-collections | 0.3.2 | MIT OR Apache-2.0 | yes |
| windows-core | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-core | 0.62.2 | MIT OR Apache-2.0 | yes |
| windows-future | 0.3.2 | MIT OR Apache-2.0 | yes |
| windows-implement | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-implement | 0.60.2 | MIT OR Apache-2.0 | yes |
| windows-interface | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-interface | 0.59.3 | MIT OR Apache-2.0 | yes |
| windows-link | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-link | 0.2.1 | MIT OR Apache-2.0 | yes |
| windows-numerics | 0.3.1 | MIT OR Apache-2.0 | yes |
| windows-registry | 0.6.1 | MIT OR Apache-2.0 | yes |
| windows-result | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-result | 0.4.1 | MIT OR Apache-2.0 | yes |
| windows-strings | 0.100.0 | MIT OR Apache-2.0 | no |
| windows-strings | 0.5.1 | MIT OR Apache-2.0 | yes |
| windows-sys | 0.45.0 | MIT OR Apache-2.0 | no |
| windows-sys | 0.52.0 | MIT OR Apache-2.0 | no |
| windows-sys | 0.61.2 | MIT OR Apache-2.0 | yes |
| windows-targets | 0.42.2 | MIT OR Apache-2.0 | no |
| windows-targets | 0.52.6 | MIT OR Apache-2.0 | no |
| windows-threading | 0.2.1 | MIT OR Apache-2.0 | yes |
| windows_aarch64_gnullvm | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_aarch64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_aarch64_msvc | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_aarch64_msvc | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_i686_gnu | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_i686_gnu | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_i686_gnullvm | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_i686_msvc | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_i686_msvc | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_x86_64_gnu | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_x86_64_gnu | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_x86_64_gnullvm | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_x86_64_gnullvm | 0.52.6 | MIT OR Apache-2.0 | no |
| windows_x86_64_msvc | 0.42.2 | MIT OR Apache-2.0 | no |
| windows_x86_64_msvc | 0.52.6 | MIT OR Apache-2.0 | no |
| winnow | 1.0.5 | MIT | yes |
| wit-bindgen | 0.57.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | no |
| wmi | 0.18.4 | MIT OR Apache-2.0 | yes |
| writeable | 0.6.4 | Unicode-3.0 | yes |
| ws_stream_wasm | 0.7.5 | Unlicense | no |
| xml-rs | 0.8.29 | MIT | yes |
| xmltree | 0.10.3 | MIT | yes |
| yoke | 0.8.4 | Unicode-3.0 | yes |
| yoke-derive | 0.8.4 | Unicode-3.0 | yes |
| zerocopy | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | no |
| zerocopy-derive | 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | no |
| zerofrom | 0.1.8 | Unicode-3.0 | yes |
| zerofrom-derive | 0.1.8 | Unicode-3.0 | yes |
| zeroize | 1.9.2 | Apache-2.0 OR MIT | yes |
| zeroize_derive | 1.5.0 | Apache-2.0 OR MIT | yes |
| zerotrie | 0.2.5 | Unicode-3.0 | yes |
| zerovec | 0.11.9 | Unicode-3.0 | yes |
| zerovec-derive | 0.11.7 | Unicode-3.0 | yes |

## Licences outside MIT, Apache-2.0, BSD, ISC, Zlib, Unicode and MPL-2.0

Read the chain right to left: the last crate is the direct dependency of this project.

| Crate | Version | Licence | Pulled in by | Compiled for the DLL |
|---|---|---|---|---|
| async_io_stream | 0.3.3 | Unlicense | async_io_stream < ws_stream_wasm < iroh-relay < iroh | no |
| pharos | 0.5.3 | Unlicense | pharos < ws_stream_wasm < iroh-relay < iroh | no |
| webpki-root-certs | 1.0.12 | CDLA-Permissive-2.0 | webpki-root-certs < rustls-platform-verifier < reqwest < iroh | no |
| webpki-roots | 1.0.12 | CDLA-Permissive-2.0 | webpki-roots < iroh-relay < iroh | yes |
| ws_stream_wasm | 0.7.5 | Unlicense | ws_stream_wasm < iroh-relay < iroh | no |

## Notes on the crates above

- `webpki-roots` is the only one compiled into the DLL. It carries Mozilla's list of root
  certificates (data, not code) under the Community Data License Agreement, Permissive 2.0, which
  asks that its text go along when the data is shared. The text is in the crate's source package
  (`LICENSE`) and at <https://cdla.dev/permissive-2-0/>. iroh's relay client uses the list to check
  relay servers' TLS certificates.
- `webpki-root-certs` (CDLA-Permissive-2.0) and `ws_stream_wasm`, `pharos`, `async_io_stream`
  (Unlicense, a public domain dedication) are in the lock file only: they belong to other targets
  (WebAssembly, other systems) and are not compiled for Windows.
