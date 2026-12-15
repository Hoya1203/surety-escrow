use super::*;
use soroban_sdk::{
    testutils::{Address as _, Ledger},
    token, Address, BytesN, Env, Vec,
};

struct Fixture {
    env: Env,
    id: Address,
    token: Address,
    client: Address,
    contractor: Address,
    arbiter: Address,
}

impl Fixture {
    fn new() -> Self {
        let env = Env::default();
        env.mock_all_auths();

        let admin = Address::generate(&env);
        let sac = env.register_stellar_asset_contract_v2(admin);
        let token = sac.address();

        let client = Address::generate(&env);
        let contractor = Address::generate(&env);
        let arbiter = Address::generate(&env);

        token::StellarAssetClient::new(&env, &token).mint(&client, &100_000);
        token::StellarAssetClient::new(&env, &token).mint(&contractor, &1);

        let id = env.register(Surety, ());
        Fixture {
            env,
            id,
            token,
            client,
            contractor,
            arbiter,
        }
    }

    fn surety(&self) -> SuretyClient<'_> {
        SuretyClient::new(&self.env, &self.id)
    }

    fn balance(&self, who: &Address) -> i128 {
        token::Client::new(&self.env, &self.token).balance(who)
    }

    fn specs(&self, amounts: &[i128]) -> Vec<MilestoneSpec> {
        let mut v = Vec::new(&self.env);
        for (i, amount) in amounts.iter().enumerate() {
            v.push_back(MilestoneSpec {
                amount: *amount,
                deadline: 10_000 + (i as u64) * 1_000,
                review_window: 3 * 24 * 60 * 60,
            });
        }
        v
    }

    /// A funded escrow with two milestones [600, 400].
    fn funded(&self) -> u64 {
        let id = self.surety().create_escrow(
            &self.client,
            &self.contractor,
            &self.arbiter,
            &self.token,
            &self.specs(&[600, 400]),
        );
        self.surety().fund(&id);
        id
    }

    fn evidence(&self, byte: u8) -> BytesN<32> {
        BytesN::from_array(&self.env, &[byte; 32])
    }
}

#[test]
fn create_escrow_records_parties_and_terms() {
    let f = Fixture::new();
    let id = f.surety().create_escrow(
        &f.client,
        &f.contractor,
        &f.arbiter,
        &f.token,
        &f.specs(&[600, 400]),
    );

    assert_eq!(id, 0);
    assert_eq!(f.surety().next_id(), 1);
    assert_eq!(f.surety().version(), 1);

    let escrow = f.surety().get_escrow(&id);
    assert_eq!(escrow.client, f.client);
    assert_eq!(escrow.contractor, f.contractor);
    assert_eq!(escrow.arbiter, f.arbiter);
    assert_eq!(escrow.token, f.token);
    assert_eq!(escrow.total, 1_000);
    assert_eq!(escrow.funded, false);
    assert_eq!(escrow.milestones.len(), 2);
    assert_eq!(escrow.milestones.get(0).unwrap().amount, 600);
    assert_eq!(escrow.milestones.get(1).unwrap().status, Status::Funded);
}

#[test]
fn fund_moves_the_whole_contract_value_into_the_escrow() {
    let f = Fixture::new();
    let id = f.surety().create_escrow(
        &f.client,
        &f.contractor,
        &f.arbiter,
        &f.token,
        &f.specs(&[600, 400]),
    );

    let paid = f.surety().fund(&id);

    assert_eq!(paid, 1_000);
    assert_eq!(f.balance(&f.client), 99_000);
    assert_eq!(f.balance(&f.id), 1_000);
    assert_eq!(f.surety().get_escrow(&id).funded, true);
}

#[test]
fn funding_twice_is_rejected() {
    let f = Fixture::new();
    let id = f.funded();

    assert_eq!(f.surety().try_fund(&id), Err(Ok(Error::InvalidState)));
}

#[test]
fn submit_records_the_evidence_fingerprint() {
    let f = Fixture::new();
    let id = f.funded();
    let evidence = f.evidence(7);

    f.env.ledger().set_timestamp(1_000);
    f.surety().submit(&id, &0, &evidence);

    let milestone = f.surety().get_escrow(&id).milestones.get(0).unwrap();
    assert_eq!(milestone.status, Status::Submitted);
    assert_eq!(milestone.evidence, evidence);
    assert_eq!(milestone.submitted_at, 1_000);
}

#[test]
fn submit_before_funding_is_rejected() {
    let f = Fixture::new();
    let id = f.surety().create_escrow(
        &f.client,
        &f.contractor,
        &f.arbiter,
        &f.token,
        &f.specs(&[600]),
    );

    assert_eq!(
        f.surety().try_submit(&id, &0, &f.evidence(1)),
        Err(Ok(Error::InvalidState))
    );
}

#[test]
fn empty_evidence_is_rejected() {
    let f = Fixture::new();
    let id = f.funded();

    assert_eq!(
        f.surety().try_submit(&id, &0, &f.evidence(0)),
        Err(Ok(Error::InvalidEvidence))
    );
}

#[test]
fn approve_pays_the_contractor_and_builds_reputation() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(9));

    let paid = f.surety().approve(&id, &0);

    assert_eq!(paid, 600);
    assert_eq!(f.balance(&f.contractor), 601);
    assert_eq!(f.balance(&f.id), 400);
    assert_eq!(
        f.surety().get_escrow(&id).milestones.get(0).unwrap().status,
        Status::Released
    );

    let rep = f.surety().get_reputation(&f.contractor);
    assert_eq!(rep.released_count, 1);
    assert_eq!(rep.released_volume, 600);
}

#[test]
fn a_milestone_cannot_be_paid_out_twice() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(4));
    f.surety().approve(&id, &0);

    assert_eq!(f.surety().try_approve(&id, &0), Err(Ok(Error::InvalidState)));
}

#[test]
fn silence_after_the_review_window_releases_the_milestone() {
    let f = Fixture::new();
    let id = f.funded();

    f.env.ledger().set_timestamp(1_000);
    f.surety().submit(&id, &1, &f.evidence(3));

    // Too early: the client still has the full review window.
    f.env.ledger().set_timestamp(1_000 + 3 * 24 * 60 * 60 - 1);
    assert_eq!(f.surety().try_claim(&id, &1), Err(Ok(Error::TooEarly)));

    f.env.ledger().set_timestamp(1_000 + 3 * 24 * 60 * 60);
    let claimed = f.surety().claim(&id, &1);

    assert_eq!(claimed, 400);
    assert_eq!(f.balance(&f.contractor), 401);
    assert_eq!(
        f.surety().get_escrow(&id).milestones.get(1).unwrap().status,
        Status::Released
    );
}

#[test]
fn a_dispute_can_be_split_by_the_arbiter() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(5));
    f.surety().dispute(&id, &0, &f.client);

    assert_eq!(
        f.surety().get_escrow(&id).milestones.get(0).unwrap().status,
        Status::Disputed
    );

    f.surety().resolve(&id, &0, &6_000);

    let milestone = f.surety().get_escrow(&id).milestones.get(0).unwrap();
    assert_eq!(milestone.status, Status::Resolved);
    assert_eq!(milestone.paid_to_contractor, 360);
    assert_eq!(milestone.paid_to_client, 240);
    assert_eq!(f.balance(&f.contractor), 361);
    assert_eq!(f.balance(&f.client), 99_240);
}

#[test]
fn an_invalid_split_is_rejected() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(5));
    f.surety().dispute(&id, &0, &f.contractor);

    assert_eq!(
        f.surety().try_resolve(&id, &0, &10_001),
        Err(Ok(Error::InvalidSplit))
    );
}

#[test]
fn only_a_party_to_the_escrow_can_dispute() {
    let f = Fixture::new();
    let id = f.funded();
    let outsider = Address::generate(&f.env);
    f.surety().submit(&id, &0, &f.evidence(5));

    assert_eq!(
        f.surety().try_dispute(&id, &0, &outsider),
        Err(Ok(Error::NotParty))
    );
}

#[test]
fn the_client_reclaims_an_undelivered_milestone_after_the_deadline() {
    let f = Fixture::new();
    let id = f.funded();

    // deadline of milestone 0 is 10_000
    f.env.ledger().set_timestamp(10_000);
    assert_eq!(f.surety().try_reclaim(&id, &0), Err(Ok(Error::DeadlinePassed)));

    f.env.ledger().set_timestamp(10_001);
    let back = f.surety().reclaim(&id, &0);

    assert_eq!(back, 600);
    assert_eq!(f.balance(&f.client), 99_600);
    assert_eq!(
        f.surety().get_escrow(&id).milestones.get(0).unwrap().status,
        Status::Refunded
    );
    assert_eq!(f.surety().get_reputation(&f.contractor).refunded_count, 1);
}

#[test]
fn a_submitted_milestone_cannot_be_reclaimed() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(6));
    f.env.ledger().set_timestamp(20_000);

    assert_eq!(f.surety().try_reclaim(&id, &0), Err(Ok(Error::InvalidState)));
}

#[test]
fn escrow_terms_are_validated() {
    let f = Fixture::new();

    let empty: Vec<MilestoneSpec> = Vec::new(&f.env);
    assert_eq!(
        f.surety().try_create_escrow(
            &f.client,
            &f.contractor,
            &f.arbiter,
            &f.token,
            &empty
        ),
        Err(Ok(Error::InvalidMilestones))
    );

    let mut zero = Vec::new(&f.env);
    zero.push_back(MilestoneSpec {
        amount: 0,
        deadline: 1_000,
        review_window: 60,
    });
    assert_eq!(
        f.surety().try_create_escrow(
            &f.client,
            &f.contractor,
            &f.arbiter,
            &f.token,
            &zero
        ),
        Err(Ok(Error::InvalidAmount))
    );
}

#[test]
fn an_unknown_escrow_is_not_found() {
    let f = Fixture::new();

    assert!(matches!(
        f.surety().try_get_escrow(&99),
        Err(Ok(Error::EscrowNotFound))
    ));
}

#[test]
#[should_panic]
fn approval_without_the_clients_signature_fails() {
    let f = Fixture::new();
    let id = f.funded();
    f.surety().submit(&id, &0, &f.evidence(8));

    // Drop the blanket mock auths: nobody has signed anything now.
    f.env.mock_auths(&[]);
    f.surety().approve(&id, &0);
}
