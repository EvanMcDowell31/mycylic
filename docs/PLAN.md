# M1: token graphs that live on-chain

**Goal:** name a token, see its holder and transfer graph, put that graph on a chain, and rebuild it from the chain alone.

## Commands

| Command | What it does |
|---|---|
| `mycylic token <chain> <address> [--transfers N] [--holders N] [--name REF]` | `chain` is `eth` or `base`. Fetches the token's info, its top holders, and its latest N transfers (default 500, paging with `next_page_params`). Builds the graph, saves a version and moves the ref. |
| `mycylic log [<ref>]` | Lists versions, newest first: hash, parent, time, node and edge counts, and the on-chain transaction if there is one. |
| `mycylic view [<ref>]` | Serves the viewer on localhost. `--out FILE.html` writes a self-contained page instead. |
| `mycylic publish <ref> [--network base-sepolia] [--hash-only]` | Puts the version on-chain, then records the transaction hash. `--hash-only` sends only the hash and parent, for big or private graphs. |
| `mycylic fetch <tx-hash> [--network base-sepolia]` | Rebuilds the version from chain data alone and checks its hash. |
| `mycylic verify <ref>` | Checks that the version's recorded transaction carries its hash. |
| `mycylic address` | Prints the testnet address, making the key on first run (`~/.config/mycylic/`, mode 0600). |

## Graph format, version 1

- **A version** is canonical JSON: `{"format":"mycylic/1","parent":HASH|null,"created":RFC3339-UTC,"source":{...},"nodes":[...],"edges":[...]}`.
  - Keys are sorted and there's no whitespace.
  - Nodes are sorted by `id`, and edges by `(from, to, kind)`.
- **A node:**
  - `id`: chain-prefixed and lowercase, for example `eth:0xabc…`
  - `kind`: `address`, `contract` or `token`
  - `label`: the ENS name or explorer tag, else a short hash
  - `balance`: a decimal string of base units
  - `share`: basis points of supply
  - `tags`
- **An edge:** `from`, `to`, `kind` (`transfer`), `count`, `total` (a decimal string), and `first` and `last` (RFC 3339).
- **The version hash** is keccak-256 of the canonical bytes, written as `0x`-hex. The same input must give the same hash: test that.
- **Amounts** are always decimal strings of base units, never floats.
- **Anything recorded after hashing** (the on-chain transaction, the ref name) lives beside the version, never inside it.

## On-chain encoding

- **Calldata layout:** the magic `MYCY` (4 bytes), then the format (1 byte), then flags (hash-only or full, chunk i of n), then the version hash (32 bytes), then the parent hash (32 bytes), then the payload: the canonical JSON, compressed only if a small crate earns its place.
- **The transaction** is EIP-1559, from the testnet key to itself, with zero value. Split payloads into chunks of about 100 KB, below geth's 128 KB pool limit; check Base's own limit.
- **`fetch`** reads transactions (`eth_getTransactionByHash`), checks the magic, reassembles the chunks and hashes again.
- **Explorer links** for Base Sepolia go to `https://base-sepolia.blockscout.com/tx/<hash>`. Base Sepolia's chain id is 84532, and its public RPC is `https://sepolia.base.org`.

## Viewer

Reuse the markets-tree ways from the fluid-graph-navigation skill.

- The force layout settles once, then stays put. Scroll pans, pinch zooms, and nodes can be dragged.
- Node size follows share of supply, and edge width follows the total moved. Contracts and tagged exchanges are marked.
- Clicking a node opens a side panel: address, label, balance, share, totals in and out, and an explorer link. Its neighbours light up, and the arrow keys walk its edges.
- Back and forward work through the URL hash.
- A badge says whether this version is on-chain, with a link to its transaction.

## Tests

- **Fakes:** Blockscout and JSON-RPC, each as a small axum router on a random port (the rust-stack skill).
- **Format:** canonical JSON and hash stability.
- **Transactions:** RLP and EIP-1559 signing, against published test vectors.
- **Round trips:** chunking, and `publish` then `fetch` against the fake RPC giving the same hash.

## Done when

1. `mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984` (UNI) builds a graph, and the viewer shows it, checked headless.
2. On Base Sepolia, once the owner has funded the address, `publish` and then `fetch` give the same hash.
3. `cargo fmt --check`, clippy with `-D warnings`, and the tests are clean. `THIRD_PARTY.md` lists every crate and source.

## After M1

- **M2:** Base mainnet, on the owner's wallet and go.
- **M3:** an Obsidian vault as a graph. It's private, so it gets hash-only anchors.
- **M4:** the markets-tree graph in Mycylic. Also private, so hash-only anchors.
- **M5:** version control.
- **Alongside:** the clinamenco.com product page.

## Data notes (checked 2026-11-21)

- **Ethereum:** `https://eth.blockscout.com/api/v2/tokens/<address>/holders` and `/transfers` answer with no key, 50 items a page, with `next_page_params` for the next page.
  - Items carry `address.hash`, `ens_domain_name`, `is_contract`, `is_scam` and `metadata.tags`.
  - Transfers carry `from`, `to`, `total.value` with `decimals`, `timestamp`, `block_number`, `log_index` and `transaction_hash`.
- **Base:** `base.blockscout.com` refused plain clients with a bot check, so use the RPC fallback or a key. The public RPC `https://mainnet.base.org` answered `eth_blockNumber`, but limited `eth_getLogs`.
