# Mycylic

Graphs you can make, traverse and see, with every version on a blockchain. A CLI 'n' Amen co. product, in development.

First use: token graphs. Name a token on Ethereum or Base, see who holds it and where it moves, then put that graph on-chain and rebuild it from the chain alone.

```sh
mycylic token eth 0x1f9840a85d5aF5bf1D1762F925BDADdC4201F984   # graph UNI's holders and latest transfers
mycylic view                                                    # see it at http://127.0.0.1:6929/
mycylic publish                                                 # put it on Base Sepolia, the test network
mycylic fetch <tx-hash>                                         # rebuild it from the chain alone
```

Every version is canonical JSON named by its keccak-256 hash and linked to its parent, like a git commit. See `docs/PLAN.md` for the format, the on-chain layout and where M1 stands.
