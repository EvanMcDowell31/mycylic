# Mycylic

Mycylic is CLI 'n' Amen co.'s graph product. You make graphs, traverse them and see them, and every graph version lives on a blockchain. It's the owner's own project, not Irie People's. The name comes from mycelium, the fungus network that connects things.

## What it's for, in order (owner, 2026-11-21)

1. **Tokens (M1).** Name any token on Ethereum or Base, and Mycylic graphs its holders and transfers from public chain data.
2. **Notes.** An Obsidian vault as a graph.
3. **Markets.** The markets-tree graph in `~/Workspaces/Home/markets-tree`. It's private and never published.
4. **Then** wherever graphs help next, most likely version control.

The plan for M1 is in `docs/PLAN.md`. The 15 Nov brief in iCloud Research ("Micylic, the network under the world around you") was an earlier concept; only its research still applies.

## Decisions (2026-11-21)

- **"Blockchain native" means graphs live on-chain.** The owner chose this over "read chains, anchor later". Every graph version is content-addressed (SHA-512 of its canonical JSON) and hash-linked to its parent, like a git commit. Public graphs go on-chain whole. Private graphs go on only as hashes.
- **Base Sepolia, the test network, from day one.** Mainnet writes (Base) wait for the owner's own wallet and their explicit go.
- **Public data, fetched honestly.**
  - **Ethereum:** use Blockscout's API v2. `https://eth.blockscout.com/api/v2/...` answers with no key. Identify as `mycylic/0.1`.
  - **Base:** `base.blockscout.com` sits behind a bot check that refuses plain clients. Don't disguise Mycylic to get past it. Read the chain instead (`eth_getLogs` on Transfer events, small block ranges, paced), through free public RPCs with no key.
  - **The Base endpoints (owner, 21 Nov, from the concept session's measurements):** `https://base-rpc.publicnode.com` first, then `https://1rpc.io/base`. These others failed when tried:
    - `mainnet.base.org` refuses `eth_getLogs` from this Mac ("request limit reached").
    - `base.drpc.org` returned fewer logs for the same blocks, so it may truncate.
    - `base.llamarpc.com` answered 525.
    - `base.meowrpc.com` has no `eth_getLogs`.
    - `base-mainnet.public.blastapi.io` answered 400.
- **Security and privacy to the maximum (owner, 21 Nov):** "absolutely max the security and privacy of the user - like post quantum hashing and encryption on vaults just the whole nine yards". The bar is NSA CNSA 2.0 (the post-quantum-crypto skill).
  - **Hashing:** versions are named by SHA-512 (graph format `mycylic/2`, calldata format 2, 64-byte fields). keccak-256 stays only where Ethereum requires it: addresses and transaction hashes.
  - **Vaults for private graphs (M3, M4):** AES-256-GCM with a random 96-bit nonce per record, under a data key wrapped by a key in the macOS Keychain, with Argon2id from a passphrase as the fallback.
  - **Sharing:** hybrid X25519 + ML-KEM-1024 into HKDF-SHA-512.
  - **Signatures:** ML-DSA-87 with a per-install key never tied to a person.
  - **Libraries:** prefer libcrux (formally verified). RustCrypto `ml-dsa` had CVE-2026-24850. Neither is audited, so pin versions and check advisories. The full plan is in `docs/PLAN.md`.
- **Local and anonymous by default.** Mycylic's local uses are "not for collecting identity", "local and anonymous by default", and Mycylic "will never collect any data on any users". The token graphs are "a separate thing all together": public chain data about public addresses.
- **Irie's zen tracks with Mycylic (owner, 21 Nov).** `mycylic import irie-zen` graphs zen's versions (format `irie-zen/1`, defined in Irie's `docs/proposals/zen.md` §4 and §9).
  - The format belongs to Irie. Read only what `irie ctl zen export` and `irie ctl zen log --json` print, never Irie's files, and ask Irie for anything more.
  - A zen is private: its graph stays in `.mycylic/`, and only hashes of it go on-chain.
- **Graphs from files (owner, 1 Dec).** `mycylic import jgf FILE --title TEXT` loads a JSON Graph Format (v2) file, keeping every label, kind, relation and metadata, and refusing the whole file rather than drop anything. An imported graph is private (`source.private`), so only its hash may go on-chain. The owner's "Local models vs Claude (1 Dec 2026)" (`~/Library/Mobile Documents/com~apple~CloudDocs/Model Map/model-graph.json`) is in the repo's `.mycylic/` as "the models graph", the ref `models` (renamed on 5 Dec from `local-models-vs-claude-1-dec-2026`). Read that file; never change it.
- **The main brain graph (owner, 4 Dec), named Mycylic (owner, 5 Dec).** "just keep adding things to a main brain graph", and "i want mycylic to be the name of map brain": `~/Documents/Brain/brain.json`, built by the brain skill's `brain.py`, is the graph `mycylic` in the repo's `.mycylic/` (`brain` until 5 Dec), and `HEAD`. The models graph is "a small subsection of mycylic": brain.py's `jgf` command keeps it as the brain's part `models`, every node tied `in` the hub `graph:models`. Each brain build imports it again with `target/release/mycylic ... --keep-head`, so every change is a new version, kept as only what changed. It's private like any imported graph: never published or anchored, and tests never use it. Read `~/Documents/Brain`; never change it from here (brain.py owns it).
- **Anchoring an outside hash** (`mycylic anchor`, built 21 Nov) is opt-in and hash-only. Its first user is zen's newest version, then Irie's sidebar chain (Irie's `docs/proposals/local-chain.md`). Irie never signs: the owner runs the command.
- **Rust**, per the owner's rule for everything new (the rust-stack skill).
- **Licence: FSL-1.1-ALv2 (owner, 5 Dec), like Canopy.** `LICENSE` is Canopy's text. It isn't OSI-approved, so never call Mycylic "open source" (the project-license skill).
- **Released (owner, 5 Dec): "lets release it publish it and list mycylic under links".** The repo is public at https://github.com/EvanMcDowell31/mycylic, v0.1.0 its first release. Its demo is a public copy of the models graph that the owner trimmed (`models-public`, made by the micylic-status skill's `scripts/models-public.py`), written by `mycylic view models-public --out index.html --public` to the `gh-pages` branch: https://evanmcdowell31.github.io/mycylic/. The map itself (the brain) is never published. Mycylic is on the owner's links pages, under the firm.

## Rules

- **Public chains are public forever.** Full graph data goes on-chain only when all of it is already public, such as token holders and transfers. Notes, markets, a zen and anything private get hash-only anchors, and only on the owner's word. A graph whose `source.private` is true can't be published whole.
- **Tests use made-up data:** never the owner's real zen, notes, markets or graphs. The zen tests run a fake Irie over `tests/it/fixtures/`, and the JSON Graph tests read a made-up valley there.
- **No identity enrichment.** Never link a wallet to a real person beyond what the chain publishes, such as ENS names and explorer tags. No doxxing.
- **Never collect anything about users.** No telemetry. No names, emails, account ids, host names or serials in a version. Nothing leaves the Mac unless the person runs a command that sends it, and servers listen on 127.0.0.1 only.
- **Keys stay out of the repo.** The testnet key lives in `~/.config/mycylic/` (mode 0600) and is never printed. Mycylic never asks for or stores a seed phrase. Mainnet signing comes later, through a wallet the owner controls.
- **Testnet only.** Never send a mainnet transaction or spend real money.
- **Record your sources.** Every crate and every public source that shaped the code goes in `THIRD_PARTY.md`: name, URL, licence, and what it's used for.
- **Commits** use Conventional Commits (`feat:`, `fix:`, `docs:`, `test:` ...), small and often. The author is the repo's configured user, the owner's GitHub noreply address. Don't change it. The remote, `origin`, is `git@github.com:EvanMcDowell31/mycylic.git`: push over SSH with `~/.ssh/id_ed25519`, never https, and use gh as EvanMcDowell31, with the login the owner's global instructions name. Releases go out as tags (`v0.1.0`) with a GitHub release.
- **Go gently while the owner is at the Mac.** Use `CARGO_BUILD_JOBS=4 nice -n 10 cargo ...`, and run one module's tests while iterating.
- **No window on the owner's screen.** Check the viewer headless with Playwright's headless_shell. See the out-of-sight and fluid-graph-navigation skills.

## Stack

- Rust stable (1.89 or later, for `File::try_lock`), edition 2024, through Homebrew's rustup: cargo isn't on PATH by default, so run `export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"` first. The gates before each commit are `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.
- Few crates, each earning its place:
  - `tokio` and `axum` for the local viewer server
  - `reqwest` with rustls (see the rust-stack gotchas)
  - `serde` and `serde_json` (with `float_roundtrip`, so decimals read back to the same double)
  - `sha2` for SHA-512, which names versions
  - `sha3` for keccak-256, where Ethereum requires it
  - `k256` for secp256k1 signing
  - `hex`
  - `getrandom` for the testnet key
- RLP and EIP-1559 encoding are written by hand (`src/rlp.rs`, `src/tx.rs`) and checked against published vectors: EIP-155's example, wallet-core's signed EIP-1559 transaction, go-ethereum's Clef sample.
- The viewer is one self-contained HTML page, like markets-tree's `index.html`: vanilla JS, no build step, using the fluid traversal ways from the fluid-graph-navigation skill.
- Store graphs in `.mycylic/` in the working directory: `objects/<hash>.json` (canonical bytes, hash-checked on read), `objects/<hash>.delta.json` (a version kept as only what changed from its parent, rebuilt and hash-checked on read), `refs/<name>`, `HEAD` (the ref the last `token` or `import` run moved, unless `--keep-head`), `lock` (one writer at a time), `anchors/<hash>.json` (on-chain transactions, recorded beside a version) and `anchors/outside/<hex>.json` (outside hashes put on-chain by `mycylic anchor`).
- Canonical JSON is RFC 8785 with every number within ±2^53 (`src/canon.rs`). Decimals are written as ECMAScript writes them (Ryu's digits, ties to even), checked against RFC 8785's Appendix B and V8. Irie's zen versions keep to whole numbers, and the zen reader checks that itself.

## Commands

Start with `export PATH="/opt/homebrew/opt/rustup/bin:$HOME/.cargo/bin:$PATH"`.

- **Gates:** `cargo fmt --check`, `CARGO_BUILD_JOBS=4 nice -n 10 cargo clippy --all-targets -- -D warnings`, `CARGO_BUILD_JOBS=4 nice -n 10 cargo test`.
- **One module while iterating:** `cargo test --lib graph::`, or one integration area with `cargo test --test it publish::` (`token::`, `viewer::`, `zen::`, `jgf::`, `anchor::`). All integration tests share one binary, `tests/it/`.
- **The headless viewer check** is `cargo test --test it viewer::`. It runs a self-test inside the page in Playwright's `headless_shell` at 1280×800 and 390×844, for a token, a zen and a JSON Graph (private, on-chain, and as a page for the web), and skips when `headless_shell` isn't installed. Self-testing a page by hand, inject the test's `BEFORE` script as well: headless virtual time runs no `requestAnimationFrame`, so an animated camera move never happens there, and `BEFORE` makes every move instant. Playwright build 1255 moved it to `chrome-headless-shell-mac-arm64/chrome-headless-shell`. Screenshot a page: `"$(find ~/Library/Caches/ms-playwright -path '*chromium_headless_shell-*' \( -name headless_shell -o -name chrome-headless-shell \) -type f | sort | tail -1)" --headless --hide-scrollbars --window-size=1440,900 --virtual-time-budget=8000 --screenshot=shot.png file://$PWD/graph.html` (add `--blink-settings=preferredColorScheme=0` for dark).
- **The CLI** (`target/debug/mycylic`; `mycylic help` lists everything):
  - `mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984`: graph UNI. Use `--transfers N`, `--holders N`, `--name REF`. On Base, `mycylic token base ADDRESS` reads PublicNode, then 1RPC.
  - `mycylic import irie-zen`: graph Irie's zen from `irie ctl zen export` (or `-` for stdin, or a file), under the ref `irie-zen`.
  - `mycylic import jgf FILE --title TEXT`: graph a JSON Graph file (or `-` for stdin), under the title's slug (or `--name REF`). The same file again changes nothing; a changed one becomes a new version, kept as only what changed. `--keep-head` (on both imports) leaves `HEAD` alone.
  - `mycylic log`: versions, newest first, with what each changed.
  - `mycylic view`: http://127.0.0.1:6929/, this Mac only. `--out graph.html` writes the page instead, and `--out index.html --public` writes it for the web: no ref, nothing about being private, and the mark links the repo. The page holds the whole version, so make one only of a graph the owner said may go public.
  - `mycylic address`: the testnet address, `0xa692FFF5f2AdFEAC7A855320d6C529683ba1E305`. The key is in `~/.config/mycylic/testnet.key`.
  - `mycylic publish [REF]`: puts the version on Base Sepolia. Add `--hash-only` for private or big graphs (a private one goes only that way).
  - `mycylic anchor sha512:HEX`: puts another tool's SHA-512 name on Base Sepolia, the hash and nothing else, such as zen's newest version (the import prints the command).
  - `mycylic fetch TX`: rebuilds a version from the chain alone, or names the outside hash an anchor carries.
  - `mycylic verify [REF | sha512:HEX]`: checks the recorded transactions.
- **The brain's Mycylic** is `target/release/mycylic`: the brain's builds run it, so rebuild it (`CARGO_BUILD_JOBS=4 nice -n 10 cargo build --release`) to bring a change to the brain. `~/Documents/Brain/mycylic.log` says how each hand-over went.
- **Test endpoints:** `--api URL` (Blockscout) and `--rpc URL` (JSON-RPC) point any command at a fake or another node. `MYCYLIC_CONFIG_DIR` moves the key's folder. `IRIE_BIN` picks the Irie that `import irie-zen` runs.

## What waits on the owner

Ask for each one in a single step when you reach it, never earlier:

- **Base Sepolia test ETH** for `0xa692FFF5f2AdFEAC7A855320d6C529683ba1E305`, from a faucet (most need a sign-in). Asked on 21 Nov. A UNI publish needs at most 0.00005 ETH, and an anchor about 0.0000003.
- **Mainnet:** the owner's wallet and go, after M1.
- **The clinamenco.com product page** (`docs/products/mycylic/` in `~/Workspaces/Home/clinamen-site`) is up, but doesn't link the repo or the demo yet: the owner's call, by the clinamen skill's rules.
