/* Surety console — reads the live contract over Soroban RPC and runs an
   interactive testnet demo with throwaway keys. No build step, no backend. */

const CONFIG = {
  contract: "CAN6XELOMBNNMJCT54ATCKKNAA2SUYYTNASKQHCHVI7YAKULMTHETJ43",
  rpc: "https://soroban-testnet.stellar.org",
  passphrase: "Test SDF Network ; September 2015",
  network: "testnet",
  friendbot: "https://friendbot.stellar.org",
  token: "CDLZFC3SYJYDZT7K67VZ75HPJVIEUVNIXF47ZG2FB2RMQQVU2HHGCYSC",
  tokenLabel: "XLM",
  // Any funded account works as the simulation source; nothing is signed.
  sourceAccount: "GC6R66HVUZBMWQU2GFJEKDV7KKEYQM3FARDTVVWX4UQCEN7RJK3UR6YO",
  decimals: 7,
  maxEscrows: 12,
};

const STATUS = {
  0: { key: "funded", label: "Funded" },
  1: { key: "submitted", label: "Submitted" },
  2: { key: "released", label: "Released" },
  3: { key: "refunded", label: "Refunded" },
  4: { key: "disputed", label: "Disputed" },
  5: { key: "resolved", label: "Resolved" },
};

const sdk = window.StellarSdk;
const $ = (id) => document.getElementById(id);
const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const esc = (s) => String(s).replace(/[&<>"']/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;", "'": "&#39;" }[c]));

const short = (addr, head = 6, tail = 5) =>
  addr && addr.length > head + tail + 1 ? `${addr.slice(0, head)}…${addr.slice(-tail)}` : addr || "—";

const amount = (stroops) => {
  const n = Number(BigInt(stroops ?? 0)) / 10 ** CONFIG.decimals;
  return n.toLocaleString(undefined, { maximumFractionDigits: n < 100 ? 2 : 0 });
};

const utcDate = (secs) => {
  if (!secs) return "—";
  const d = new Date(Number(secs) * 1000);
  return d.toLocaleDateString("en-GB", { day: "2-digit", month: "short", year: "numeric" }).replace(",", "");
};

const reviewLabel = (secs) => {
  const s = Number(secs);
  if (s < 3600) return `${Math.round(s / 60)}m`;
  if (s % 3600 === 0) return `${s / 3600}h`;
  return `${(s / 3600).toFixed(1)}h`;
};

const hexOf = (bytes) => (bytes && bytes.length ? Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("") : "");

const humanStep = (step) =>
  step
    .replace(/_/g, " ")
    .replace(/\b0\b/, "")
    .replace(/\s+/g, " ")
    .trim();

function setLinks() {
  const exp = `https://stellar.expert/explorer/${CONFIG.network}`;
  const contractUrl = `${exp}/contract/${CONFIG.contract}`;
  for (const id of ["contract-short"]) {
    const el = $(id);
    if (el) { el.href = contractUrl; el.textContent = short(CONFIG.contract, 6, 4); }
  }
  const full = $("contract-full");
  if (full) { full.href = contractUrl; full.textContent = CONFIG.contract; }
}

/* ---------- chain reads ---------- */

function readClient() {
  const server = new sdk.rpc.Server(CONFIG.rpc);
  const contract = new sdk.Contract(CONFIG.contract);
  const source = new sdk.Account(CONFIG.sourceAccount, "0");
  async function call(fn, ...args) {
    const tx = new sdk.TransactionBuilder(source, {
      fee: sdk.BASE_FEE,
      networkPassphrase: CONFIG.passphrase,
    })
      .addOperation(contract.call(fn, ...args))
      .setTimeout(60)
      .build();
    const sim = await server.simulateTransaction(tx);
    if (!sim.result || !sim.result.retval) {
      throw new Error(`${fn} simulation failed${sim.error ? `: ${sim.error}` : ""}`);
    }
    return sdk.scValToNative(sim.result.retval);
  }
  return { call };
}

async function loadChain() {
  const list = $("escrow-list");
  try {
    const { call } = readClient();
    const next = Number(await call("next_id"));
    const ids = [];
    for (let id = Math.max(0, next - CONFIG.maxEscrows); id < next; id++) ids.push(id);

    const escrows = [];
    for (const id of ids.reverse()) {
      try {
        escrows.push(await call("get_escrow", sdk.nativeToScVal(BigInt(id), { type: "u64" })));
      } catch (e) {
        /* an id that never landed, skip it */
      }
    }
    renderStats(next, escrows);
    renderEscrows(escrows);
  } catch (e) {
    list.innerHTML = `<p class="loading">The contract could not be read right now (${esc(e.message || e)}). The verification log below is the recorded run.</p>`;
  }
}

function renderStats(count, escrows) {
  let locked = 0n, released = 0n, arbitrated = 0;
  for (const e of escrows) {
    locked += BigInt(e.total) - BigInt(e.settled_to_contractor) - BigInt(e.settled_to_client);
    released += BigInt(e.settled_to_contractor);
    for (const m of e.milestones) if (Number(m.status) === 5) arbitrated += 1;
  }
  $("stat-count").textContent = String(count);
  $("stat-locked").textContent = `${locked > 0n ? amount(locked) : "0"} ${CONFIG.tokenLabel}`;
  $("stat-released").textContent = `${amount(released)} ${CONFIG.tokenLabel}`;
  $("stat-disputes").textContent = String(arbitrated);
}

function renderEscrows(escrows) {
  const list = $("escrow-list");
  if (!escrows.length) {
    list.innerHTML = `<p class="loading">No escrows yet. Press “Open a demo escrow” above, or run ./scripts/demo.sh.</p>`;
    return;
  }
  list.innerHTML = escrows.map(renderEscrow).join("");
}

function renderEscrow(e) {
  const exp = `https://stellar.expert/explorer/${CONFIG.network}`;
  const parties = [
    ["Client", e.client],
    ["Contractor", e.contractor],
    ["Arbiter", e.arbiter],
  ]
    .map(
      ([role, addr]) => `<span class="party"><span class="party-role">${role}</span>
        <a class="party-addr" href="${exp}/account/${esc(addr)}" target="_blank" rel="noopener" title="${esc(addr)}">${esc(short(addr))}</a></span>`
    )
    .join("");

  const rows = e.milestones
    .map((m, i) => {
      const st = STATUS[Number(m.status)] || { key: "funded", label: String(m.status) };
      const raw = hexOf(m.evidence);
      const evidence = raw && !/^0+$/.test(raw) ? raw : null;
      const paid = BigInt(m.paid_to_contractor) + BigInt(m.paid_to_client);
      return `<tr>
        <td class="num">${i}</td>
        <td class="num">${amount(m.amount)} ${CONFIG.tokenLabel}</td>
        <td class="dim">${esc(utcDate(m.deadline))}</td>
        <td class="dim">${reviewLabel(m.review_window)}</td>
        <td><span class="pill ${st.key}">${esc(st.label)}</span></td>
        <td class="hash">${evidence ? `${esc(evidence.slice(0, 12))}…` : "—"}</td>
        <td class="num dim">${paid > 0n ? amount(paid) : "—"}</td>
      </tr>`;
    })
    .join("");

  const settled = BigInt(e.settled_to_contractor) + BigInt(e.settled_to_client);
  return `<article class="escrow">
    <div class="escrow-head">
      <div>
        <p class="escrow-id">Escrow #${Number(e.id)} · opened ${esc(utcDate(e.created_at))} · ${e.funded ? "funded" : "not funded yet"}</p>
        <div class="escrow-total">${amount(e.total)}<small>${CONFIG.tokenLabel} total</small></div>
        <p class="escrow-sub">${amount(e.settled_to_contractor)} to the contractor · ${amount(e.settled_to_client)} back to the client</p>
      </div>
      <div style="text-align:right">
        <span class="pill ${settled >= BigInt(e.total) ? "released" : "funded"}">${settled >= BigInt(e.total) ? "settled" : "open"}</span>
        <p class="escrow-sub">${amount(BigInt(e.total) - settled)} still held</p>
      </div>
    </div>
    <div class="escrow-parties">${parties}</div>
    <table class="milestones">
      <thead><tr><th>#</th><th>Amount</th><th>Deadline</th><th>Review</th><th>Status</th><th>Evidence</th><th>Paid</th></tr></thead>
      <tbody>${rows}</tbody>
    </table>
  </article>`;
}

/* ---------- verification log ---------- */

async function loadVerification() {
  const body = $("verify-body");
  try {
    const sources = [
      "data.json",
      "https://raw.githubusercontent.com/Hoya1203/surety-escrow/main/deployments/testnet.json",
    ];
    let data = null;
    for (const url of sources) {
      try {
        const res = await fetch(url, { cache: "no-store" });
        if (res.ok) { data = await res.json(); break; }
      } catch (e) { /* try the next source */ }
    }
    if (!data) throw new Error("no source reachable");
    body.innerHTML = data.steps
      .map(
        (s) => `<tr>
        <td class="step">${esc(humanStep(s.step))}</td>
        <td class="num">${esc(s.ledger)}</td>
        <td class="num">${esc(String(s.created_at).replace("T", " ").replace("Z", " UTC"))}</td>
        <td class="hash"><a href="${esc(s.url)}" target="_blank" rel="noopener">${esc(s.hash)}</a></td>
      </tr>`
      )
      .join("");
  } catch (e) {
    body.innerHTML = `<tr><td colspan="4" class="loading">data.json unavailable (${esc(e.message || e)}) — the same record is in the repository at deployments/testnet.json.</td></tr>`;
  }
}

/* ---------- interactive demo ---------- */

const logEl = () => $("demo-log");

function log(line, cls) {
  const el = logEl();
  el.hidden = false;
  el.insertAdjacentHTML("beforeend", `${cls ? `<span class="${cls}">` : "<span>"}${line}</span>\n`);
  el.scrollTop = el.scrollHeight;
}

function txLine(label, hash) {
  log(`${label} → https://stellar.expert/explorer/${CONFIG.network}/tx/${hash}`);
}

async function fundAccount(pub) {
  for (let attempt = 0; attempt < 3; attempt++) {
    const res = await fetch(`${CONFIG.friendbot}/?addr=${encodeURIComponent(pub)}`);
    if (res.ok) return;
    if (res.status === 429) { await sleep(2000 * (attempt + 1)); continue; }
    throw new Error(`faucet refused (${res.status})`);
  }
  throw new Error("faucet is rate-limited right now — the CLI path in “Run it yourself” always works");
}

function milestoneScVal(m) {
  const entry = (key, val) => new sdk.xdr.ScMapEntry({ key: sdk.xdr.ScVal.scvSymbol(key), val });
  return sdk.xdr.ScVal.scvMap([
    entry("amount", sdk.nativeToScVal(BigInt(m.amount), { type: "i128" })),
    entry("deadline", sdk.nativeToScVal(BigInt(m.deadline), { type: "u64" })),
    entry("review_window", sdk.nativeToScVal(BigInt(m.review_window), { type: "u64" })),
  ]);
}

async function invoke(server, contract, kp, fn, args) {
  const account = await server.getAccount(kp.publicKey());
  const tx = new sdk.TransactionBuilder(account, {
    fee: sdk.BASE_FEE,
    networkPassphrase: CONFIG.passphrase,
  })
    .addOperation(contract.call(fn, ...args))
    .setTimeout(180)
    .build();
  const prepared = await server.prepareTransaction(tx);
  prepared.sign(kp);
  const sent = await server.sendTransaction(prepared);
  if (sent.status === "ERROR") throw new Error(`${fn} rejected: ${JSON.stringify(sent.errorResult)}`);
  let res = await server.getTransaction(sent.hash);
  for (let i = 0; i < 30 && res.status === "NOT_FOUND"; i++) {
    await sleep(1000);
    res = await server.getTransaction(sent.hash);
  }
  if (res.status !== "SUCCESS") throw new Error(`${fn} did not land (${res.status}) — ${sent.hash}`);
  return { hash: sent.hash, value: res.returnValue ? sdk.scValToNative(res.returnValue) : null };
}

async function runDemo() {
  const btn = $("demo-run");
  if (!sdk) { log("The Stellar SDK could not load — check the network and reload.", "bad"); return; }
  btn.disabled = true;
  const label = btn.textContent;
  btn.textContent = "Working…";
  logEl().hidden = false;
  logEl().innerHTML = "";
  try {
    const server = new sdk.rpc.Server(CONFIG.rpc);
    const contract = new sdk.Contract(CONFIG.contract);
    const client = sdk.Keypair.random();
    const contractor = sdk.Keypair.random();
    const arbiter = sdk.Keypair.random();
    log(`three throwaway testnet keys generated`);
    log(`client      ${client.publicKey()}`);
    log(`contractor  ${contractor.publicKey()}`);
    log(`arbiter     ${arbiter.publicKey()}`);

    log(`funding them from the faucet…`);
    await fundAccount(client.publicKey());
    await fundAccount(contractor.publicKey());
    await fundAccount(arbiter.publicKey());
    log(`funded — 10,000 testnet XLM each`);

    const now = Math.floor(Date.now() / 1000);
    const specs = [
      { amount: 400000000n, deadline: now + 30 * 86400, review_window: 3600 },
      { amount: 250000000n, deadline: now + 60 * 86400, review_window: 3600 },
    ];
    const created = await invoke(server, contract, client, "create_escrow", [
      new sdk.Address(client.publicKey()).toScVal(),
      new sdk.Address(contractor.publicKey()).toScVal(),
      new sdk.Address(arbiter.publicKey()).toScVal(),
      new sdk.Address(CONFIG.token).toScVal(),
      sdk.xdr.ScVal.scvVec(specs.map(milestoneScVal)),
    ]);
    txLine("create_escrow (65 XLM over two milestones)", created.hash);
    const id = BigInt(created.value);

    const funded = await invoke(server, contract, client, "fund", [sdk.nativeToScVal(id, { type: "u64" })]);
    txLine("fund (the whole value locked in the contract)", funded.hash);

    const evidence = crypto.getRandomValues(new Uint8Array(32));
    const evidenceHex = Array.from(evidence, (b) => b.toString(16).padStart(2, "0")).join("");
    const submitted = await invoke(server, contract, contractor, "submit", [
      sdk.nativeToScVal(id, { type: "u64" }),
      sdk.nativeToScVal(0, { type: "u32" }),
      sdk.nativeToScVal(evidence, { type: "bytes" }),
    ]);
    txLine("submit (contractor's fingerprint of the delivery)", submitted.hash);
    log(`evidence    ${evidenceHex}`);

    const approved = await invoke(server, contract, client, "approve", [
      sdk.nativeToScVal(id, { type: "u64" }),
      sdk.nativeToScVal(0, { type: "u32" }),
    ]);
    txLine("approve (40 XLM released to the contractor)", approved.hash);

    log(`done — escrow #${id} is live and now shown at the top of “Live escrows”.`);
    await loadChain();
  } catch (e) {
    log(`stopped: ${e.message || e}`, "bad");
    log("Nothing of yours was touched; the demo keys only ever held testnet XLM.", "bad");
  } finally {
    btn.disabled = false;
    btn.textContent = label;
  }
}

/* ---------- boot ---------- */

document.addEventListener("DOMContentLoaded", () => {
  setLinks();
  if (window.StellarSdk) {
    loadChain();
    $("demo-run").addEventListener("click", runDemo);
  } else {
    $("escrow-list").innerHTML = `<p class="loading">The Stellar SDK could not load from the CDN. The verification log below is the recorded run.</p>`;
    $("demo-run").disabled = true;
  }
  loadVerification();
});
