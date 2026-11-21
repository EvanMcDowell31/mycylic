# M1: token graphs that live on-chain

**Goal:** name a token, see its holder and transfer graph, put that graph on a chain, and rebuild it from the chain alone.

## Where M1 stands (2026-11-21)

- **Built and tested:** every command below works. 50 unit and 12 integration tests pass with clippy `-D warnings` clean. The tests run against a fake Blockscout and a strict fake node, and include the viewer driven headless at desktop and phone sizes.
- **Live:**
  - `mycylic token eth 0x1f98…F984` graphed UNI from Blockscout: 274 nodes, 294 edges and 102,415 bytes, so two chunks. The viewer showed it, checked headless.
  - **The repo's own store:** UNI is in `.mycylic/` (gitignored) as `eth-uni`, regraphed after the switch to SHA-512 names: `0xae8d62af…aaa7f43a`, 236 nodes, 264 edges.
  - `mycylic token base 0x9401…8631` graphed AERO from PublicNode (100 transfers: 46 nodes, 50 edges) in 8 s.
- **Publish against the real Base Sepolia node:** it ran as far as the balance check: chain id, nonce, fees, a gas estimate per chunk, and signing. It stopped there because the key holds no test ETH yet, and nothing was sent.
- **Waits on the owner:**
  - Test ETH for `0xa692FFF5f2AdFEAC7A855320d6C529683ba1E305`. Once it's there, `publish` then `fetch` on Base Sepolia completes done-when 2.


## Commands

| Command | What it does |
|---|---|
| `mycylic token <chain> <address> [--transfers N] [--holders N] [--name REF]` | `chain` is `eth` or `base`. Ethereum comes from Blockscout; Base from PublicNode, then 1RPC. Fetches the token, its holders and its latest N transfers (defaults 500 and 50). Builds the graph, saves a version whose parent is the ref's last one, and moves the ref and `HEAD`. The ref defaults to `<chain>-<symbol>`, such as `eth-uni`. |
| `mycylic log [<ref>]` | Versions, newest first: hash, time, node and edge counts, what it graphs, the parent, and each on-chain anchor with its explorer link. |
| `mycylic view [<ref>] [--out FILE.html] [--port N]` | Serves the viewer on `127.0.0.1:6929`. Each load reads the ref again, so a new `token` run shows on reload, and `/v/<hash>` shows any version. `--out` writes one self-contained page instead. |
| `mycylic publish [<ref>] [--network base-sepolia] [--hash-only] [--again]` | Puts the version on-chain and records the transactions beside it. It skips a version already published in that mode unless you pass `--again`. |
| `mycylic fetch <tx-hash> [--network base-sepolia] [--name REF]` | Rebuilds a version from chain data alone, checks its hash, and saves it. For a hash-only anchor, it confirms the hash when the store holds that version. |
| `mycylic verify [<ref>]` | Re-reads every recorded anchor. Each must carry this version byte for byte, and every one of its transactions must have succeeded. |
| `mycylic address` | Prints the testnet address, making the key on first use (`~/.config/mycylic/testnet.key`, mode 0600, folder 0700). |

- A `<ref>` is a ref name, a full hash, or `0x` with at least six hex digits.
- Without one, a command uses `HEAD`.
- `--api URL` and `--rpc URL` point a command at another endpoint or a test fake.

## Graph format, version 2

- **A version** is canonical JSON: `{"created","edges","format":"mycylic/2","nodes","parent","source"}`.
  - The writer itself sorts keys by their bytes at every depth, so the order holds even if a crate turns on serde_json's `preserve_order`. There's no whitespace, and integers are the only numbers (floats are refused).
  - Nodes are sorted by `id`, edges by `(from, to, kind)`, and tags within a node.
- **A node:**
  - `id`: chain-prefixed and lower case, such as `eth:0x1f98…`
  - `kind`: `address`, `contract` or `token`
  - `label`
  - `tags`: sorted explorer tag slugs, plus `scam` and, on Base, `eip-7702`
  - `balance` and `share` (basis points of supply, rounded down) appear only for holders, whose balances were fetched.
- **Labels** are only what an explorer publishes: the ENS name, else the highest-ordinal `name` tag, else a verified contract's name, else a short checksummed hash such as `0x1f98…F984`. On Base, every label is a short hash.
- **An edge** is `transfer` for each (from, to) pair, with `count`, `total` (a decimal string summed exactly), and `first` and `last` (RFC 3339, UTC, to the second).
- **Zero-value transfers are left out**, since they move nothing and are the usual tool of address poisoning. Their count goes in `source.transfers.zero`.
- **`source`** for a token: `kind: "token"`, `chain`, `api`, `token{address,name,symbol,decimals,supply}`, `holders{basis,count,total?}` and `transfers{count,zero,first_block,last_block}`.
  - `holders.basis` is `top`, the explorer's ranking.
  - On Base it's `seen`: the largest balances among the addresses in the fetched transfers.
- **The version hash** is SHA-512 of the canonical bytes, as `0x` and 128 hex digits (CNSA 2.0; checked against FIPS 180-2's vectors). A test pins one hash and checks that shuffled input gives the same bytes. Version 1 named versions by keccak-256. It was never published, and stores of it are no longer read.
- **The store:** `.mycylic/objects/<hash>.json` holds the canonical bytes and is hash-checked on every read. Beside it are `refs/<name>`, `HEAD` and `anchors/<hash>.json`, which hold what was learned after hashing.

## On-chain encoding, format 2

| offset | bytes | field |
|---|---|---|
| 0 | 4 | `MYCY` |
| 4 | 1 | format, `2` |
| 5 | 1 | flags: bit 0 is hash-only. Bit 1 is kept for outside anchors (see below) and bit 2 for compression; the rest must be 0. |
| 6 | 2 | chunk index i, big-endian, from 0 |
| 8 | 2 | chunk count n |
| 10 | 64 | version hash, SHA-512 |
| 74 | 64 | parent hash (zeros when there is none) |
| 138 | 32·(n−1) | in the last chunk only: the hashes of the transactions before it (keccak-256, as Ethereum names transactions) |
| … | … | payload: chunk i of the canonical JSON (nothing when hash-only) |

- **Chunks:** at most 100,000 payload bytes each, and at most 40 of them. The largest calldata is 101,386 bytes, under the 128 KiB that geth's and reth's pools take.
- **The head:** transaction hashes are known before sending, so the last chunk lists the others. A nonce is mined only after every nonce before it, so a mined head means every chunk is on the chain. `fetch` takes the head. Given a middle chunk, it says to use the head.
- **Compression** isn't used. UNI with 500 transfers is 102 kB, two transactions, and costs at most 0.00005 test ETH. Add it only if graphs grow.
- **The transactions:**
  - EIP-1559, from the testnet key to itself, with zero value.
  - The gas limit is 1.1 × the larger of `eth_estimateGas` and the intrinsic cost (EIP-7623's floor included), and must stay under Base's 2^24 cap per transaction (EIP-7825).
  - The fees are 2 × base fee + tip.
- **Guards:** nothing is signed unless the node reports chain id 84532. The key itself refuses to sign for any other chain, and `--network base` is refused as a mainnet.
- **Links:** Base Sepolia's chain id is 84532, its RPC is `https://sepolia.base.org`, and transactions link to `https://base-sepolia.blockscout.com/tx/<hash>`.

## Viewer

- **Where:** `src/viewer.html` is one page with the data inlined. The JSON is escaped so no label can close its `<script>`.
- **Layout:** a force layout, after d3-force: Barnes–Hut repulsion, link springs, a weak pull of holders toward the token (biggest closest) and collision. It settles once before the first paint and then stays put. Each node starts where its id hashes to, so versions look alike.
- **Hands:** from the fluid-graph-navigation skill and markets-tree.
  - A two-finger scroll pans 1:1, and a pinch or ⌘-scroll zooms about the pointer. A drag pans, and a flick glides.
  - Double-click frames a node or zooms in. Dots are picked by distance (14 px) and can be dragged.
  - Arrow keys step along the pick's transfers, and ⇧ with an arrow pans. `+`, `−` and `0` zoom and fit, Enter frames, Esc clears, `/` finds, and `?` shows the keys.
- **History:** every pick is a history step (`#n=<id>`), so ⌘[ and ⌘] walk it, and a trail shows the last few. The camera, dragged dots and the trail survive a reload through `sessionStorage`.
- **Marks:**
  - Node area follows share of supply, and edge width the log of the total moved.
  - Contracts are squares. Exchanges, the token and mint/burn addresses have their own marks, and accounts flagged as scams are dimmed.
  - Transfers bend to their right with a middle arrow, so A→B and B→A stay apart.
- **Panel:** for an account: balance, share, sent and received, the time seen, its counterparties, and an explorer link. With no pick, the overview: token facts, the largest holders, this version, its anchors and earlier versions. A badge says whether the version is on-chain.

## Tests

- **Unit:** canonical JSON and hash stability, SHA-512 (FIPS 180-2's examples), RLP (ethereum.org's examples), keccak and EIP-55 vectors, and signing (EIP-155, wallet-core, go-ethereum's Clef sample, and a malleated high-S twin). Also decimals, time, calldata layout and chunking, the store, the key's file modes, and the refusal to sign for mainnet.
- **Integration, one binary (`tests/it/`):**
  - **Fake Blockscout:** real `next_page_params` shapes, and every User-Agent checked to be `mycylic/0.1`.
  - **Fake node:** decodes every raw transaction and recovers its sender. It checks chain id, nonce, size, gas and funds, then mines it.
  - **Round trips:** publish then fetch into an empty store gives the same hash (five chunks), and hash-only works.
  - **Refusals:** a node claiming chain 8453, an empty key, and a node that lies about a chunk.
  - **Token runs:** on both chains, including a node that refuses wide log ranges and an NFT.
  - **Viewer:** served on 127.0.0.1, written with `--out`, and a self-test in `headless_shell` at two sizes. The self-test clicks, uses the keys, steps back and forward, scrolls, pinches, drags, finds, survives a reload, sweeps the whole zoom range, and requires the page to raise no errors.

## Done when

1. ✅ `mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984` (UNI) builds a graph, and the viewer shows it, checked headless.
2. ⏳ On Base Sepolia, once the owner has funded the address, `publish` and then `fetch` give the same hash. Proven against the fake node, and run against the real node up to the balance check.
3. ✅ `cargo fmt --check`, clippy with `-D warnings`, and the tests are clean. `THIRD_PARTY.md` lists every crate and source.

## After M1

- **M2:** Base mainnet, on the owner's wallet and go.
- **M3:** an Obsidian vault as a graph. It's private: kept in an encrypted vault (below), with hash-only anchors.
- **M4:** the markets-tree graph in Mycylic. Also private, in a vault, with hash-only anchors.
- **Later, opt-in:** `mycylic anchor` for an outside hash (below).
- **M5:** version control.
- **Alongside:** the clinamenco.com product page.

## Security and privacy (owner, 21 Nov 2026)

The owner asked to "absolutely max the security and privacy of the user - like post quantum hashing and encryption on vaults just the whole nine yards". The bar is the NSA's CNSA 2.0, the strictest public suite (see the post-quantum-crypto skill).

- **Never for identity, never collecting data.** Mycylic's local uses are "not for collecting identity", "local and anonymous by default", and Mycylic "will never collect any data on any users".
  - A version holds no person's name, email, account id, host name or machine serial.
  - There is no telemetry, now or later.
  - Nothing leaves the Mac unless the person runs a command that sends it, and the viewer listens on 127.0.0.1 only.
- **The token graphs are a separate thing.** They are graphs of public chain data about public addresses. The rule for them is still: no identity enrichment beyond what the chain and its explorers publish.
- **Hashing:** SHA-512 names every version (done, format 2 above).
- **Chains aren't quantum-safe.** Base's accounts and transactions are signed with secp256k1, which a quantum computer would break. So an anchor proves only that a hash existed at a time. It carries no secret, and private graphs only ever anchor hashes.

## Vaults for private graphs (M3 and M4, planned)

- **At rest:** AES-256-GCM.
  - A fresh random 96-bit nonce per record, under a per-vault data key. Rotate it well before 2^32 records.
  - Objects are stored encrypted and named by the SHA-512 of their plaintext, so the chain of versions works as it does now.
- **The data key** is wrapped by a key-encryption key in the macOS Keychain.
  - Where there's no Keychain, the key comes from a passphrase through Argon2id (RFC 9106).
  - No key ever sits beside the data in plain.
- **Sharing or syncing between devices:**
  - Hybrid X25519 + ML-KEM-1024, both shared secrets through HKDF-SHA-512 into AES-256-GCM, so a copy recorded today can't be opened later.
  - X-Wing in Apple's CryptoKit needs macOS 26, and this Mac runs 14.1.
- **Signatures:** ML-DSA-87 over each version, with a random per-install key never tied to a person.
- **Libraries (Rust):**
  - **libcrux (Cryspen):** prefer it. Its ML-KEM and ML-DSA are formally verified (hax, F*).
  - **RustCrypto `ml-dsa`:** had CVE-2026-24850 (accepted repeated hint indices), fixed in 0.1.0-rc.4.
  - **Neither** is independently audited. Pin versions and check advisories before each bump.
  - **AES-GCM:** RustCrypto `aes-gcm`, already the owner's pick in the rust-stack skill.
  - **Avoid aws-lc-rs:** it pulls cmake.
- **Open:**
  - Which crate reaches the Keychain from Rust: `security-framework`, or the `security` command.
  - Whether a hash-only anchor of a private graph should commit to SHA-512(salt ‖ version hash), with a random salt kept in the vault. A private graph built from public sources, as markets-tree is, can be guessed. Its bare hash would confirm a right guess, and a salted commitment wouldn't.

## `mycylic anchor`: an outside hash, opt-in (planned)

- **What:** `mycylic anchor <0x and 128 hex digits> [--network base-sepolia]`. It puts another tool's 64-byte hash on-chain, hash-only.
  - It uses the format 2 calldata with flags bit 0 (hash-only) and bit 1 (outside). There's no parent and no graph.
  - It records the anchor beside the hash in `.mycylic/anchors/outside/`. `fetch` then reports "anchors an outside hash" and stores nothing.
- **First user:** Irie's sidebar chain. In Irie's proposal (`docs/proposals/local-chain.md`, commit 19b733a in the Irie repo), Irie keeps its sidebar, groups and spaces as a local SHA-512 chain in an AES-256-GCM vault. With `chain.anchor` turned on (off by default), it hands its head (`irie ctl chain head`) to an anchoring tool. Irie never signs a transaction and holds no keys or funds.
- **Opt-in:** nothing is anchored unless the person runs the command or turns anchoring on. Only the hash goes out.

## Data notes (checked 2026-11-21)

- **Ethereum:** `https://eth.blockscout.com/api/v2/tokens/<address>`, `/holders` and `/transfers` answer with no key, 50 items a page, with `next_page_params`.
  - The cursor is `{value, address_hash}` for holders and `{block_number, index}` for transfers.
  - Items carry `address.hash`, `ens_domain_name`, `is_contract`, `is_scam`, `name` and `metadata.tags`, each tag with `tagType` (`name`, `generic`, `protocol`, `note`), `name`, `slug` and `ordinal`.
  - Transfers carry `from`, `to`, `total.value`, `timestamp`, `block_number`, `log_index` and `transaction_hash`.
  - Twelve paced requests for UNI took 39 s.
- **Base:**
  - `base.blockscout.com` refuses plain clients with a bot check.
  - `eth_getLogs` endpoints, measured by the concept session on USDC over 21 blocks with `mycylic/0.1`:

    | Endpoint | Result |
    |---|---|
    | `base-rpc.publicnode.com` | OK, 505 logs in 1.0 s. The default. |
    | `1rpc.io/base` | OK, 514 logs. The fallback. |
    | `base.drpc.org` | 183 logs, so it may truncate |
    | `mainnet.base.org` | 429, "request limit reached" |
    | `base.llamarpc.com` | 525 |
    | `base.meowrpc.com` | no `eth_getLogs` |
    | `base-mainnet.public.blastapi.io` | 400 |

  - `mainnet.base.org` answered `eth_getLogs` with `x-ratelimit-limit: 5;w=1` and `remaining: 0` from the very first call, and kept doing so. The budget looks shared by everyone on this network address.
  - **The client:** every endpoint must report chain 8453 before it is used. A busy one gets three tries, about 7 s, before the next is asked. `source.api` names the endpoints that answered.
- **Base Sepolia:** a UNI publish (two transactions) was estimated at no more than 0.00005055 ETH.
