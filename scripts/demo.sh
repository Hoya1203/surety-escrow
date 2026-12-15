#!/usr/bin/env bash
# Runs the whole Surety settlement loop on Stellar testnet and prints every
# transaction hash, so anyone can check the contract actually does what the
# README says.
#
#   ./scripts/demo.sh              # deploy a fresh contract, then run the loop
#   CONTRACT_ID=C... ./scripts/demo.sh   # reuse an existing deployment
#
# Needs: stellar-cli 30+ (https://developers.stellar.org/docs/tools/cli), curl.
set -euo pipefail

cd "$(dirname "$0")/.."

NETWORK="${NETWORK:-testnet}"
RPC_URL="${RPC_URL:-https://soroban-testnet.stellar.org}"
WASM="target/wasm32v1-none/release/surety_escrow.wasm"

say() { printf '\n\033[1m%s\033[0m\n' "$*"; }
hash_of() { grep -o 'https://stellar.expert/[^ ]*' | head -1; }

say "1/8  keys"
for name in demo-deployer demo-client demo-contractor demo-arbiter; do
  stellar keys generate "$name" --network "$NETWORK" --fund --overwrite >/dev/null
done
CLIENT=$(stellar keys address demo-client)
CONTRACTOR=$(stellar keys address demo-contractor)
ARBITER=$(stellar keys address demo-arbiter)
echo "client     $CLIENT"
echo "contractor $CONTRACTOR"
echo "arbiter    $ARBITER"

say "2/8  build"
stellar contract build --manifest-path contracts/surety-escrow/Cargo.toml >/dev/null
echo "wasm: $WASM ($(wc -c <"$WASM") bytes, sha256 $(sha256sum "$WASM" | cut -d' ' -f1))"

if [ -z "${CONTRACT_ID:-}" ]; then
  say "3/8  deploy"
  CONTRACT_ID=$(stellar contract deploy --wasm "$WASM" --source demo-deployer --network "$NETWORK" | tail -1)
fi
echo "contract: $CONTRACT_ID"

TOKEN=$(stellar contract id asset --asset native --network "$NETWORK")
NOW=$(date -u +%s)
REVIEW=3600   # one hour of review time keeps the demo short
say "4/8  create escrow (100 XLM over two milestones)"
stellar contract invoke --id "$CONTRACT_ID" --source demo-client --network "$NETWORK" -- \
  create_escrow --client "$CLIENT" --contractor "$CONTRACTOR" --arbiter "$ARBITER" --token "$TOKEN" \
  --milestones "[{\"amount\":\"60000000\",\"deadline\":$((NOW + 7 * 86400)),\"review_window\":$REVIEW},{\"amount\":\"40000000\",\"deadline\":$((NOW + 14 * 86400)),\"review_window\":$REVIEW}]" \
  | tee /tmp/surety-create.out | hash_of
ID=$(tail -1 /tmp/surety-create.out)

say "5/8  fund"
stellar contract invoke --id "$CONTRACT_ID" --source demo-client --network "$NETWORK" -- fund --escrow_id "$ID" | hash_of

say "6/8  submit evidence for milestone 0, client approves"
stellar contract invoke --id "$CONTRACT_ID" --source demo-contractor --network "$NETWORK" -- \
  submit --escrow_id "$ID" --index 0 --evidence 9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08 | hash_of
stellar contract invoke --id "$CONTRACT_ID" --source demo-client --network "$NETWORK" -- \
  approve --escrow_id "$ID" --index 0 | hash_of

say "7/8  submit milestone 1, contractor disputes, arbiter splits 40/60"
stellar contract invoke --id "$CONTRACT_ID" --source demo-contractor --network "$NETWORK" -- \
  submit --escrow_id "$ID" --index 1 --evidence 3a7bd3e2360a3d29eea436fcfb7e44c735d117c42d1c1835420b6b9942dd4f1b | hash_of
stellar contract invoke --id "$CONTRACT_ID" --source demo-contractor --network "$NETWORK" -- \
  dispute --escrow_id "$ID" --index 1 --by "$CONTRACTOR" | hash_of
stellar contract invoke --id "$CONTRACT_ID" --source demo-arbiter --network "$NETWORK" -- \
  resolve --escrow_id "$ID" --index 1 --to_contractor_bps 4000 | hash_of

say "8/8  state and reputation"
stellar contract invoke --id "$CONTRACT_ID" --source demo-client --network "$NETWORK" -- get_escrow --escrow_id "$ID"
stellar contract invoke --id "$CONTRACT_ID" --source demo-client --network "$NETWORK" -- get_reputation --who "$CONTRACTOR"

cat <<EOF

Done. Open any hash above at https://stellar.expert/explorer/$NETWORK/tx/<hash>.
Contract: https://stellar.expert/explorer/$NETWORK/contract/$CONTRACT_ID

Two paths need time rather than a second signature, so they are not in this
loop (both are covered by the Rust tests and by deployments/testnet.json):
  * claim    — the contractor's release after the client misses the review window
  * reclaim  — the client's money back after a missed deadline
EOF
