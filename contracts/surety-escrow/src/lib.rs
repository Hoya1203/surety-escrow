//! Surety — milestone escrow for cross-border contract work, settled on Stellar.
//!
//! One deployed contract serves many escrows. Each escrow locks a client's funds
//! in any Stellar Asset Contract (SAC) token — USDC on mainnet, the native asset
//! on testnet — and releases them milestone by milestone against evidence.
//!
//! Settlement rules, per milestone:
//!   * the client funds the escrow once, up front;
//!   * the contractor submits a 32-byte evidence hash (a fingerprint of the
//!     delivered work, kept on chain so it cannot be swapped later);
//!   * approval by the client pays the milestone immediately;
//!   * if the client stays silent past the review window, the contractor can
//!     claim it — silence is treated as acceptance, so a payment cannot be
//!     held hostage by inaction;
//!   * the client can open a dispute until the milestone pays out, and the
//!     named independent arbiter splits it by basis points;
//!   * if nothing is ever delivered by the deadline, the client reclaims the
//!     milestone.
//!
//! Every settlement also feeds a per-address reputation record that other
//! contracts can read, so a contractor's finished work travels with them.

#![no_std]

#[cfg(test)]
mod test;

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, token, Address, BytesN, Env,
    Vec,
};

/// Basis points used for the arbiter's split (100% == 10_000 bps).
pub const BPS_DENOMINATOR: u32 = 10_000;

// Entry lifetime: bump anything read or written to a year out, so an escrow
// that sits in review is never archived out from under the parties.
const TTL_THRESHOLD: u32 = 60 * 60 * 24 * 30 / 5; // ~30 days of ledgers
const TTL_EXTEND_TO: u32 = 60 * 60 * 24 * 365 / 5; // ~1 year of ledgers

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq, PartialOrd, Ord)]
#[repr(u32)]
pub enum Error {
    NotInitialized = 1,
    EscrowNotFound = 2,
    InvalidMilestones = 3,
    InvalidState = 4,
    InvalidAmount = 5,
    InvalidSplit = 6,
    InvalidEvidence = 7,
    TooEarly = 8,
    NotParty = 9,
    DeadlinePassed = 10,
}

/// Lifecycle of a single milestone.
#[contracttype]
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Status {
    /// Escrow is funded and this milestone is waiting for delivery.
    Funded = 0,
    /// The contractor submitted evidence; the client is reviewing.
    Submitted = 1,
    /// Paid out to the contractor.
    Released = 2,
    /// Paid back to the client (deadline missed, or the arbiter awarded nothing).
    Refunded = 3,
    /// Under arbitration.
    Disputed = 4,
    /// Split by the arbiter.
    Resolved = 5,
}

/// What the client asks for when opening an escrow.
#[contracttype]
#[derive(Clone, Debug)]
pub struct MilestoneSpec {
    pub amount: i128,
    /// Unix seconds by which the contractor must deliver; after this the client
    /// may reclaim the milestone.
    pub deadline: u64,
    /// Seconds the client has to review a submission before the contractor can
    /// claim it by silence.
    pub review_window: u64,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct Milestone {
    pub amount: i128,
    pub deadline: u64,
    pub review_window: u64,
    pub status: Status,
    /// Zeroed until the contractor submits.
    pub evidence: BytesN<32>,
    pub submitted_at: u64,
    pub paid_to_contractor: i128,
    pub paid_to_client: i128,
}

#[contracttype]
#[derive(Clone, Debug)]
pub struct Escrow {
    pub id: u64,
    pub client: Address,
    pub contractor: Address,
    pub arbiter: Address,
    pub token: Address,
    pub total: i128,
    pub funded: bool,
    pub created_at: u64,
    pub settled_to_contractor: i128,
    pub settled_to_client: i128,
    pub milestones: Vec<Milestone>,
}

/// Portable settlement record, readable by any other contract.
#[contracttype]
#[derive(Clone, Debug, Default)]
pub struct Reputation {
    pub released_count: u32,
    pub released_volume: i128,
    pub refunded_count: u32,
}

#[contracttype]
pub enum DataKey {
    NextId,
    Escrow(u64),
    Reputation(Address),
}

fn load(env: &Env, id: u64) -> Result<Escrow, Error> {
    let key = DataKey::Escrow(id);
    let escrow: Escrow = env
        .storage()
        .persistent()
        .get(&key)
        .ok_or(Error::EscrowNotFound)?;
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
    Ok(escrow)
}

fn save(env: &Env, escrow: &Escrow) {
    let key = DataKey::Escrow(escrow.id);
    env.storage().persistent().set(&key, escrow);
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

fn milestone_mut(escrow: &mut Escrow, index: u32) -> Result<Milestone, Error> {
    escrow
        .milestones
        .get(index)
        .ok_or(Error::InvalidMilestones)
}

fn put_milestone(escrow: &mut Escrow, index: u32, milestone: &Milestone) {
    escrow.milestones.set(index, milestone.clone());
}

fn record(
    env: &Env,
    who: &Address,
    released: bool,
    volume: i128,
) {
    let key = DataKey::Reputation(who.clone());
    let mut rep: Reputation = env
        .storage()
        .persistent()
        .get(&key)
        .unwrap_or(Reputation {
            released_count: 0,
            released_volume: 0,
            refunded_count: 0,
        });
    if released {
        rep.released_count += 1;
        rep.released_volume += volume;
    } else {
        rep.refunded_count += 1;
    }
    env.storage().persistent().set(&key, &rep);
    env.storage()
        .persistent()
        .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
}

#[contract]
pub struct Surety;

#[contractimpl]
impl Surety {
    /// Open an escrow. The client signs; nothing moves until [`fund`] is called.
    pub fn create_escrow(
        env: Env,
        client: Address,
        contractor: Address,
        arbiter: Address,
        token: Address,
        milestones: Vec<MilestoneSpec>,
    ) -> Result<u64, Error> {
        client.require_auth();

        if milestones.is_empty() {
            return Err(Error::InvalidMilestones);
        }

        let now = env.ledger().timestamp();
        let mut total: i128 = 0;
        let mut stored: Vec<Milestone> = Vec::new(&env);
        for spec in milestones.iter() {
            if spec.amount <= 0 || spec.review_window == 0 {
                return Err(Error::InvalidAmount);
            }
            total += spec.amount;
            stored.push_back(Milestone {
                amount: spec.amount,
                deadline: spec.deadline,
                review_window: spec.review_window,
                status: Status::Funded,
                evidence: BytesN::from_array(&env, &[0u8; 32]),
                submitted_at: 0,
                paid_to_contractor: 0,
                paid_to_client: 0,
            });
        }

        let id: u64 = env.storage().instance().get(&DataKey::NextId).unwrap_or(0);
        env.storage().instance().set(&DataKey::NextId, &(id + 1));

        let escrow = Escrow {
            id,
            client: client.clone(),
            contractor: contractor.clone(),
            arbiter: arbiter.clone(),
            token: token.clone(),
            total,
            funded: false,
            created_at: now,
            settled_to_contractor: 0,
            settled_to_client: 0,
            milestones: stored,
        };
        save(&env, &escrow);

        env.events().publish(
            (symbol_short!("created"), id),
            (client, contractor, arbiter, token, total),
        );
        Ok(id)
    }

    /// Move the whole contract value into the escrow. Signed by the client.
    pub fn fund(env: Env, escrow_id: u64) -> Result<i128, Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.client.require_auth();

        if escrow.funded {
            return Err(Error::InvalidState);
        }
        escrow.funded = true;

        token::Client::new(&env, &escrow.token).transfer(
            &escrow.client,
            &env.current_contract_address(),
            &escrow.total,
        );

        save(&env, &escrow);
        env.events()
            .publish((symbol_short!("funded"), escrow_id), (escrow.total,));
        Ok(escrow.total)
    }

    /// Contractor commits the fingerprint of the delivered work.
    pub fn submit(
        env: Env,
        escrow_id: u64,
        index: u32,
        evidence: BytesN<32>,
    ) -> Result<(), Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.contractor.require_auth();

        if !escrow.funded {
            return Err(Error::InvalidState);
        }
        if evidence == BytesN::from_array(&env, &[0u8; 32]) {
            return Err(Error::InvalidEvidence);
        }

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Funded {
            return Err(Error::InvalidState);
        }
        milestone.status = Status::Submitted;
        milestone.evidence = evidence;
        milestone.submitted_at = env.ledger().timestamp();
        put_milestone(&mut escrow, index, &milestone);

        save(&env, &escrow);
        env.events().publish(
            (symbol_short!("submit"), escrow_id),
            (index, milestone.submitted_at),
        );
        Ok(())
    }

    /// Client accepts the work: the milestone pays out at once.
    pub fn approve(env: Env, escrow_id: u64, index: u32) -> Result<i128, Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.client.require_auth();

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Submitted {
            return Err(Error::InvalidState);
        }

        let amount = milestone.amount;
        token::Client::new(&env, &escrow.token).transfer(
            &env.current_contract_address(),
            &escrow.contractor,
            &amount,
        );

        milestone.status = Status::Released;
        milestone.paid_to_contractor = amount;
        put_milestone(&mut escrow, index, &milestone);

        escrow.settled_to_contractor += amount;
        save(&env, &escrow);
        record(&env, &escrow.contractor, true, amount);

        env.events().publish(
            (symbol_short!("release"), escrow_id),
            (index, amount, symbol_short!("approve")),
        );
        Ok(amount)
    }

    /// Contractor claims a submitted milestone the client left unreviewed past
    /// the review window. Silence is acceptance.
    pub fn claim(env: Env, escrow_id: u64, index: u32) -> Result<i128, Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.contractor.require_auth();

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Submitted {
            return Err(Error::InvalidState);
        }
        let due = milestone.submitted_at + milestone.review_window;
        if env.ledger().timestamp() < due {
            return Err(Error::TooEarly);
        }

        let amount = milestone.amount;
        token::Client::new(&env, &escrow.token).transfer(
            &env.current_contract_address(),
            &escrow.contractor,
            &amount,
        );

        milestone.status = Status::Released;
        milestone.paid_to_contractor = amount;
        put_milestone(&mut escrow, index, &milestone);

        escrow.settled_to_contractor += amount;
        save(&env, &escrow);
        record(&env, &escrow.contractor, true, amount);

        env.events().publish(
            (symbol_short!("release"), escrow_id),
            (index, amount, symbol_short!("silence")),
        );
        Ok(amount)
    }

    /// Either party escalates a submitted milestone to the arbiter.
    pub fn dispute(env: Env, escrow_id: u64, index: u32, by: Address) -> Result<(), Error> {
        let mut escrow = load(&env, escrow_id)?;

        if by != escrow.client && by != escrow.contractor {
            return Err(Error::NotParty);
        }
        by.require_auth();

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Submitted {
            return Err(Error::InvalidState);
        }
        milestone.status = Status::Disputed;
        put_milestone(&mut escrow, index, &milestone);

        save(&env, &escrow);
        env.events()
            .publish((symbol_short!("dispute"), escrow_id), (index, by));
        Ok(())
    }

    /// Arbiter settles a dispute: `to_contractor_bps` of the milestone to the
    /// contractor, the rest back to the client.
    pub fn resolve(
        env: Env,
        escrow_id: u64,
        index: u32,
        to_contractor_bps: u32,
    ) -> Result<(), Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.arbiter.require_auth();

        if to_contractor_bps > BPS_DENOMINATOR {
            return Err(Error::InvalidSplit);
        }

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Disputed {
            return Err(Error::InvalidState);
        }

        let amount = milestone.amount;
        let to_contractor = amount * (to_contractor_bps as i128) / (BPS_DENOMINATOR as i128);
        let to_client = amount - to_contractor;
        let token_client = token::Client::new(&env, &escrow.token);
        let this = env.current_contract_address();

        if to_contractor > 0 {
            token_client.transfer(&this, &escrow.contractor, &to_contractor);
            record(&env, &escrow.contractor, true, to_contractor);
        }
        if to_client > 0 {
            token_client.transfer(&this, &escrow.client, &to_client);
            record(&env, &escrow.client, false, to_client);
        }

        milestone.status = Status::Resolved;
        milestone.paid_to_contractor = to_contractor;
        milestone.paid_to_client = to_client;
        put_milestone(&mut escrow, index, &milestone);

        escrow.settled_to_contractor += to_contractor;
        escrow.settled_to_client += to_client;
        save(&env, &escrow);

        env.events().publish(
            (symbol_short!("resolve"), escrow_id),
            (index, to_contractor, to_client),
        );
        Ok(())
    }

    /// Nothing delivered and the deadline has passed: the client takes the
    /// milestone back.
    pub fn reclaim(env: Env, escrow_id: u64, index: u32) -> Result<i128, Error> {
        let mut escrow = load(&env, escrow_id)?;
        escrow.client.require_auth();

        let mut milestone = milestone_mut(&mut escrow, index)?;
        if milestone.status != Status::Funded {
            return Err(Error::InvalidState);
        }
        if env.ledger().timestamp() <= milestone.deadline {
            return Err(Error::DeadlinePassed);
        }

        let amount = milestone.amount;
        token::Client::new(&env, &escrow.token).transfer(
            &env.current_contract_address(),
            &escrow.client,
            &amount,
        );

        milestone.status = Status::Refunded;
        milestone.paid_to_client = amount;
        put_milestone(&mut escrow, index, &milestone);

        escrow.settled_to_client += amount;
        save(&env, &escrow);
        record(&env, &escrow.contractor, false, amount);

        env.events()
            .publish((symbol_short!("refund"), escrow_id), (index, amount));
        Ok(amount)
    }

    // ---- views -----------------------------------------------------------

    pub fn get_escrow(env: Env, escrow_id: u64) -> Result<Escrow, Error> {
        load(&env, escrow_id)
    }

    pub fn get_reputation(env: Env, who: Address) -> Reputation {
        let key = DataKey::Reputation(who.clone());
        let rep: Reputation = env
            .storage()
            .persistent()
            .get(&key)
            .unwrap_or(Reputation {
                released_count: 0,
                released_volume: 0,
                refunded_count: 0,
            });
        if env.storage().persistent().has(&key) {
            env.storage()
                .persistent()
                .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
        }
        rep
    }

    /// Number of escrows opened so far; the next id to be handed out.
    pub fn next_id(env: Env) -> u64 {
        env.storage().instance().get(&DataKey::NextId).unwrap_or(0)
    }

    pub fn version(_env: Env) -> u32 {
        1
    }
}
