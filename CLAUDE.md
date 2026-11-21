# Mycylic

Mycylic is CLI 'n' Amen co.'s graph product. You make graphs, traverse them and see them, and every graph version lives on a blockchain. It's the owner's own project, not Irie People's. The name comes from mycelium, the fungus network that connects things.

## What it's for, in order (owner, 2026-11-21)

1. **Tokens (M1).** Name any token on Ethereum or Base, and Mycylic graphs its holders and transfers from public chain data.
2. **Notes.** An Obsidian vault as a graph.
3. **Markets.** The markets-tree graph in `~/Workspaces/Home/markets-tree`. It's private and never published.
4. **Then** wherever graphs help next, most likely version control.

The plan for M1 is in `docs/PLAN.md`. The 15 Nov brief in iCloud Research ("Micylic, the network under the world around you") was an earlier concept; only its research still applies.

## Decisions (2026-11-21)

- **"Blockchain native" means graphs live on-chain.** The owner chose this over "read chains, anchor later". Every graph version is content-addressed (keccak-256 of its canonical JSON) and hash-linked to its parent, like a git commit. Public graphs go on-chain whole. Private graphs go on only as hashes.
- **Base Sepolia, the test network, from day one.** Mainnet writes (Base) wait for the owner's own wallet and their explicit go.
- **Public data, fetched honestly.** Use Blockscout's API v2: `https://eth.blockscout.com/api/v2/...` answers with no key. Identify as `mycylic/0.1`. `base.blockscout.com` sits behind a bot check that refuses plain clients. Don't disguise Mycylic to get past it. Use Base's public RPC instead (`eth_getLogs` on Transfer events, small block ranges, paced; `https://mainnet.base.org` answers "request limit reached" when pushed). Or ask the owner for a free Blockscout API key.
- **Rust**, per the owner's rule for everything new (the rust-stack skill).
- **Licence: not decided yet.** Canopy uses FSL-1.1-ALv2. Ask when the repo first goes to GitHub.

## Rules

- **Public chains are public forever.** Full graph data goes on-chain only when all of it is already public, such as token holders and transfers. Notes, markets and anything private get hash-only anchors, and only on the owner's word.
- **No identity enrichment.** Never link a wallet to a real person beyond what the chain publishes, such as ENS names and explorer tags. No doxxing.
- **Keys stay out of the repo.** The testnet key lives in `~/.config/mycylic/` (mode 0600) and is never printed. Mycylic never asks for or stores a seed phrase. Mainnet signing comes later, through a wallet the owner controls.
- **Testnet only.** Never send a mainnet transaction or spend real money.
- **Record your sources.** Every crate and every public source that shaped the code goes in `THIRD_PARTY.md`: name, URL, licence, and what it's used for.
- **Commits** use Conventional Commits (`feat:`, `fix:`, `docs:`, `test:` ...), small and often. The author is the repo's configured user, the owner's GitHub noreply address. Don't change it. There's no remote yet; don't add one without the owner.
- **Go gently while the owner is at the Mac.** Use `CARGO_BUILD_JOBS=4 nice -n 10 cargo ...`, and run one module's tests while iterating.
- **No window on the owner's screen.** Check the viewer headless with Playwright's headless_shell. See the out-of-sight and fluid-graph-navigation skills.

## Stack

- Rust stable, edition 2024. `~/.cargo/bin` isn't on PATH by default, so run `export PATH="$HOME/.cargo/bin:$PATH"` first. The gates before each commit are `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings` and `cargo test`.
- Few crates, each earning its place:
  - `tokio` and `axum` for the local viewer server
  - `reqwest` with rustls (see the rust-stack gotchas)
  - `serde` and `serde_json`
  - `sha3` for keccak-256
  - `k256` for secp256k1 signing
  - `hex`
- Write RLP and EIP-1559 transaction encoding by hand, checked against published test vectors, unless a small crate earns its place.
- The viewer is one self-contained HTML page, like markets-tree's `index.html`: vanilla JS, no build step, using the fluid traversal ways from the fluid-graph-navigation skill.
- Store graphs in `.mycylic/` in the working directory: `objects/<hash>.json` and `refs/<name>`.

## Commands

Add them here as they come to exist.

## What waits on the owner

Ask for each one in a single step when you reach it, never earlier:

- **Base Sepolia test ETH.** Print the testnet address. The owner gets test ETH from a faucet (most need a sign-in).
- **A Blockscout API key**, only if the public endpoints refuse Mycylic.
- **Mainnet:** the owner's wallet and go, after M1.
- **GitHub and a licence,** when the owner wants the repo off this Mac.
- **The clinamenco.com product page** (`docs/products/mycylic/` in `~/Workspaces/Home/clinamen-site`), once M1 has something to show.
