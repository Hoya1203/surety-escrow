# AGENTS.md

Orientation for anyone (human or agent) picking this repository up.

## What this is

`Surety` is a Soroban (Stellar smart contract) milestone escrow. A client locks a
contract's value once; money leaves per milestone on the client's approval, on a
missed review window, or by an arbiter's split after a dispute.

- Language: Rust, `soroban-sdk` 30, contract crate in `contracts/surety-escrow`.
- Live on **Stellar testnet** at
  `CAN6XELOMBNNMJCT54ATCKKNAA2SUYYTNASKQHCHVI7YAKULMTHETJ43`
  (see `deployments/testnet.json` for the 16 transactions that prove it runs).
- Front end: `docs/` — one static page, no build step, talks to Soroban RPC.

## Commands

```bash
cargo test                                                    # contract tests
stellar contract build --manifest-path contracts/surety-escrow/Cargo.toml
stellar contract deploy --wasm target/wasm32v1-none/release/surety_escrow.wasm \
  --source <identity> --network testnet
./scripts/demo.sh                                             # full loop on testnet
cd docs && python3 -m http.server 8080                          # console locally
```

`stellar keys generate <name> --network testnet --fund` creates a funded testnet
identity. `stellar contract invoke --id <contract> --source <name> --network
testnet -- <fn> --arg value` calls it.

## Invariants to keep when changing the contract

1. Every mutating entry point authorises exactly the party the rule names —
   `client` for `fund`/`approve`/`reclaim`, `contractor` for
   `submit`/`claim`, `arbiter` for `resolve`, either party for `dispute`.
2. The contract's token balance is always the sum of unfunded-plus-unsettled
   milestone amounts. Any new path must move value and update the milestone
   record in the same call.
3. A milestone is paid at most once. Check `status` before every transfer.
4. `resolve` splits the *milestone* amount, never the escrow total, and the two
   payouts must sum to it exactly (integer division rounds in the client's
   favour by construction: `to_client = amount - to_contractor`).
5. Evidence is a 32-byte value and zero is rejected.
6. No admin key, no upgrade hook, no fee switch.

## Where things are

- `contracts/surety-escrow/src/lib.rs` — the whole contract, documented per function.
- `contracts/surety-escrow/src/test.rs` — 16 tests: create/fund, submit, approve,
  silence claim (`TooEarly` before the window), dispute + split, invalid split,
  outsider dispute, reclaim after deadline, reclaim on a submitted milestone,
  validation, unknown id, unauthorised approval.
- `deployments/testnet.json` — contract id, token, accounts (public keys only),
  and each verifying transaction with ledger and close time.
- `docs/app.js` — RPC reads plus the disposable-key demo loop; contract id and
  network live at the top of the file.

## Conventions

- Amounts are `i128` in token base units (7 decimals), times are Unix seconds.
- Error numbers are stable: 2 not found, 3 invalid milestones, 4 invalid state,
  5 invalid amount, 6 invalid split, 7 invalid evidence, 8 too early, 9 not a
  party, 10 deadline passed. `README.md` mirrors them for callers.
- Testnet keys created by `scripts/demo.sh` are throwaway; nothing here should
  ever hold real value.
