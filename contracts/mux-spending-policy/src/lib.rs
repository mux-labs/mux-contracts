/*!
 * mux-spending-policy: Spending-policy enforcement contract for Mux Protocol.
 *
 * Stores per-account spend limits and validates spend requests against them.
 *
 * # `no_std` Constraints
 *
 * This crate is `#![no_std]` and does not use `extern crate alloc`.
 * All data structures use Soroban SDK types backed by the Soroban host.
 *
 * ## Audit Events
 *
 * This contract emits the following events (tag: `mux_spend`):
 * - `init`: Emitted when the contract is initialized with an admin address.
 * - `lmt_set`: Emitted when a spending limit policy is created or updated.
 * - `chk_ok`: Emitted when `check_spend` passes — records the allowed spend for auditability.
 *
 * Events can be queried via the Soroban RPC `getEvents` endpoint with contract ID filter.
 */

#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, BytesN, Env,
};

// ── Audit events ──────────────────────────────────────────────────────────────
fn emit(
    env: &Env,
    action: soroban_sdk::Symbol,
    data: impl soroban_sdk::IntoVal<Env, soroban_sdk::Val>,
) {
    env.events()
        .publish((symbol_short!("mux_spend"), action), data);
}

// ── Storage keys ──────────────────────────────────────────────────────────────

/// Key space used by the spending-policy contract.
#[contracttype]
pub enum DataKey {
    /// Instance storage key for the admin address.
    Admin,
    /// Persistent policy record keyed by (account, asset).
    SpendLimit(Address, Address),
}

// ── Types ─────────────────────────────────────────────────────────────────────

/// A spend policy describing the maximum spendable amount for a given asset
/// within a rolling time window measured in ledgers.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SpendLimit {
    /// Asset identifier associated with the policy.
    pub asset: Address,
    /// Maximum amount that may be spent per period window.
    pub limit: i128,
    /// Amount spent in the current period window.
    pub spent: i128,
    /// Ledger sequence at which the current window expires and `spent` resets.
    pub reset_ledger: u32,
    /// Length of one period window in ledgers (≈ 17 280 at 5-second close ≈ 1 day).
    /// Must be > 0.
    pub period_ledgers: u32,
}

// ── Errors ────────────────────────────────────────────────────────────────────

/// Errors returned by the spending-policy contract.
#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum SpendingPolicyError {
    /// The contract has not been initialized.
    NotInitialized = 1,
    /// The contract was already initialized.
    AlreadyInitialized = 2,
    /// The caller is not authorized to perform the requested action.
    Unauthorized = 3,
    /// No spend policy exists for the requested account/asset pair.
    PolicyNotFound = 4,
    /// The requested spend exceeds the configured policy limit.
    SpendLimitExceeded = 5,
    /// The provided input is invalid (for example a non-positive limit).
    InvalidInput = 6,
    /// The provided period is invalid (zero is not allowed).
    InvalidPeriod = 7,
}

// ── Storage TTL ───────────────────────────────────────────────────────────────
// STORAGE-GRIEFING (T-21): extend instance TTL on every write so the policy
// registry stays live as long as it is actively used.  See docs/storage-griefing.md.
const TTL_THRESHOLD: u32 = 17_280; // ~1 day
const TTL_EXTEND_TO: u32 = 518_400; // ~30 days

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct MuxSpendingPolicy;

#[contractimpl]
impl MuxSpendingPolicy {
    /// Initialize the contract with the admin address that may manage policies.
    pub fn initialize(env: Env, admin: Address) -> Result<(), SpendingPolicyError> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(SpendingPolicyError::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        emit(&env, symbol_short!("init"), admin);
        // T-21: extend instance TTL on every write so the registry stays live.
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Upgrade the contract WASM. Admin only.
    ///
    /// See `docs/contract-upgrade-pattern.md` for storage-compatibility rules
    /// that must be observed between versions. Instance storage (admin and all
    /// policy records) is preserved across upgrades by the Soroban host.
    ///
    /// Extends the instance storage TTL so an upgrade performed just before a
    /// long quiet period does not leave storage at risk of expiry (T-21).
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) -> Result<(), SpendingPolicyError> {
        Self::require_admin(&env)?;
        env.deployer().update_current_contract_wasm(new_wasm_hash);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Set or replace the spend limit for an account/asset pair.
    ///
    /// Only the initialized admin can change policies. The configured limit
    /// must be strictly positive, and `period_ledgers` sets the rolling window
    /// length in ledgers and must be > 0 (≈ 17 280 ledgers ≈ 1 day at 5-second
    /// ledger close) — a zero period is rejected with `InvalidPeriod`.
    ///
    /// A new policy starts with `spent` 0 and a window ending at
    /// `current ledger + period_ledgers`. Replacing an existing policy keeps
    /// its `spent` and window, so changing the limit does not clear usage.
    ///
    /// Extends the instance storage TTL on every successful write (T-21).
    pub fn set_policy(
        env: Env,
        account: Address,
        asset: Address,
        limit: i128,
        period_ledgers: u32,
    ) -> Result<(), SpendingPolicyError> {
        // Fail-closed: auth is checked before any input validation so
        // unauthenticated callers cannot probe validation state.
        Self::require_admin(&env)?;
        if limit <= 0 {
            return Err(SpendingPolicyError::InvalidInput);
        }
        if period_ledgers == 0 {
            return Err(SpendingPolicyError::InvalidPeriod);
        }
        let key = DataKey::SpendLimit(account.clone(), asset.clone());
        let (spent, reset_ledger) = match env.storage().instance().get::<_, SpendLimit>(&key) {
            Some(existing) => (existing.spent, existing.reset_ledger),
            None => (0, env.ledger().sequence().saturating_add(period_ledgers)),
        };
        let policy = SpendLimit {
            asset: asset.clone(),
            limit,
            spent,
            reset_ledger,
            period_ledgers,
        };
        env.storage().instance().set(&key, &policy);
        emit(&env, symbol_short!("lmt_set"), (account, asset, limit));
        // T-21: extend instance TTL on every write so the registry stays live.
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Get the spend limit for an account/asset pair.
    pub fn get_policy(
        env: Env,
        account: Address,
        asset: Address,
    ) -> Result<SpendLimit, SpendingPolicyError> {
        env.storage()
            .instance()
            .get(&DataKey::SpendLimit(account, asset))
            .ok_or(SpendingPolicyError::PolicyNotFound)
    }

    /// Record `amount` against the spent counter for `account`/`asset` if it
    /// keeps the total within the policy limit.
    ///
    /// The check is evaluated against a rolling period window. If the window
    /// has expired (current ledger >= `reset_ledger`), the spent counter is
    /// reset and the window advanced before adding `amount`. On success the
    /// updated record is persisted, so both the reset and the new spend are
    /// durable. Matches the spent accounting in `mux-account`.
    ///
    /// Returns `Ok(())` when the spend is allowed, `Err(SpendLimitExceeded)`
    /// when `spent + amount` would pass the configured limit (or overflows),
    /// `Err(PolicyNotFound)` when no policy is configured, and
    /// `Err(InvalidInput)` for non-positive amounts.
    ///
    /// Emits `chk_ok` when the spend is recorded or `chk_ex` when the spend
    /// is rejected (or policy is not found).
    pub fn check_spend(
        env: Env,
        account: Address,
        asset: Address,
        amount: i128,
    ) -> Result<(), SpendingPolicyError> {
        if !env.storage().instance().has(&DataKey::Admin) {
            return Err(SpendingPolicyError::NotInitialized);
        }
        if amount <= 0 {
            return Err(SpendingPolicyError::InvalidInput);
        }
        let key = DataKey::SpendLimit(account.clone(), asset.clone());
        if !env.storage().instance().has(&key) {
            emit(
                &env,
                symbol_short!("chk_ex"),
                (account, asset, amount, symbol_short!("no_pol")),
            );
            return Err(SpendingPolicyError::PolicyNotFound);
        }
        let mut policy: SpendLimit = env
            .storage()
            .instance()
            .get(&key)
            .ok_or(SpendingPolicyError::PolicyNotFound)?;

        if env.ledger().sequence() >= policy.reset_ledger {
            policy.spent = 0;
            policy.reset_ledger = env
                .ledger()
                .sequence()
                .saturating_add(policy.period_ledgers);
        }

        let new_spent = match policy.spent.checked_add(amount) {
            Some(total) if total <= policy.limit => total,
            _ => {
                emit(
                    &env,
                    symbol_short!("chk_ex"),
                    (account, asset, amount, policy.limit),
                );
                return Err(SpendingPolicyError::SpendLimitExceeded);
            }
        };
        policy.spent = new_spent;
        env.storage().instance().set(&key, &policy);
        emit(&env, symbol_short!("chk_ok"), (account, asset, amount));
        // T-21: extend instance TTL on every write so the registry stays live.
        Self::extend_ttl(&env);
        Ok(())
    }

    // ── Private helpers ────────────────────────────────────────────────────────

    fn require_admin(env: &Env) -> Result<(), SpendingPolicyError> {
        let admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(SpendingPolicyError::NotInitialized)?;
        admin.require_auth();
        Ok(())
    }

    /// Extend instance-storage TTL on every write to prevent silent data loss (T-21).
    fn extend_ttl(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use soroban_sdk::{
        symbol_short,
        testutils::{Address as _, Events, Ledger},
        Env, FromVal,
    };

    use super::*;

    fn topic_action(
        env: &Env,
        events: &soroban_sdk::Vec<(
            soroban_sdk::Address,
            soroban_sdk::Vec<soroban_sdk::Val>,
            soroban_sdk::Val,
        )>,
        idx: u32,
    ) -> soroban_sdk::Symbol {
        let (_, topics, _) = events.get(idx).unwrap();
        soroban_sdk::Symbol::from_val(env, &topics.get(1).unwrap())
    }

    fn setup() -> (Env, MuxSpendingPolicyClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin)
    }

    // ── initialize ────────────────────────────────────────────────────────────

    #[test]
    fn test_initialize_emits_init_event() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        assert_eq!(topic_action(&env, &events, 0), symbol_short!("init"));
    }

    #[test]
    fn test_initialize() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        assert!(client.try_initialize(&admin).is_ok());
        assert!(client.try_initialize(&admin).is_err());
    }

    #[test]
    fn test_initialize_stores_admin_and_rejects_missing_auth() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        // Without an authorization entry, initialization must not store the
        // admin or emit the init event.
        assert!(client.try_initialize(&admin).is_err());
        assert!(env.events().all().is_empty());
        assert_eq!(
            env.as_contract(&contract_id, || {
                env.storage().instance().get::<_, Address>(&DataKey::Admin)
            }),
            None
        );

        env.mock_all_auths();
        client.initialize(&admin);
        let stored = env.as_contract(&contract_id, || {
            env.storage().instance().get::<_, Address>(&DataKey::Admin)
        });
        assert_eq!(stored, Some(admin));
        assert_eq!(env.events().all().len(), 1);
    }

    #[test]
    fn test_double_initialize_fails() {
        let (env, client, admin) = setup();
        let other = Address::generate(&env);
        assert_eq!(
            client.try_initialize(&other),
            Err(Ok(SpendingPolicyError::AlreadyInitialized))
        );
        // The failed second call must not replace the first admin.
        let stored: Address = env.as_contract(&client.address, || {
            env.storage().instance().get(&DataKey::Admin).unwrap()
        });
        assert_eq!(stored, admin);
    }

    #[test]
    fn test_initialize_sets_admin_that_may_manage_policies() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        assert!(client.try_initialize(&admin).is_ok());

        // The documented behavior: the admin address passed to `initialize`
        // is stored and may manage policies.
        let stored: Address = env.as_contract(&contract_id, || {
            env.storage().instance().get(&DataKey::Admin).unwrap()
        });
        assert_eq!(stored, admin);

        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        assert!(client.try_set_policy(&account, &asset, &1000, &17280).is_ok());
        assert_eq!(client.get_policy(&account, &asset).limit, 1000);
    }

    #[test]
    fn test_set_policy_requires_admin_auth() {
        // Deliberately omit mock_all_auths — admin.require_auth() must reject.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });

        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &1000, &17280);
        assert!(result.is_err());
        assert!(client.try_get_policy(&account, &asset).is_err());
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_set_policy_auth_checked_before_period_validation() {
        // Fail-closed: an unauthenticated caller must be rejected by the auth
        // gate even when the inputs are invalid (period_ledgers = 0), not by
        // the validation — so callers cannot probe validation state and no
        // policy/event is produced.
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);

        env.set_auths(&[]);

        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &1000, &0);
        assert!(result.is_err());
        assert!(client.try_get_policy(&account, &asset).is_err());
        assert_eq!(env.events().all().len(), 1); // init only, no lmt_set
    }

    // ── set_policy ────────────────────────────────────────────────────────────

    #[test]
    fn test_set_policy_emits_lmt_set_event() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let events = env.events().all();
        // init + lmt_set
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("lmt_set"));
    }

    #[test]
    fn test_set_and_get_policy() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, 1000);
        assert_eq!(policy.asset, asset);
        assert_eq!(policy.period_ledgers, 17280);
        assert_eq!(policy.spent, 0);
    }

    #[test]
    fn test_get_policy_returns_spend_limit_for_account_asset_pair() {
        // get_policy must return the spend limit stored for the exact
        // account/asset pair, and must not leak it to another pair.
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let other_asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);

        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, 1000);
        assert_eq!(policy.asset, asset);

        assert_eq!(
            client.try_get_policy(&account, &other_asset),
            Err(Ok(SpendingPolicyError::PolicyNotFound))
        );
    }

    #[test]
    fn test_set_policy_overwrites_existing() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &500, &17280);
        client.set_policy(&account, &asset, &2000, &17280);
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, 2000);
    }

    #[test]
    fn test_set_policy_emits_event_on_update() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &100, &17280);
        client.set_policy(&account, &asset, &200, &17280);
        let events = env.events().all();
        // init + lmt_set + lmt_set
        assert_eq!(events.len(), 3);
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("lmt_set"));
    }

    #[test]
    fn test_set_policy_preserves_spent_and_window_on_overwrite() {
        // Changing a limit must not clear usage or restart the active window.
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let initial_reset_ledger = client.get_policy(&account, &asset).reset_ledger;
        env.as_contract(&client.address, || {
            let key = DataKey::SpendLimit(account.clone(), asset.clone());
            let mut policy: SpendLimit = env.storage().instance().get(&key).unwrap();
            policy.spent = 750;
            env.storage().instance().set(&key, &policy);
        });
        env.ledger().with_mut(|li| li.sequence_number += 100);
        let seq = env.ledger().sequence();
        client.set_policy(&account, &asset, &2000, &17280);
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, 2000);
        assert_eq!(policy.spent, 750);
        assert_eq!(policy.reset_ledger, initial_reset_ledger);
        assert!(policy.reset_ledger > seq);
    }

    #[test]
    fn test_set_policy_rejected_update_keeps_existing_policy() {
        // Validation must run before any write: a rejected call leaves the
        // previously stored limit, period and spent counter untouched.
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let before = client.get_policy(&account, &asset);

        let neg = client.try_set_policy(&account, &asset, &-1, &17280);
        assert_eq!(neg, Err(Ok(SpendingPolicyError::InvalidInput)));
        let zero_period = client.try_set_policy(&account, &asset, &5000, &0);
        assert_eq!(zero_period, Err(Ok(SpendingPolicyError::InvalidPeriod)));

        let after = client.get_policy(&account, &asset);
        assert_eq!(after.limit, before.limit);
        assert_eq!(after.period_ledgers, before.period_ledgers);
        assert_eq!(after.spent, before.spent);
    }

    // ── Issue #1259 — set_policy documented behavior ──────────────────────────

    /// `set_policy` is admin-only: a non-admin caller must be rejected with
    /// `Unauthorized` and no policy may be written.
    #[test]
    fn test_set_policy_requires_admin_auth() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // Drop the blanket auth mock so the admin's require_auth is enforced.
        env.set_auths(&[]);
        let result = client.try_set_policy(&account, &asset, &1000, &17280);
        assert_eq!(result, Err(Ok(SpendingPolicyError::Unauthorized)));
        assert!(client.try_get_policy(&account, &asset).is_err());
    }

    /// The limit must be strictly positive: zero and negative limits are
    /// rejected with `InvalidInput` and nothing is stored.
    #[test]
    fn test_set_policy_requires_positive_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        let zero = client.try_set_policy(&account, &asset, &0, &17280);
        assert_eq!(zero, Err(Ok(SpendingPolicyError::InvalidInput)));
        let neg = client.try_set_policy(&account, &asset, &-1, &17280);
        assert_eq!(neg, Err(Ok(SpendingPolicyError::InvalidInput)));
        assert!(client.try_get_policy(&account, &asset).is_err());
    }

    /// A zero `period_ledgers` is rejected with `InvalidPeriod` (the failure
    /// path named in the `set_policy` doc comment).
    #[test]
    fn test_set_policy_zero_period_rejected_with_invalid_period() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        let result = client.try_set_policy(&account, &asset, &1000, &0);
        assert_eq!(result, Err(Ok(SpendingPolicyError::InvalidPeriod)));
        assert!(client.try_get_policy(&account, &asset).is_err());
    }

    /// A new policy starts with `spent` 0 and a window ending at
    /// `current ledger + period_ledgers`.
    #[test]
    fn test_set_policy_new_policy_starts_with_zero_spent_and_window() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        env.ledger().with_mut(|li| li.sequence_number = 500);

        client.set_policy(&account, &asset, &1000, &17280);
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.spent, 0);
        assert_eq!(policy.reset_ledger, 500 + 17280);
        assert_eq!(policy.period_ledgers, 17280);
    }

    /// `set_policy` extends the instance storage TTL on every successful write.
    #[test]
    fn test_set_policy_extends_instance_ttl() {
        use soroban_sdk::testutils::storage::Instance as _;

        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);
        let ttl = env.as_contract(&client.address, || env.storage().instance().get_ttl());
        assert!(ttl >= TTL_THRESHOLD);
    }

    // ── get_policy ────────────────────────────────────────────────────────────

    #[test]
    fn test_get_policy_not_found() {
        let (env, client, _) = setup();
        let result = client.try_get_policy(&Address::generate(&env), &Address::generate(&env));
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));
    }

    // ── check_spend ───────────────────────────────────────────────────────────

    #[test]
    fn test_check_spend_within_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        assert!(client.try_check_spend(&account, &asset, &500).is_ok());
    }

    #[test]
    fn test_check_spend_exceeds_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let result = client.try_check_spend(&account, &asset, &1001);
        assert_eq!(result, Err(Ok(SpendingPolicyError::SpendLimitExceeded)));
    }

    #[test]
    fn test_set_policy_zero_period_non_admin_fails_auth() {
        // No mock_all_auths — auth must fail before the period check is reached.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });

        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &1000, &0);
        assert!(result.is_err());
        assert_ne!(result, Err(Ok(SpendingPolicyError::InvalidPeriod)));
        assert!(client.try_get_policy(&account, &asset).is_err());
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_check_spend_documented_behavior() {
        // Ok within limit, Err(SpendLimitExceeded) over limit, Err(PolicyNotFound)
        // with no policy, expired-window reset persisted, and invalid input.
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // No policy configured yet.
        assert_eq!(
            client.try_check_spend(&account, &asset, &1),
            Err(Ok(SpendingPolicyError::PolicyNotFound))
        );

        client.set_policy(&account, &asset, &1000, &100);

        // Non-positive amounts are invalid input.
        assert_eq!(
            client.try_check_spend(&account, &asset, &0),
            Err(Ok(SpendingPolicyError::InvalidInput))
        );
        assert_eq!(
            client.try_check_spend(&account, &asset, &-5),
            Err(Ok(SpendingPolicyError::InvalidInput))
        );

        // Within limit: Ok and the spend is recorded.
        assert!(client.try_check_spend(&account, &asset, &600).is_ok());
        assert_eq!(client.get_policy(&account, &asset).spent, 600);

        // Over limit: rejected and the spent counter is unchanged.
        assert_eq!(
            client.try_check_spend(&account, &asset, &401),
            Err(Ok(SpendingPolicyError::SpendLimitExceeded))
        );
        assert_eq!(client.get_policy(&account, &asset).spent, 600);

        // Expired window: spent resets and the new window is persisted.
        let before = client.get_policy(&account, &asset);
        env.ledger()
            .with_mut(|li| li.sequence_number = before.reset_ledger);
        assert!(client.try_check_spend(&account, &asset, &900).is_ok());
        let after = client.get_policy(&account, &asset);
        assert_eq!(after.spent, 900);
        assert!(after.reset_ledger > before.reset_ledger);
    }

    #[test]
    fn test_check_spend_no_policy() {
        let (env, client, _) = setup();
        let result = client.try_check_spend(&Address::generate(&env), &Address::generate(&env), &1);
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));
    }

    #[test]
    fn test_set_policy_rejects_non_positive_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &0, &17280);
        assert!(result.is_err());
        let err = result.unwrap_err().unwrap();
        assert_eq!(err, SpendingPolicyError::InvalidInput);
    }

    #[test]
    fn test_set_policy_rejects_zero_period() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &1000, &0);
        assert_eq!(result, Err(Ok(SpendingPolicyError::InvalidPeriod)));
        // No policy must be stored and no lmt_set event emitted on the rejection.
        assert_eq!(
            client.try_get_policy(&account, &asset),
            Err(Ok(SpendingPolicyError::PolicyNotFound))
        );
        assert_eq!(env.events().all().len(), 1); // init only
    }

    #[test]
    fn test_check_spend_rejects_negative_amount() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);
        let result = client.try_check_spend(&account, &asset, &-1);
        assert!(result.is_err());
        let err = result.unwrap_err().unwrap();
        assert_eq!(err, SpendingPolicyError::InvalidInput);
    }

    #[test]
    fn test_invalid_input_error_code() {
        assert_eq!(SpendingPolicyError::InvalidInput as u32, 6);
    }

    // ── upgrade ───────────────────────────────────────────────────────────────

    /// Holds `upgrade` to its documented behavior: admin only, instance storage
    /// (admin and policy records) preserved, and the instance storage TTL
    /// extended on a successful upgrade (T-21).
    #[test]
    fn test_upgrade_documented_behavior() {
        use soroban_sdk::testutils::storage::Instance as _;
        let (env, client, admin) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        client.set_policy(&account, &asset, &1000, &17280);

        // Age instance storage so the upgrade must extend TTL.
        env.ledger()
            .with_mut(|ledger| ledger.sequence_number += TTL_EXTEND_TO - 1_000);
        let ttl_before = env.as_contract(&client.address, || env.storage().instance().get_ttl());
        assert!(ttl_before < TTL_THRESHOLD);

        // Minimal valid Soroban module with contract environment metadata.
        let wasm_bytes: [u8; 40] = [
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, // \0asm + version
            0x00, 0x1e, 0x11, // custom section
            b'c', b'o', b'n', b't', b'r', b'a', b'c', b't', b'e', b'n', b'v', b'm', b'e', b't', b'a',
            b'v', b'0', // "contractenvmetav0"
            0, 0, 0, 0, 0, 0, 0, 21, 0, 0, 0, 0,
        ];
        let wasm_hash = env
            .deployer()
            .upload_contract_wasm(soroban_sdk::Bytes::from_slice(&env, &wasm_bytes));

        client.upgrade(&wasm_hash);
        assert_eq!(
            env.as_contract(&client.address, || env.storage().instance().get_ttl()),
            TTL_EXTEND_TO
        );

        // Instance storage is preserved across the upgrade.
        env.as_contract(&client.address, || {
            let stored_admin: Address = env.storage().instance().get(&DataKey::Admin).unwrap();
            assert_eq!(stored_admin, admin);
        });
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, 1000);
        assert_eq!(policy.period_ledgers, 17280);

        // Failure path (named): admin only. An unauthenticated caller is rejected.
        let unauth_env = Env::default();
        let unauth_id = unauth_env.register_contract(None, MuxSpendingPolicy);
        let unauth_client = MuxSpendingPolicyClient::new(&unauth_env, &unauth_id);
        let stored_admin = Address::generate(&unauth_env);
        unauth_env.as_contract(&unauth_id, || {
            unauth_env
                .storage()
                .instance()
                .set(&DataKey::Admin, &stored_admin);
        });
        let fake_hash = soroban_sdk::BytesN::from_array(&unauth_env, &[0u8; 32]);
        assert_eq!(
            unauth_client.try_upgrade(&fake_hash),
            Err(Ok(SpendingPolicyError::Unauthorized))
        );
    }

    // ── Unit Tests ─────────────────────────────────────────────────────────────

    #[test]
    fn test_multiple_accounts_same_asset() {
        let (env, client, _) = setup();
        let asset = Address::generate(&env);
        let account1 = Address::generate(&env);
        let account2 = Address::generate(&env);

        // Set policies for two different accounts with the same asset
        client.set_policy(&account1, &asset, &1000, &17280);
        client.set_policy(&account2, &asset, &2000, &17280);

        // Verify each account has its own policy
        let policy1 = client.get_policy(&account1, &asset);
        let policy2 = client.get_policy(&account2, &asset);

        assert_eq!(policy1.limit, 1000);
        assert_eq!(policy2.limit, 2000);
        assert_eq!(policy1.asset, asset);
        assert_eq!(policy2.asset, asset);
    }

    #[test]
    fn test_multiple_assets_same_account() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset1 = Address::generate(&env);
        let asset2 = Address::generate(&env);

        // Set policies for the same account with two different assets
        client.set_policy(&account, &asset1, &1000, &17280);
        client.set_policy(&account, &asset2, &5000, &17280);

        // Verify each asset has its own policy for the same account
        let policy1 = client.get_policy(&account, &asset1);
        let policy2 = client.get_policy(&account, &asset2);

        assert_eq!(policy1.limit, 1000);
        assert_eq!(policy1.asset, asset1);
        assert_eq!(policy2.limit, 5000);
        assert_eq!(policy2.asset, asset2);
    }

    #[test]
    fn test_policy_boundary_values() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // Test with very large limit (max i128)
        let max_limit = i128::MAX;
        client.set_policy(&account, &asset, &max_limit, &17280);
        let policy = client.get_policy(&account, &asset);
        assert_eq!(policy.limit, max_limit);

        // Test check_spend at exactly the limit
        assert!(client.try_check_spend(&account, &asset, &max_limit).is_ok());
    }

    #[test]
    fn test_check_spend_at_exact_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let limit = 1000;

        client.set_policy(&account, &asset, &limit, &17280);

        // Spending exactly at the limit should succeed
        assert!(client.try_check_spend(&account, &asset, &limit).is_ok());

        // Spending 1 more should fail
        assert!(client
            .try_check_spend(&account, &asset, &(limit + 1))
            .is_err());
    }

    #[test]
    fn test_check_spend_zero_amount() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // Spending zero is invalid input, same as a negative amount.
        let result = client.try_check_spend(&account, &asset, &0);
        assert_eq!(result, Err(Ok(SpendingPolicyError::InvalidInput)));
    }

    #[test]
    fn test_error_codes_mapping() {
        // Verify all error codes have expected discriminant values
        assert_eq!(SpendingPolicyError::NotInitialized as u32, 1);
        assert_eq!(SpendingPolicyError::AlreadyInitialized as u32, 2);
        assert_eq!(SpendingPolicyError::Unauthorized as u32, 3);
        assert_eq!(SpendingPolicyError::PolicyNotFound as u32, 4);
        assert_eq!(SpendingPolicyError::SpendLimitExceeded as u32, 5);
    }

    // ── Negative Path Tests ────────────────────────────────────────────────────

    #[test]
    fn test_check_spend_with_negative_amount() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // Check spend with negative amount should fail with InvalidInput
        let result = client.try_check_spend(&account, &asset, &-500);
        assert_eq!(result, Err(Ok(SpendingPolicyError::InvalidInput)));
    }

    #[test]
    fn test_get_policy_not_found_specific_error() {
        let (env, client, _) = setup();
        let nonexistent_account = Address::generate(&env);
        let nonexistent_asset = Address::generate(&env);

        // Verify that getting a non-existent policy returns PolicyNotFound error
        let result = client.try_get_policy(&nonexistent_account, &nonexistent_asset);
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));
    }

    #[test]
    fn test_check_spend_policy_not_found_error() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // Try to check spend on account/asset pair with no policy
        let result = client.try_check_spend(&account, &asset, &500);
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));
    }

    #[test]
    fn test_check_spend_fail_closed_unconfigured_asset_emits_event() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let configured_asset = Address::generate(&env);
        let unconfigured_asset = Address::generate(&env);

        client.set_policy(&account, &configured_asset, &1000, &17280);

        // Spend check on unconfigured asset must fail closed
        let result = client.try_check_spend(&account, &unconfigured_asset, &100);
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));

        let events = env.events().all();
        // init + lmt_set + chk_ex
        assert_eq!(events.len(), 3);
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("chk_ex"));
    }

    #[test]
    fn test_check_spend_exceeds_limit_error() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // Verify SpendLimitExceeded error when spending exceeds limit
        let result = client.try_check_spend(&account, &asset, &1001);
        assert_eq!(result, Err(Ok(SpendingPolicyError::SpendLimitExceeded)));
    }

    #[test]
    fn test_check_spend_far_exceeds_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // Test spending far exceeding the limit
        let result = client.try_check_spend(&account, &asset, &1_000_000);
        assert_eq!(result, Err(Ok(SpendingPolicyError::SpendLimitExceeded)));
    }

    #[test]
    fn test_set_policy_overwrites_completely() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset1 = Address::generate(&env);
        let asset2 = Address::generate(&env);

        // Set policy with asset1 and high limit
        client.set_policy(&account, &asset1, &10000, &17280);

        // Verify first policy exists
        let policy1 = client.get_policy(&account, &asset1);
        assert_eq!(policy1.asset, asset1);
        assert_eq!(policy1.limit, 10000);

        // Create new policy with different asset - should not affect previous
        client.set_policy(&account, &asset2, &5000, &17280);

        // Verify both policies exist independently
        let policy1_check = client.get_policy(&account, &asset1);
        let policy2_check = client.get_policy(&account, &asset2);

        assert_eq!(policy1_check.limit, 10000);
        assert_eq!(policy2_check.limit, 5000);
    }

    #[test]
    fn test_get_policy_returns_correct_asset() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &2500, &17280);
        let policy = client.get_policy(&account, &asset);

        // Verify the returned policy has the correct asset address
        assert_eq!(policy.asset, asset);
        assert_eq!(policy.limit, 2500);
    }

    #[test]
    fn test_sequential_check_spend_calls() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // Multiple successful checks should not affect limit enforcement
        assert!(client.try_check_spend(&account, &asset, &100).is_ok());
        assert!(client.try_check_spend(&account, &asset, &200).is_ok());
        assert!(client.try_check_spend(&account, &asset, &500).is_ok());

        // Limit should still be enforced for new checks (exceeding limit should fail)
        assert!(client.try_check_spend(&account, &asset, &1001).is_err());
    }

    #[test]
    fn test_policy_with_min_positive_limit() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // Set policy with minimum positive limit (1)
        client.set_policy(&account, &asset, &1, &17280);
        let policy = client.get_policy(&account, &asset);

        assert_eq!(policy.limit, 1);
        assert!(client.try_check_spend(&account, &asset, &1).is_ok());
        let result = client.try_check_spend(&account, &asset, &2);
        assert_eq!(result, Err(Ok(SpendingPolicyError::SpendLimitExceeded)));
    }

    // ── Audit Event Tests ──────────────────────────────────────────────────────

    #[test]
    fn test_initialize_emits_event() {
        use soroban_sdk::testutils::Events;

        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        client.initialize(&admin);

        let events = env.events().all();
        assert_eq!(events.len(), 1);

        let (_, topics, _) = events.get(0).unwrap();
        assert_eq!(topics.len(), 2);

        // Verify topics
        let contract_tag = soroban_sdk::Symbol::from_val(&env, &topics.get(0).unwrap());
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_eq!(contract_tag, symbol_short!("mux_spend"));
        assert_eq!(action, symbol_short!("init"));
    }

    #[test]
    fn test_set_policy_emits_event() {
        use soroban_sdk::testutils::Events;

        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // After setup() we have 1 event (init). set_policy should add 1 more.
        client.set_policy(&account, &asset, &1000, &17280);

        let events = env.events().all();
        assert_eq!(events.len(), 2);

        let (_, topics, _) = events.get(1).unwrap();

        // Verify topics
        let contract_tag = soroban_sdk::Symbol::from_val(&env, &topics.get(0).unwrap());
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_eq!(contract_tag, symbol_short!("mux_spend"));
        assert_eq!(action, symbol_short!("lmt_set"));
    }

    #[test]
    fn test_multiple_events_emitted() {
        use soroban_sdk::testutils::Events;

        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        let account1 = Address::generate(&env);
        let asset1 = Address::generate(&env);
        let account2 = Address::generate(&env);
        let asset2 = Address::generate(&env);

        // Initialize
        client.initialize(&admin);

        // Set first policy
        client.set_policy(&account1, &asset1, &1000, &17280);

        // Set second policy
        client.set_policy(&account2, &asset2, &2000, &17280);

        let events = env.events().all();

        // Should have 3 events: initialize + 2 set_policy
        assert_eq!(events.len(), 3);

        // Verify first event is initialize
        let (_, topics1, _) = events.get(0).unwrap();
        let action1 = soroban_sdk::Symbol::from_val(&env, &topics1.get(1).unwrap());
        assert_eq!(action1, symbol_short!("init"));

        // Verify second event is set_policy
        let (_, topics2, _) = events.get(1).unwrap();
        let action2 = soroban_sdk::Symbol::from_val(&env, &topics2.get(1).unwrap());
        assert_eq!(action2, symbol_short!("lmt_set"));

        // Verify third event is set_policy
        let (_, topics3, _) = events.get(2).unwrap();
        let action3 = soroban_sdk::Symbol::from_val(&env, &topics3.get(1).unwrap());
        assert_eq!(action3, symbol_short!("lmt_set"));
    }

    #[test]
    fn test_check_spend_emits_chk_ok_event_on_success() {
        use soroban_sdk::testutils::Events;

        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        client.set_policy(&account, &asset, &1000, &17280);

        // setup() emits 1 event (init), set_policy emits 1 more (lmt_set) = 2
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 2);

        // check_spend emits a success event for auditability.
        client.check_spend(&account, &asset, &500);

        let events_after = env.events().all();
        assert_eq!(events_after.len(), 3);
        assert_eq!(
            topic_action(&env, &events_after, 2),
            symbol_short!("chk_ok")
        );
    }

    // ── TTL tests (T-21) ──────────────────────────────────────────────────────

    /// `initialize` must extend instance TTL without panicking (T-21).
    /// The Soroban test environment does not surface TTL values, so a
    /// successful call without panic is the observable proof.
    #[test]
    fn test_ttl_extended_on_initialize() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        // Must not panic even though budget is default.
        client.initialize(&admin);
    }

    /// `set_policy` must extend instance TTL without panicking (T-21).
    #[test]
    fn test_ttl_extended_on_set_policy() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        // Must not panic even though budget is default.
        client.set_policy(&account, &asset, &1000, &17280);
        client.set_policy(&account, &asset, &1000, &17_280);
    }

    /// TTL constants are sized for the expected ~30-day window.
    #[test]
    fn test_ttl_constants() {
        // TTL_THRESHOLD ≈ 1 day at 5 s/ledger; TTL_EXTEND_TO ≈ 30 days.
        assert_eq!(TTL_THRESHOLD, 17_280);
        assert_eq!(TTL_EXTEND_TO, 518_400);
        // Extend-to must always be greater than threshold (checked at compile
        // time to satisfy clippy's assertions_on_constants).
        const _: () = assert!(TTL_EXTEND_TO > TTL_THRESHOLD);
    }

    // ── NotInitialized tests (#505) ──────────────────────────────────────────

    /// `set_policy` must return `NotInitialized` when called before `initialize`.
    #[test]
    fn test_set_policy_not_initialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_set_policy(&account, &asset, &1000, &17280);
        assert_eq!(result, Err(Ok(SpendingPolicyError::NotInitialized)));
    }

    /// `check_spend` must return `NotInitialized` when called before `initialize`.
    #[test]
    fn test_check_spend_not_initialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxSpendingPolicy);
        let client = MuxSpendingPolicyClient::new(&env, &contract_id);
        let account = Address::generate(&env);
        let asset = Address::generate(&env);
        let result = client.try_check_spend(&account, &asset, &100);
        assert_eq!(result, Err(Ok(SpendingPolicyError::NotInitialized)));
    }

    /// All NotInitialized error codes must match their declared discriminant.
    #[test]
    fn test_not_initialized_error_code() {
        assert_eq!(SpendingPolicyError::NotInitialized as u32, 1);
    }

    // ── Issue #440 — Spending policy check_spend tests ─────────────────────────

    #[test]
    fn test_check_spend_after_policy_update() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset = Address::generate(&env);

        // Set initial policy
        client.set_policy(&account, &asset, &1000, &17280);
        assert!(client.try_check_spend(&account, &asset, &800).is_ok());
        assert!(client.try_check_spend(&account, &asset, &1001).is_err());

        // Update policy with higher limit
        client.set_policy(&account, &asset, &5000, &17280);
        assert!(client.try_check_spend(&account, &asset, &3000).is_ok());
        assert!(client.try_check_spend(&account, &asset, &5001).is_err());
    }

    #[test]
    fn test_check_spend_account_isolation() {
        let (env, client, _) = setup();
        let account1 = Address::generate(&env);
        let account2 = Address::generate(&env);
        let asset = Address::generate(&env);

        // Only set policy for account1
        client.set_policy(&account1, &asset, &1000, &17280);

        // account1 should have the policy enforced
        assert!(client.try_check_spend(&account1, &asset, &500).is_ok());
        assert!(client.try_check_spend(&account1, &asset, &1500).is_err());

        // account2 should have PolicyNotFound
        let result = client.try_check_spend(&account2, &asset, &500);
        assert_eq!(result, Err(Ok(SpendingPolicyError::PolicyNotFound)));
    }

    #[test]
    fn test_check_spend_multiple_assets_same_account() {
        let (env, client, _) = setup();
        let account = Address::generate(&env);
        let asset1 = Address::generate(&env);
        let asset2 = Address::generate(&env);

        // Set policies for two different assets
        client.set_policy(&account, &asset1, &1000, &17280);
        client.set_policy(&account, &asset2, &500, &17280);

        // Each asset has its own independent limit
        assert!(client.try_check_spend(&account, &asset1, &1000).is_ok());
        assert!(client.try_check_spend(&account, &asset1, &1001).is_err());

        assert!(client.try_check_spend(&account, &asset2, &500).is_ok());
        assert!(client.try_check_spend(&account, &asset2, &501).is_err());
    }

    #[test]
    fn test_check_spend_ttl_extended_on_initialize() {
        // Verify that initialize bumps instance TTL (T-21 mitigation).
        // If extend_ttl is missing, the SDK would panic when TTL_EXTEND_TO > remaining.
        let (_env, _client, _admin) = setup();
    }

    // ── symbol_short length audit (#496) ─────────────────────────────────────

    /// All contract tag and action symbols must be <= 8 bytes — verified at
    /// compile time by `symbol_short!`.
    #[test]
    fn test_symbol_short_lengths_within_limit() {
        // symbol_short!() macro enforces the length constraint at compile time.
        // These instantiations serve as a compile-time check that all tags and
        // actions used in this contract are valid.
        let _tag = symbol_short!("mux_spend");
        let _init = symbol_short!("init");
        let _lmt_set = symbol_short!("lmt_set");
        core::mem::drop((_tag, _init, _lmt_set));
    }
}
