# Mycylic

Graphs you can make, traverse and see, with every version on a blockchain. A CLI 'n' Amen co. product, in development.

**See one:** [the models graph](https://evanmcdowell31.github.io/mycylic/), local AI models against Claude's tiers, with their makers, techniques and benchmarks, as a page Mycylic wrote. Pick a node, then walk its ties.

```sh
cargo install --git https://github.com/EvanMcDowell31/mycylic --tag v0.1.0 --locked   # Rust 1.89 or later
```

First use: token graphs. Name a token on Ethereum or Base, see who holds it and where it moves, then put that graph on-chain and rebuild it from the chain alone.

```sh
mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984   # graph UNI's holders and latest transfers
mycylic view                                                    # see it at http://127.0.0.1:6929/
mycylic publish                                                 # put it on Base Sepolia, the test network
mycylic fetch <tx-hash>                                         # rebuild it from the chain alone
```

Irie's zen, the settings of Irie's calm mode, tracks here too. It's private, so only its hash goes on-chain:

```sh
mycylic import irie-zen               # graph zen's versions from `irie ctl zen export`, every hash checked
mycylic view                          # each zen you've had, sized by how long you kept it
mycylic anchor sha512:<zen's head>    # put that hash, and nothing else, on Base Sepolia
```

A graph made elsewhere, as a JSON Graph Format (v2) file, loads whole: every label, kind, relation and metadata value. It's private, so it stays on this Mac:

```sh
mycylic import jgf graph.json --title "My graph"   # refuses the whole file rather than drop anything
mycylic view                                        # pick a node, then walk its ties
```

Import a changed file again and the same graph gets a new version, kept as only what changed. A tool that keeps a file up to date can import it after each change, and `--keep-head` leaves what `mycylic view` opens alone:

```sh
mycylic import jgf notes.json --name notes --keep-head   # a new version, if the file changed
mycylic log notes                                        # each version, with what it changed
```

Any graph can become one page for the web, as the models graph did. The page holds the whole graph, so make one only of a graph you mean to share:

```sh
mycylic view my-graph --out index.html --public   # no ref, nothing marked private, and a link back here
```

Every version is canonical JSON (RFC 8785) named by its SHA-512 hash and linked to its parent, like a git commit. See `docs/PLAN.md` for the format, the on-chain layout and where M1 stands.

## Licence

FSL-1.1-ALv2: see [LICENSE](LICENSE). The crates and public sources Mycylic builds on, with their licences, are in [THIRD_PARTY.md](THIRD_PARTY.md).
