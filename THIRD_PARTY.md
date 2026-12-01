# Third-party code and sources

Every crate and every public source that shaped the code: name, URL, licence, and what it's used for.

## Crates

Direct dependencies only, pinned in `Cargo.toml`. Each was at least two weeks old when it was picked.

| Name | URL | Licence | Used for |
|---|---|---|---|
| axum 0.8.9 | https://crates.io/crates/axum | MIT | The local viewer server, and the fake Blockscout and JSON-RPC servers in tests |
| getrandom 0.4.3 | https://crates.io/crates/getrandom | MIT OR Apache-2.0 | Randomness from the OS for the testnet key |
| hex 0.4.3 | https://crates.io/crates/hex | MIT OR Apache-2.0 | Hex encoding of hashes, addresses and calldata |
| k256 0.14.0 | https://crates.io/crates/k256 | Apache-2.0 OR MIT | secp256k1 signing (RFC 6979, low-S) and public-key recovery |
| reqwest 0.13.5 | https://crates.io/crates/reqwest | MIT OR Apache-2.0 | HTTP to Blockscout and JSON-RPC endpoints |
| rustls 0.23.46 | https://crates.io/crates/rustls | Apache-2.0 OR ISC OR MIT | TLS for reqwest, with the ring provider (no OpenSSL) |
| serde 1.0.229 | https://crates.io/crates/serde | MIT OR Apache-2.0 | Reading and writing JSON |
| serde_json 1.0.154 | https://crates.io/crates/serde_json | MIT OR Apache-2.0 | JSON values, string escaping and (through Ryu) the digits of numbers for canonical JSON. Its `float_roundtrip` feature reads decimals back to the same double |
| sha2 0.11.1 | https://crates.io/crates/sha2 | MIT OR Apache-2.0 | SHA-512, which names every version (CNSA 2.0) |
| sha3 0.12.0 | https://crates.io/crates/sha3 | MIT OR Apache-2.0 | keccak-256 where Ethereum requires it: addresses, transaction hashes, EIP-55 |
| tokio 1.54.1 | https://crates.io/crates/tokio | MIT | The async runtime under axum and reqwest |

## Sources

| Name | URL | Licence | Used for |
|---|---|---|---|
| Blockscout API v2 | https://eth.blockscout.com/api-docs | Public API | Token info, holders and transfers on Ethereum (read-only) |
| PublicNode (Allnodes), Base RPC | https://base-rpc.publicnode.com | Public API, free, no key | Base Transfer logs, balances, code and block times (read-only); tried first |
| 1RPC (Automata), Base RPC | https://1rpc.io/base | Public API, free, no key | The same, when PublicNode doesn't answer |
| Base Sepolia public RPC | https://sepolia.base.org | Public API | Publishing, fetching and verifying on the test network |
| FIPS 180-4, Secure Hash Standard (SHA-512), and FIPS 180-2's examples | https://csrc.nist.gov/pubs/fips/180-4/upd1/final | US government work | Version names, and the `abc` and empty-string vectors in `canon.rs` |
| NSA CNSA 2.0 | https://en.wikipedia.org/wiki/Commercial_National_Security_Algorithm_Suite | Public | Why SHA-512, and the plan for vaults (AES-256-GCM, ML-KEM-1024, ML-DSA-87) |
| EIP-55, mixed-case checksum addresses | https://eips.ethereum.org/EIPS/eip-55 | CC0 | The checksum and its test vectors |
| EIP-155, replay protection | https://eips.ethereum.org/EIPS/eip-155 | CC0 | Its worked example tests RLP, keccak and RFC 6979 signing (`tx.rs`) |
| EIP-1559 and EIP-2718, typed fee-market transactions | https://eips.ethereum.org/EIPS/eip-1559 | CC0 | The transaction Mycylic signs: `0x02 ‖ rlp([...])` |
| EIP-2, low-S signatures | https://eips.ethereum.org/EIPS/eip-2 | CC0 | Refusing malleable high-S signatures |
| RLP, ethereum.org | https://ethereum.org/developers/docs/data-structures-and-encoding/rlp | MIT | The encoding rules and their examples, as tests (`rlp.rs`) |
| RFC 6979, deterministic ECDSA | https://www.rfc-editor.org/rfc/rfc6979 | IETF Trust | Why signatures match published vectors byte for byte |
| Trust Wallet wallet-core, `TestEthereumTransactionSigner.kt` (commit 1e34cc2) | https://github.com/trustwallet/wallet-core | Apache-2.0 | One EIP-1559 signing vector: a public test key and its exact signed transaction |
| go-ethereum, `docs/_clef/apis.md` (commit 19d3f49) | https://github.com/ethereum/go-ethereum | LGPL-3.0 | One signed EIP-1559 transaction and its sender, for recovery |
| Base docs, Throughput and Limits | https://docs.base.org/specifications/transactions/throughput-and-limits | Docs | The 2^24 gas cap per transaction (EIP-7825, on Base Sepolia since 20 Apr 2026) that bounds a chunk |
| EIP-7623, calldata floor cost | https://eips.ethereum.org/EIPS/eip-7623 | CC0 | `intrinsic_gas` in `anchor.rs` |
| go-ethereum legacypool `txMaxSize` (128 KiB) | https://github.com/ethereum/go-ethereum/blob/master/core/txpool/legacypool/legacypool.go | LGPL-3.0 | Why a chunk stays near 100 kB |
| d3-force (Mike Bostock) | https://github.com/d3/d3-force | ISC | The viewer's layout follows its scheme (velocity Verlet, Barnes–Hut many-body with θ² = 0.81, link strength 1/min degree, collision); re-implemented, no code copied |
| d3-interpolate `interpolateZoom` | https://github.com/d3/d3-interpolate | ISC | The form of the camera's zoom-and-pan path |
| van Wijk and Nuij, "Smooth and efficient zooming and panning" (InfoVis 2003) | https://doi.org/10.1109/INFVIS.2003.1249004 | Paper | The camera's flight path, ρ = √2 |
| markets-tree viewer (the owner's own) | `~/Workspaces/Home/markets-tree/viewer/app.js` | The owner's | The camera, pointer and wheel handling, pick by distance, arrow-key steps and the history trail, adapted; none of its data |
| Playwright `headless_shell` | https://playwright.dev | Apache-2.0 | Tests only: the viewer is driven headless, with no window (`tests/it/viewer.rs`) |
| Howard Hinnant, chrono-compatible date algorithms | https://howardhinnant.github.io/date_algorithms.html | Public domain | `days_from_civil` and `civil_from_days` in `src/time.rs` |
| RFC 3339 | https://www.rfc-editor.org/rfc/rfc3339 | IETF Trust | The time format in versions |
| RFC 8785, JSON Canonicalization Scheme | https://www.rfc-editor.org/rfc/rfc8785 | IETF Trust | Canonical JSON's key order (UTF-16 code units), escapes and numbers. Its §3.2.2.2 and §3.2.3 examples and Appendix B's number samples are tests in `canon.rs` |
| ECMA-262, Number::toString | https://tc39.es/ecma262/#sec-numeric-types-number-tostring | Ecma International | How canonical JSON writes a number (`es_number` in `canon.rs`), as RFC 8785 §3.2.2.3 requires. Checked once against V8 (Node 26, `String(x)`) for 623,499 doubles, none differing |
| Ryu (Ulf Adams, PLDI 2018), the `ryu` crate under serde_json | https://github.com/dtolnay/ryu | Apache-2.0 OR BSL-1.0 | The shortest digits of a double, ties to even, which `es_number` lays out. It isn't a direct dependency |
| JSON Graph Format, version 2 (jsongraph/json-graph-specification) | https://github.com/jsongraph/json-graph-specification | MIT | What `import jgf` reads: the v2 schema's graph, node and edge fields (`json-graph-schema_v2.json`). No code copied |
| OCI image spec, digests | https://github.com/opencontainers/image-spec/blob/main/descriptor.md#digests | Apache-2.0 | The `sha512:<hex>` form of outside names, as Irie writes them |
| Irie, `docs/proposals/zen.md` §4 and §9 (the owner's own) | https://github.com/irie-people/irie/blob/main/docs/proposals/zen.md | Apache-2.0 | The `irie-zen/1` export that `import irie-zen` reads, and `irie ctl zen export` and `log --json`; no code copied |
