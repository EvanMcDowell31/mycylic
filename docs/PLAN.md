# M1: token graphs that live on-chain

**Goal:** name a token, see its holder and transfer graph, put that graph on a chain, and rebuild it from the chain alone.

## Where M1 stands (2026-11-21)

- **Built and tested:** every command below works. 63 unit and 25 integration tests pass with clippy `-D warnings` clean. The tests run against a fake Blockscout, a strict fake node and a fake Irie, and include the viewer driven headless at desktop and phone sizes, for a token and for a zen.
- **Also built (21 Nov):** `mycylic import irie-zen`, which graphs Irie's zen, and `mycylic anchor`, which puts another tool's SHA-512 name on-chain and nothing else (both below).
- **Also built (1 Dec):** `mycylic import jgf`, which graphs a JSON Graph file and keeps all of it, and the viewer's way of walking one (below). The owner's "Local models vs Claude (1 Dec 2026)" is in the repo's store as `local-models-vs-claude-1-dec-2026`: 93 nodes, 262 edges, `0xc3d91358…cfa668d5`. Tests: 71 unit and 31 integration.
- **Also built (4 Dec):** the owner's main brain graph, `~/Documents/Brain/brain.json`, is the graph `brain` and `HEAD`, and keeps itself in step: each brain build imports it again, and a changed file becomes a new version kept as only what changed (below). Tests: 81 unit and 33 integration.
- **Also built (5 Dec):** the owner named the map Mycylic, so the brain is now the graph `mycylic`, and the model map is "the models graph", the ref `models`. `mycylic view --out FILE --public` writes a page for the web. Mycylic went public under FSL-1.1-ALv2 as v0.1.0, with the models graph as its demo (below). Tests: 81 unit and 34 integration.
- **Live:**
  - `mycylic token eth 0x1f98…F984` graphed UNI from Blockscout: 274 nodes, 294 edges and 102,415 bytes, so two chunks. The viewer showed it, checked headless.
  - **The repo's own store:** UNI is in `.mycylic/` (gitignored) as `eth-uni`, regraphed after the switch to SHA-512 names: `0xae8d62af…aaa7f43a`, 236 nodes, 264 edges.
  - `mycylic token base 0x9401…8631` graphed AERO from PublicNode (100 transfers: 46 nodes, 50 edges) in 8 s.
- **Publish against the real Base Sepolia node:** it ran as far as the balance check: chain id, nonce, fees, a gas estimate per chunk, and signing. It stopped there because the key holds no test ETH yet, and nothing was sent.
- **Waits on the owner:**
  - Test ETH for `0xa692FFF5f2AdFEAC7A855320d6C529683ba1E305`. Once it's there, `publish` then `fetch` on Base Sepolia completes done-when 2, and `mycylic anchor` can put zen's head on-chain.


## Commands

| Command | What it does |
|---|---|
| `mycylic token <chain> <address> [--transfers N] [--holders N] [--name REF]` | `chain` is `eth` or `base`. Ethereum comes from Blockscout; Base from PublicNode, then 1RPC. Fetches the token, its holders and its latest N transfers (defaults 500 and 50). Builds the graph, saves a version whose parent is the ref's last one, and moves the ref and `HEAD`. The ref defaults to `<chain>-<symbol>`, such as `eth-uni`. |
| `mycylic import irie-zen [- \| FILE] [--name REF] [--keep-head]` | Graphs Irie's zen: runs `irie ctl zen log -n 1 --json` and `irie ctl zen export`, or reads an export on stdin (`-`) or from a file. Checks every version, then saves the graph under `irie-zen` and moves `HEAD`. It stays on this Mac. |
| `mycylic import jgf <FILE \| -> [--title TEXT] [--name REF] [--keep-head]` | Graphs a JSON Graph Format (version 2) file, keeping every node's label and metadata and every edge's relation, label and metadata. The ref is the title's slug, and the title is the graph's label unless `--title` says otherwise. A changed file imported again gives the same graph a new version, kept as only what changed, and says what changed. It stays on this Mac. |
| `mycylic log [<ref>]` | Versions, newest first: hash, time, node and edge counts, what it graphs, what it changed, the parent, and each on-chain anchor with its explorer link. |
| `mycylic view [<ref>] [--out FILE.html] [--port N]` | Serves the viewer on `127.0.0.1:6929`. Each load reads the ref again, so a new `token` run shows on reload, and `/v/<hash>` shows any version. `--out` writes one self-contained page instead. |
| `mycylic publish [<ref>] [--network base-sepolia] [--hash-only] [--again]` | Puts the version on-chain and records the transactions beside it. It skips a version already published in that mode unless you pass `--again`. A private graph, such as a zen, goes only with `--hash-only`. |
| `mycylic anchor <sha512:HEX> [--network base-sepolia] [--again]` | Puts another tool's SHA-512 name on-chain, the hash and nothing else, and records it in `.mycylic/anchors/outside/`. |
| `mycylic fetch <tx-hash> [--network base-sepolia] [--name REF]` | Rebuilds a version from chain data alone, checks its hash, and saves it. For a hash-only anchor, it confirms the hash when the store holds that version. For an outside anchor, it names the hash and keeps nothing. |
| `mycylic verify [<ref> \| <sha512:HEX>]` | Re-reads every recorded anchor of a version, or of an outside hash. Each must carry it byte for byte, and every one of its transactions must have succeeded. |
| `mycylic address` | Prints the testnet address, making the key on first use (`~/.config/mycylic/testnet.key`, mode 0600, folder 0700). |

- A `<ref>` is a ref name, a full hash, or `0x` with at least six hex digits.
- Without one, a command uses `HEAD`.
- `--api URL` and `--rpc URL` point a command at another endpoint or a test fake.
- `--keep-head` makes an import leave `HEAD` alone, for an import another tool runs to keep a graph in step, such as the brain's build.

## Graph format, version 2

- **A version** is canonical JSON: `{"created","edges","format":"mycylic/2","nodes","parent","source"}`.
  - Canonical means RFC 8785 with every number within ±2^53. Keys are sorted by UTF-16 code units at every depth (byte order for every key below U+E000), with no whitespace and only the escapes JSON requires. The writer sorts keys itself, so the order holds even if a crate turns on serde_json's `preserve_order`. RFC 8785's own key-order and string examples are tests.
  - **Numbers (1 Dec):** a number is the IEEE 754 double it reads as, written as ECMAScript writes it (RFC 8785 §3.2.2.3), so `52.0` is `52` and `91.6` stays `91.6`.
    - The digits come from Ryu through serde_json: the shortest that read back, ties to even. Rust's own `{:e}` rounds a tie up, and RFC 8785's `1424953923781206.25` sample catches that.
    - Appendix B's samples are tests. V8 agreed on all of 623,499 doubles, a one-off check.
    - Past ±2^53, a double would be written as digits that read back as an integer past it, so it's refused, like any such integer.
    - serde_json's `float_roundtrip` is on, since without it a long decimal can read back one bit off.
    - Before 1 Dec, numbers were integers only. Integers keep their digits, so every older version keeps its bytes.
  - Irie's zen versions keep to whole numbers (`irie-zen/1`); the zen reader refuses any other number itself, so one writer still checks both.
  - Nodes are sorted by `id`, edges by `(from, to, kind, relation, label)` and then their metadata's canonical bytes, and tags within a node.
- **A node:**
  - `id`: chain-prefixed and lower case, such as `eth:0x1f98…`; for a state, its `sha512:` digest
  - `kind`: `address`, `contract`, `token`, or `state` (one state of a history kept elsewhere, such as a zen)
  - `label`
  - `tags`: sorted explorer tag slugs, plus `scam` and, on Base, `eip-7702`
  - `balance` and `share` (basis points of supply, rounded down) appear only for holders, whose balances were fetched.
  - A state has `settings` (whose canonical bytes must hash to its id), `versions` (each `{name, created, why}`, oldest first) and `kept` (seconds, before a later version replaced it).
  - An `item` is a node of a graph read from a file. It has the file's `metadata` whole (an object), and nothing an account or state has. Its own kind, if any, is in that metadata.
- **Labels** are only what an explorer publishes: the ENS name, else the highest-ordinal `name` tag, else a verified contract's name, else a short checksummed hash such as `0x1f98…F984`. On Base, every label is a short hash.
- **An edge** is `transfer` for each (from, to) pair, with `count`, `total` (a decimal string summed exactly), and `first` and `last` (RFC 3339, UTC, to the second).
  - Between states it's a `step`, with no `total` and with `steps`: each version that made that change, with its why.
  - In a graph read from a file it's a `link`, with the file's `relation`, `label` and `metadata`, each only if the file gives it. A link has no `count`, `total`, `first`, `last` or `steps`. Those are optional in the format since 1 Dec, and transfers and steps must still have them.
- **Zero-value transfers are left out**, since they move nothing and are the usual tool of address poisoning. Their count goes in `source.transfers.zero`.
- **`source`** for a JSON Graph file: `kind: "jgf"`, `format: "jgf/2"`, `private: true`, `title`, `file` (the `sha512:` of the bytes read, never their path) and `graph` (the file's own `id`, `label`, `type`, `directed` and `metadata`).
- **`source`** for a token: `kind: "token"`, `chain`, `api`, `token{address,name,symbol,decimals,supply}`, `holders{basis,count,total?}` and `transfers{count,zero,first_block,last_block}`. For a zen, see below.
  - `holders.basis` is `top`, the explorer's ranking.
  - On Base it's `seen`: the largest balances among the addresses in the fetched transfers.
- **The version hash** is SHA-512 of the canonical bytes, as `0x` and 128 hex digits (CNSA 2.0; checked against FIPS 180-2's vectors). A test pins one hash and checks that shuffled input gives the same bytes. Version 1 named versions by keccak-256. It was never published, and stores of it are no longer read.
- **The store:** `.mycylic/objects/<hash>.json` holds the canonical bytes and is hash-checked on every read. A version whose parent is in the store is usually kept as `objects/<hash>.delta.json` instead, only what changed (see the brain graph below). Reading one rebuilds the version and checks its hash, so a version's name and bytes are the same either way. Beside them are `refs/<name>`, `HEAD` (the ref the last `token` or `import` moved), `lock` (one writer at a time), `anchors/<hash>.json`, which hold what was learned after hashing, and `anchors/outside/<hex>.json` for outside hashes.

## On-chain encoding, format 2

| offset | bytes | field |
|---|---|---|
| 0 | 4 | `MYCY` |
| 4 | 1 | format, `2` |
| 5 | 1 | flags: bit 0 is hash-only. Bit 1 is an outside anchor, which also needs bit 0 and has no parent (see `mycylic anchor`). Bit 2 is kept for compression; the rest must be 0. |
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
- **Panel:** for an account: balance, share, sent and received, the time seen, its counterparties, and an explorer link. With no pick, the overview: token facts, the largest holders, this version, its anchors and the newest 30 versions, each with what it changed. A badge says whether the version is on-chain.
- **A JSON Graph:** each node is a dot sized by its ties.
  - The three rarest kinds take green, violet and magenta, which pass the dataviz checks for all pairs in both modes. The rest are neutral, told apart by shape (dot, square, diamond, triangle), and past seven kinds the rest are "other kinds".
  - Picking shows the metadata, then the ties grouped by relation and direction, sorted by their first numeric field (such as a gap). Each row walks to the other end. The map names the pick's ties where there is room.
  - The overview gives the graph's own fields, its kinds, the most tied nodes and every relation. The badge reads "Private · not on-chain".
- **Labels** try the dot's right, then its left, below and above.
- **A zen:** each zen is a dot whose area follows how long it was kept. The one in use now keeps counting and is in the accent colour. Edges get wider with the number of steps. Picking a zen shows its settings, its versions and the changes to and from it, each with its why. The overview lists every change and says where zen's newest version is on-chain, or gives the `mycylic anchor` command. The badge reads "Private · not on-chain" until an anchor exists.

## Tests

- **Unit:** canonical JSON and hash stability (RFC 8785's examples), SHA-512 (FIPS 180-2's examples), RLP (ethereum.org's examples), keccak and EIP-55 vectors, and signing (EIP-155, wallet-core, go-ethereum's Clef sample, and a malleated high-S twin). Also decimals, time, calldata layout and chunking, the store (deltas, a damaged delta, one writer at a time), diffs, the key's file modes, and the refusal to sign for mainnet.
- **Integration, one binary (`tests/it/`):**
  - **Fake Blockscout:** real `next_page_params` shapes, and every User-Agent checked to be `mycylic/0.1`.
  - **Fake node:** decodes every raw transaction and recovers its sender. It checks chain id, nonce, size, gas and funds, then mines it.
  - **Round trips:** publish then fetch into an empty store gives the same hash (five chunks), and hash-only works.
  - **Refusals:** a node claiming chain 8453, an empty key, and a node that lies about a chunk.
  - **Token runs:** on both chains, including a node that refuses wide log ranges and an NFT.
  - **Irie's zen:** a made-up seven-version zen (`tests/it/fixtures/`, written by `make-irie-zen.sh`, whose names come from `shasum -a 512`, not Mycylic). It is imported from a file, from stdin through the real binary, and from a fake Irie. Tests cover a broken chain refused whole with the line named, an export cut short, Irie failing, re-imports, and a zen that goes on-chain only as a hash.
  - **JSON Graph files:** a made-up valley (`tests/it/fixtures/json-graph.json`): 14 nodes and 24 edges with decimals, nesting, `null`, a node with no label, links side by side, a loop, and a label holding `</script>`. Every label, relation and metadata value comes back. The same file again changes nothing. A changed one follows the last version, kept as a delta, and the output and `log` say what changed. `--keep-head` leaves `HEAD` alone. Six imports run at once through the real binary all land, one after another; without the lock they lose versions every time. Stdin works through the real binary. Each refusal names its place: a missing node, a key twice in one object, several graphs, hyperedges, an edge's own id. Publishing whole is refused, and `--hash-only` sends the header alone. A pinned hash was rebuilt separately in Python.
  - **Anchors:** the calldata is the header and the hash, nothing else. `verify` and `fetch` read it back. Malformed names, mainnets, a node on another chain and an empty key are refused.
  - **Viewer:** served on 127.0.0.1, written with `--out`, and a self-test in `headless_shell` at two sizes, for a token (before and after publishing), for a zen (before and after anchoring its head) and for a JSON Graph (two versions, so the overview says what changed). The self-test clicks, uses the keys, steps back and forward, scrolls, pinches, drags, finds, survives a reload, sweeps the whole zoom range, and requires the page to raise no errors. For a zen it also checks the accent colour, the settings, versions and whys in the panel, and the badge.

## Done when

1. ✅ `mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984` (UNI) builds a graph, and the viewer shows it, checked headless.
2. ⏳ On Base Sepolia, once the owner has funded the address, `publish` and then `fetch` give the same hash. Proven against the fake node, and run against the real node up to the balance check.
3. ✅ `cargo fmt --check`, clippy with `-D warnings`, and the tests are clean. `THIRD_PARTY.md` lists every crate and source.

## After M1

- **M2:** Base mainnet, on the owner's wallet and go.
- **M3:** an Obsidian vault as a graph. It's private: kept in an encrypted vault (below), with hash-only anchors.
- **M4:** the markets-tree graph in Mycylic. Also private, in a vault, with hash-only anchors.
- **Built early, opt-in:** `mycylic anchor` for an outside hash, and Irie's zen as a graph (below).
- **M5:** version control.
- **Alongside:** the clinamenco.com product page.

## Security and privacy (owner, 21 Nov 2026)

The owner asked to "absolutely max the security and privacy of the user - like post quantum hashing and encryption on vaults just the whole nine yards". The bar is the NSA's CNSA 2.0, the strictest public suite (see the post-quantum-crypto skill).

- **Never for identity, never collecting data.** Mycylic's local uses are "not for collecting identity", "local and anonymous by default", and Mycylic "will never collect any data on any users".
  - A version holds no person's name, email, account id, host name or machine serial.
  - There is no telemetry, now or later.
  - Nothing leaves the Mac unless the person runs a command that sends it, and the viewer listens on 127.0.0.1 only.
- **The token graphs are a separate thing.** They are graphs of public chain data about public addresses. The rule for them is still: no identity enrichment beyond what the chain and its explorers publish.
- **Never join wallets to social accounts** (owner's yes, 4 Dec 2026, from a video lesson of 21 Nov). Claim 1 of US 12,511,332 B2 (Verona, granted 2025-12-30) covers a pipeline that pulls transactions from two blockchains, puts them into one format in a data lake, links wallets to the social media accounts behind them, and builds one graph of tokens, wallets and social accounts across chains.
  - A claim reaches only a product that does every element. Mycylic graphs one token on one chain and labels wallets only with an ENS name or explorer tags, so it lacks at least two.
  - This rule keeps the social element out for good, cross-chain or not. No feature reads a wallet's social accounts, whether from ENS text records such as `com.twitter` and `com.github` or from any lookup service.
  - Before Mycylic goes cross-chain or is sold, ask counsel about this patent. Recheck claim 1 with the patent-reading skill's `scripts/patent.sh US12511332B2`.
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
  - Whether a hash-only anchor of a private graph should commit to SHA-512(salt ‖ version hash), with a random salt kept in the vault. A private graph built from public sources, as markets-tree is, can be guessed. Its bare hash would confirm a right guess, and a salted commitment wouldn't. The same goes for an outside hash of something small, such as a zen with one version (below).

## JSON Graph files (built 2026-12-01)

The owner asked on 1 Dec to load a graph made elsewhere ("Local models vs Claude (1 Dec 2026)", a JSON Graph Format v2 file in iCloud) and keep every node's and edge's label, kind, relation and metadata. `mycylic import jgf` does that for any such file.

- **Read strictly, so nothing is lost on the way in.** The file is `{"graph": {...}}`. The first thing Mycylic couldn't keep refuses the whole file, and the error names where:
  - several graphs (`graphs`), or hyperedges
  - JGF version 1 (nodes in a list)
  - a key the format doesn't define
  - an edge's own `id` or `directed`, which Mycylic doesn't keep yet
  - an edge to a missing node, or an empty id
  - metadata that isn't an object
  - a number past ±2^53
  - a key twice in one object, where serde_json would silently keep only the last
- **Kept whole:** every node's `label` (its id when it has none) and `metadata`, every edge's `relation`, `label` and `metadata`, and the graph's own fields in `source.graph`. Key order isn't kept, since canonical JSON sorts keys.
- **Named:** `--title` (else the graph's label) becomes `source.title`. The ref is its slug, such as `local-models-vs-claude-1-dec-2026`, unless `--name` says otherwise. `HEAD` moves to it.
- **Again:** the same file and title change nothing, and a changed file follows the ref's last version. The version records the file's SHA-512, never its path, which would name the account.
- **Private:** an imported graph may hold anything, so `publish` sends only its hash (`--hash-only`).
- **The first one:** the owner's model map, 93 nodes and 262 edges, with all 56 decimals kept as numbers. A walk down `below` from Claude Opus 5.5 reaches Sonnet 5.5, then Haiku 5.5 and Kimi K3.1 Pro, then 26 more models below Haiku. The iCloud file was only read.

## The main brain graph (built 2026-12-04)

The owner's ask of 4 Dec: "just keep adding things to a main brain graph." That graph is `~/Documents/Brain/brain.json`, a JSON Graph file that the brain skill's `brain.py` builds from parts that Irie's sessions and the video-lessons listener add to. On 5 Dec the owner named it Mycylic, so here it's the graph `mycylic` (`brain` before), and `HEAD`.

- **Every change, a version.** Each brain build ends by running `target/release/mycylic import jgf ~/Documents/Brain/brain.json --name mycylic --title Mycylic --keep-head` in this folder. It skips that when `~/Documents/Brain/.mycylic-took` says Mycylic already holds that text. The build waits at most 10 s and goes on whatever happens; `~/Documents/Brain/mycylic.log` says what did, and the next build catches up. brain.py's test checks this against a stand-in Mycylic that fails, hangs or is missing, and a test brain never reaches this store.
- **Only what changed.** A delta holds the nodes and edges a version puts and drops against its parent, and its `depth` from a whole version. A version is kept whole instead after 32 deltas in a row, when its delta would be over half the whole, or when its parent can't be read. Each delta is applied and checked against the version's hash before it's written.
- **One writer at a time.** `token` and both imports hold `.mycylic/lock` (std's `File::try_lock`, so `rust-version` is 1.89) while they read a ref, save a version and move the ref, and they wait up to 10 s for it. Fetching from a chain or from Irie happens before the lock, and `import jgf` reads its file under it, so imports run at once never lose a version.
- **What changed** shows in the import's output, in `mycylic log` and in the viewer's Versions list (the newest 30), such as "1 node added, 7 changed; 2 edges added". Reading the history walks back only as far as it lists.
- **Released as `target/release/mycylic`.** Brain builds run it, never a debug build, which another session may be in the middle of. Rebuild it with `cargo build --release` to bring a change to the brain.
- **Measured (4 Dec):**
  - On a copy of the brain (290 nodes, 190 kB), 40 one-node changes took 528 kB rather than 7.8 MB whole. A one-node delta is about 750 bytes.
  - The release build imports a change to the 315-node brain in 36 ms, and one with no change in 24 ms.
  - By 09:10 the repo's store held 27 versions of the brain in 440 kB, counting UNI's and the model map's objects.
- **Checked headless on the real brain** (315 nodes, 518 ties): the viewer's self-test held all 42 checks at 1280×800 and 41 of 42 at 390×844. At that width the whole brain fits only at a zoom where the most tied node's ties are under 70 px, so the map names none of them until you zoom in. The panel lists them all.

## The first release (2026-12-05)

The owner's ask of 5 Dec: "lets release it publish it and list mycylic under links", with the map named Mycylic and the models graph "a small subsection of mycylic".

- **The repo** is public at https://github.com/EvanMcDowell31/mycylic, under FSL-1.1-ALv2 (`LICENSE`, the owner's pick, like Canopy). v0.1.0 is the first release: `cargo install --git https://github.com/EvanMcDowell31/mycylic --tag v0.1.0 --locked`.
- **Pages for the web.** `mycylic view REF --out index.html --public` writes the viewer as one page with no ref (a name on this Mac), no "Private" chip or badge, no commands, and its Mycylic mark linking the repo. Only the page changes: the version inside it, and its hash, are the same. Without `--out`, `--public` is refused, since the viewer itself serves 127.0.0.1 only. The headless self-test checks a page for the web from a private, unanchored version.
- **The demo** is the models graph as the owner chose to publish it: 91 of its 93 nodes and 256 of its 262 ties, as `models-public` (`0x31a81ec4…27a1bbbf`), on the `gh-pages` branch at https://evanmcdowell31.github.io/mycylic/. The self-test held 42 of 42 checks on it at 1280×800, and 41 of 42 at 390×844, where the most tied node's ties are too short to name until you zoom in.
- **The map stays private.** The brain, now named Mycylic, holds things the owner keeps off the web, so it is never published whole, and only its hash could go on-chain, on the owner's word. The models graph is in it too, whole, as its part `models`.

## Irie's zen (built 2026-11-21)

The owner asked on 21 Nov for zen's versions, the settings of Irie's calm mode, to "track with mycylic". Irie defines the format in public (`docs/proposals/zen.md` §4 and §9 in the Irie repo). Mycylic reads only what Irie's own commands print, never Irie's files, which are sealed.

- **The format, `irie-zen/1`:**
  - `irie ctl zen export` prints one version a line, oldest first. Each line is that version's exact RFC 8785 bytes: `{"created","format":"irie-zen/1","parent"?,"why","zen":{...}}`.
  - A version's name is `sha512:` and the SHA-512 of its line. `parent` names the line before.
  - A version's state is the digest of its canonical `zen` object alone, so going back to an earlier zen makes a new version on an old state.
- **The checks:** every line must be canonical (so its SHA-512 is its name), say `irie-zen/1`, be created to the second, hold a zen object, and name the line before as its parent. The first line that fails refuses the whole export, and the error names that line.
  - Read from Irie, the import runs `irie ctl zen log -n 1 --json` first, then the export. The export must hold that newest version with the state Mycylic works out. This catches an export cut short, and any disagreement about the bytes.
  - On stdin or from a file, nothing vouches for the last line but its form and the line before it.
- **The graph:**
  - Each state is a node: its digest is the id, the why of the first version that had it is the label, and it holds `settings`, `versions` and `kept`.
  - Each pair of states with steps between them is a `step` edge, listing every step with its why.
  - `created` is the newest version's time, so the same zen always makes the same graph, and the time of the import isn't recorded.
  - `source`: `kind: "irie-zen"`, `format`, `private: true`, `versions`, `states`, `first`, `head` (the newest version), `now` (its state) and `since`.
- **Importing again:**
  - A zen already imported changes nothing.
  - A newer zen makes a version whose parent is the last graph.
  - An older export is refused.
  - A zen that started over (Irie sets aside a vault its key can't open) follows the last graph, with a note.
- **Private:** the graph stays in `.mycylic/`, and the viewer serves it on 127.0.0.1 only. `publish` refuses to put a private graph on-chain whole, and `publish --hash-only` sends only its hash.
- **Finding Irie:** `IRIE_BIN` (set in Irie's own sessions), else `irie` on the PATH, else `~/.local/share/irie/bin/irie`.
- **Asked of Irie:** nothing yet. If Mycylic ever needs more from the format, it says what and asks, rather than reading Irie's internals.

## `mycylic anchor`: an outside hash, opt-in (built 2026-11-21)

- **What:** `mycylic anchor sha512:<128 hex> [--network base-sepolia] [--again]` puts another tool's SHA-512 name on Base Sepolia, the hash and nothing else.
  - It sends one transaction whose calldata is the format 2 header alone: flags bit 0 (hash-only) and bit 1 (outside), the 64-byte hash, no parent and no payload. That's 138 bytes, about 27,000 gas with the margin.
  - It records the anchor in `.mycylic/anchors/outside/<hex>.json`. `verify sha512:…` reads it back, and `fetch` reports "anchors an outside hash" and keeps nothing.
  - Given a Mycylic version's `0x` name, it points to `publish --hash-only`, which anchors a version with its parent.
- **Users:**
  - Zen's newest version is the first. `mycylic import irie-zen` prints the command for it.
  - Then Irie's sidebar chain (`docs/proposals/local-chain.md`). With `chain.anchor` on (it's off by default), Irie hands its head to an anchoring tool. Irie never signs a transaction and holds no keys or funds.
- **Opt-in:** nothing is anchored unless the person runs the command. Only the hash goes out.
- **What a bare hash can give away:** a zen version's name covers its time to the second, its why and its parent.
  - With other versions behind it, a guess has to get the whole chain right at once, which is out of reach.
  - A zen with only its first version is a small space: about 250,000 settings, a time and a stock why. Its anchor could confirm a patient guess at those settings, so anchor a zen once it has a few versions behind it. The open salted-commitment question above covers this case too.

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
