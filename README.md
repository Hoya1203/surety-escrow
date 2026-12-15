# Surety

**Milestone escrow for cross-border contract work, settled on Stellar.**

A client and a contractor who have never met, in two different countries, need to
trade money for work. The client does not want to pay before the work lands; the
contractor does not want to deliver before the money is there. Today they solve
this with wire transfers, platform middlemen that take 5–15% and hold funds for
weeks, or trust.

Surety is a small Soroban contract that removes the trust part without adding a
middleman. The client locks the whole contract value in the escrow once. Money
then leaves one milestone at a time, and only against evidence:

- the contractor submits a 32-byte fingerprint of the delivered work;
- the client's approval pays the milestone immediately;
- if the client goes quiet past the review window, the contractor claims it —
  silence is acceptance, so a payment cannot be parked forever by inattention;
- either side can escalate to an independent arbiter, who splits the milestone
  any way they judge;
- if nothing is delivered by the deadline, the client takes that milestone back.

Settlement happens on Stellar, so the money moves in seconds for a fraction of a
cent, in any Stellar Asset Contract token. On mainnet that is USDC; the testnet
demo below uses the native asset (XLM), because the testnet demo accounts can be
funded from a faucet.

---

## Live pieces

| | |
|---|---|
| Contract (testnet) | [`CAN6XELOMBNNMJCT54ATCKKNAA2SUYYTNASKQHCHVI7YAKULMTHETJ43`](https://stellar.expert/explorer/testnet/contract/CAN6XELOMBNNMJCT54ATCKKNAA2SUYYTNASKQHCHVI7YAKULMTHETJ43) |
| Console (read + interactive demo) | https://surety-escrow.pages.dev |
| Verified transactions | [`deployments/testnet.json`](deployments/testnet.json) — 16 transactions, every one `SUCCESS` |
| Demo video (1:33) | [`submission/demo.mp4`](submission/demo.mp4) |
| Contract wasm | 15 KB, sha256 `61e2ba2f92de23f581b2843b057e6ace31cbe36dd1672e78e2cf75b88ac90d00` |

The 16 transactions in `deployments/testnet.json` cover: wasm upload, deploy,
create, fund, submit, approve, submit, dispute, arbiter split, create with a
missed deadline, fund, reclaim, create with a 60-second review window, fund,
submit, and a release-by-silence claim. Each entry carries its hash, ledger and
close time; they can be opened one by one on stellar.expert.

---

## How the state machine works

```
                 create_escrow                      fund
   (nothing) ───────────────────▶  Draft  ──────────────────▶  Funded
                                                                  │
                                              submit (evidence)   │
                                                                  ▼
                                                              Submitted
                                                             ╱    │    ╲
                                       approve (client)  ───╱     │     ╲─── dispute (either party)
                                       claim (contractor,          │                     │
                                       review window passed)       │                     ▼
                                                                   │                 Disputed
                                                                   │                     │
                                                                   │          resolve (arbiter, bps split)
                                                                   │                     ▼
                                                                   │                 Resolved
   Funded ─── reclaim (client, after deadline, nothing submitted) ─┘
```

Ledger-held state per escrow: parties, token, totals, and one record per
milestone (`amount`, `deadline`, `review_window`, `status`, `evidence`,
`submitted_at`, `paid_to_contractor`, `paid_to_client`).

A second record is written on every settlement — `Reputation(address)` →
`(released_count, released_volume, refunded_count)`. It is a plain persistent
entry, so any other contract can read a contractor's finished record with
`get_reputation`. Work done becomes portable instead of being trapped inside one
platform's database.

## Contract interface

Every mutating call authorises a specific party; nothing is callable by a
stranger.

| Function | Signed by | What it does | Failure codes |
|---|---|---|---|
| `create_escrow(client, contractor, arbiter, token, milestones)` | client | Opens the escrow, returns its id | 3 empty milestones, 5 bad amount/window |
| `fund(escrow_id)` | client | Moves the whole value into the contract | 4 already funded |
| `submit(escrow_id, index, evidence)` | contractor | Records the deliverable fingerprint | 4 wrong state, 7 zero hash |
| `approve(escrow_id, index)` | client | Pays the milestone to the contractor | 4 not submitted |
| `claim(escrow_id, index)` | contractor | Pays out after the review window passed | 8 too early, 4 not submitted |
| `dispute(escrow_id, index, by)` | client or contractor | Hands the milestone to the arbiter | 9 not a party, 4 not submitted |
| `resolve(escrow_id, index, to_contractor_bps)` | arbiter | Splits the milestone, remainder to the client | 6 split > 10000, 4 not disputed |
| `reclaim(escrow_id, index)` | client | Refunds a milestone nobody delivered | 10 deadline not reached, 4 submitted |
| `get_escrow(escrow_id)` | — | Full escrow record | 2 unknown id |
| `get_reputation(address)` | — | Settlement record | — |
| `next_id()`, `version()` | — | Bookkeeping | — |

Amounts are `i128` in the token's own base units (7 decimals for XLM and USDC),
so 1 USDC is `10000000`. Times are Unix seconds from the ledger clock.

## How to run

Prerequisites: [stellar-cli 30+](https://developers.stellar.org/docs/tools/cli)
(which needs Rust with the `wasm32v1-none` target) and `curl`.

```bash
git clone https://github.com/Hoya1203/surety-escrow
cd surety-escrow

# 1. contract tests — 16 tests, no network needed
cargo test

# 2. build the wasm judges can deploy
stellar contract build --manifest-path contracts/surety-escrow/Cargo.toml

# 3. the whole settlement loop on testnet, printing every hash
./scripts/demo.sh

# 4. the console, locally
cd docs && python3 -m http.server 8080   # then open http://localhost:8080
```

To point the demo at a deployment you already trust, pass its id:
`CONTRACT_ID=CAN6... ./scripts/demo.sh`.

A single call by hand, for example:

```bash
stellar contract invoke --id $CONTRACT_ID --source demo-client --network testnet -- \
  fund --escrow_id 0
```

The console in `docs/` is one static page with no build step: it reads the
contract through Soroban RPC, and its "open a demo escrow" button generates three
throwaway testnet keys, funds them from friendbot, and runs
create → fund → submit → approve in the browser, showing each hash as it lands.
No key of yours is ever involved, and nothing it creates has value.

## Design notes

**Why silence releases a milestone.** The usual escrow deadlock is not a
disagreement, it is a client who stops replying. A fixed review window turns
"no answer" into a definite outcome the contractor can act on, and it is short
enough (an hour to three days, chosen at creation) that a client who cares will
answer in time. The client keeps the stronger position anyway: after a
submission the only way money leaves is approval, the silence path, or the
arbiter's own signature.

**Why the evidence is only a hash.** Hashing keeps the contract cheap and the
delivery private — the file, the invoice, the repository never touch the ledger,
only a fingerprint that both sides can later use to prove which version was
accepted. Where the file itself lives is a policy decision for the parties, not
the contract.

**Why the token is a parameter, not a constant.** Any SAC token works: USDC for
the actual use case, XLM for a testnet demo. The contract never assumes a
decimals count or a price; that is the caller's business, which is what lets the
same contract serve a USDC contract in Seoul and an EURC one in Berlin.

**Why one contract holds every escrow.** Escrows are indexed by an id in
persistent storage rather than being separate contract instances. That keeps
deployment cheap, makes the console trivially enumerate, and lets reputation
aggregate across escrows without a registry contract. The trade-off is one
contract's storage footprint for everyone; entries are bumped a year forward on
every touch, and an escrow that has fully settled can be left to expire.

**Bounds.** The contract never holds more than the escrows' unfunded-plus-
unsettled amounts, so its token balance is always the sum of what it owes. There
is no admin key, no upgrade hook and no fee switch — the arbiter can move money
only inside a dispute the parties themselves opened, and only within that
milestone.

## What is finished, and what is not

Finished and verified on testnet: the whole contract (all eight entry points,
authorisation, error paths), 16 contract tests, the deployment evidence, the
console's live reads, and the browser demo loop.

Not finished, stated plainly:

- **Dispute evidence lives off chain.** The arbiter gets a hash, not the work.
  A production version needs an evidence bundle (IPFS or an encrypted URL) named
  in the submission.
- **The arbiter is named at creation.** There is no registry or staking of
  arbiters yet, and no way to replace one who disappears.
- **No partial release.** A milestone pays in full or is split by the arbiter;
  a client cannot pay 70% and send the rest back for rework.
- **No fiat rails.** Paying in from a Korean bank account and cashing out is out
  of scope; the escrow starts and ends in a Stellar asset.
- **The console's demo mode holds throwaway keys in the browser.** That is fine
  for testnet and is not how a user's own funds should be signed — a production
  build would use a wallet (Freighter or a smart account) instead.
- The wasm has no formal audit. Do not put real money through it.

## Layout

```
contracts/surety-escrow/src/lib.rs   the contract
contracts/surety-escrow/src/test.rs  16 tests (happy paths, silence, dispute, auth)
scripts/demo.sh                      end-to-end run on testnet
deployments/testnet.json             contract id + every verifying transaction
docs/                                the console (static HTML/CSS/JS)
submission/demo.mp4                  1:33 walkthrough with narration
```

Built for Stellar Hacks: Full Orbit (14–29 December 2026). Apache-2.0.
