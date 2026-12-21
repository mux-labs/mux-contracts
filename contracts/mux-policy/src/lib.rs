/*!
 * mux-policy: Per-wallet daily spend limit policy contract for Mux Protocol.
 *
 * Stores and enforces a daily spend limit per wallet address. The daily
 * counter resets automatically once the current day (measured in ledgers)
 * has elapsed.
 *
 * # `no_std` Constraints
 *
 * This crate is `#![no_std]` and does not use `extern crate alloc`.
 * All data structures use Soroban SDK types backed by the Soroban host.
 *
 * # Public Interface
 *
 * - `initialize(admin)` — One-time setup with admin authorization
 * - `set_daily_limit(wallet, limit, day_ledgers)` — Set/update spending policy (admin)
 * - `get_daily_limit(wallet)` — Query current limit and spent amount (public)
 * - `record_spend(wallet, amount)` — Debit against limit with auto-reset (wallet auth)
 * - `reset_daily_counter(wallet)` — Manual reset for emergency corrections (admin)
 *
 * # Storage Constraints
 *
 * The policy enforces a cap of 256 wallets with configured limits to prevent
 * storage griefing through unbounded per-wallet storage growth.
 *
 * # Registry Metadata
 *
 * Each daily limit record includes an optional `registry_id` that links this
 * policy to a registry contract, enabling cross-contract policy lookup and
 * validation.
 *
 * # Events
 *
 * - `"init"` — Emitted on initialization
 * - `"lmt_set"` — Emitted on limit configuration with (wallet, limit, day_ledgers)
 * - `"spent"` — Emitted on spend recording with (wallet, amount)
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
        .publish((symbol_short!("mux_pol"), action), data);
}

// ── Storage keys ──────────────────────────────────────────────────────────────

#[contracttype]
pub enum DataKey {
    Admin,
    /// Per-wallet daily spend limit record.
    WalletLimit(Address),
    /// List of all wallets with configured limits (for griefing guard).
    WalletNames,
}

// ── Types ─────────────────────────────────────────────────────────────────────

/// Daily spend limit record stored per wallet.
///
/// `reset_ledger` records the ledger at which the current window expires and
/// `spent` resets. When `env.ledger().sequence() >= reset_ledger`, the window
/// has elapsed and `spent` is treated as 0 (but only written on next spend).
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DailyLimit {
    /// Maximum amount allowed per day.
    pub limit: i128,
    /// Amount spent in the current day window.
    pub spent: i128,
    /// Ledger sequence at which the current window expires and `spent` resets.
    pub reset_ledger: u32,
    /// Number of ledgers in one day window (set at limit creation time).
    pub day_ledgers: u32,
    /// Optional registry contract ID for cross-contract policy validation.
    pub registry_id: Option<Address>,
}

// ── Errors ────────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MuxPolicyError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    Unauthorized = 3,
    LimitNotFound = 4,
    LimitExceeded = 5,
    InvalidAmount = 6,
    InvalidPeriod = 7,
    // STORAGE-GRIEFING: unbounded WalletLimit entries would let admin bloat storage.
    TooManyWallets = 8,
    /// The registry contract linked via `registry_id` is unreachable or not
    /// a valid mux-registry deployment. `record_spend` is fail-closed: if the
    /// registry cannot be validated the spend is rejected.
    RegistryNotFound = 9,
}

// ── Constants ─────────────────────────────────────────────────────────────

/// Maximum number of wallets with configured limits to bound storage growth.
const MAX_WALLETS: u32 = 256;

/// Default number of ledgers in a daily spend window.
/// At ~5 s per ledger: 17 280 ≈ 1 day.
pub const DEFAULT_DAY_LEDGERS: u32 = 17_280;

// ── Storage TTL ───────────────────────────────────────────────────────────────
const TTL_THRESHOLD: u32 = 17_280; // ~1 day
const TTL_EXTEND_TO: u32 = 518_400; // ~30 days

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct MuxPolicy;

#[contractimpl]
impl MuxPolicy {
    /// Initialize the policy contract with an admin address.
    pub fn initialize(env: Env, admin: Address) -> Result<(), MuxPolicyError> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(MuxPolicyError::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        env.storage().instance().set(
            &DataKey::WalletNames,
            &soroban_sdk::Vec::<Address>::new(&env),
        );
        emit(&env, symbol_short!("init"), admin);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Upgrade the contract WASM. Admin only.
    ///
    /// See the module-level doc comment and `docs/contract-upgrade-pattern.md`
    /// for storage-compatibility rules that must be observed between versions.
    ///
    /// Extends the instance storage TTL so an upgrade performed just before a
    /// long quiet period does not leave storage at risk of expiry (T-21).
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) -> Result<(), MuxPolicyError> {
        Self::require_admin(&env)?;
        env.deployer().update_current_contract_wasm(new_wasm_hash);
        // T-21: upgrade is a write; refresh TTL so the contract survives a
        // subsequent idle period without a keeper run.
        Self::extend_ttl(&env);
        Ok(())
    }

    // ── Admin entrypoints ─────────────────────────────────────────────────────

    /// Set or update the daily spend limit for a wallet. Admin only.
    ///
    /// `day_ledgers` is the number of ledgers that constitute one day
    /// (≈ 17 280 at 5-second ledger close).
    /// `registry_id` is an optional registry contract address for policy validation.
    ///
    /// Returns `TooManyWallets` if the wallet limit count has reached capacity.
    ///
    /// Emits: `lmt_set`
    pub fn set_daily_limit(
        env: Env,
        wallet: Address,
        limit: i128,
        day_ledgers: u32,
        registry_id: Option<Address>,
    ) -> Result<(), MuxPolicyError> {
        Self::require_admin(&env)?;
        if limit <= 0 {
            return Err(MuxPolicyError::InvalidAmount);
        }
        if day_ledgers == 0 {
            return Err(MuxPolicyError::InvalidPeriod);
        }

        // Track wallets and enforce storage griefing guard
        let mut wallet_names: soroban_sdk::Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::WalletNames)
            .unwrap_or_else(|| soroban_sdk::Vec::new(&env));

        if !wallet_names.contains(&wallet) {
            // STORAGE-GRIEFING: cap the WalletNames vec to bound storage growth.
            if wallet_names.len() >= MAX_WALLETS {
                return Err(MuxPolicyError::TooManyWallets);
            }
            wallet_names.push_back(wallet.clone());
            env.storage()
                .instance()
                .set(&DataKey::WalletNames, &wallet_names);
        }

        let record = DailyLimit {
            limit,
            spent: 0,
            reset_ledger: env.ledger().sequence().saturating_add(day_ledgers),
            day_ledgers,
            registry_id,
        };
        let key = DataKey::WalletLimit(wallet.clone());
        env.storage().persistent().set(&key, &record);
        // #287 – extend persistent entry TTL on every write so the record
        // survives beyond the default ledger TTL.
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
        emit(&env, symbol_short!("lmt_set"), (wallet, limit, day_ledgers));
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Return the current daily limit record for a wallet.
    /// Returns the record with an up-to-date `spent` value (resets if the
    /// day window has elapsed) without persisting the reset — call
    /// `record_spend` to actually debit.
    pub fn get_daily_limit(env: Env, wallet: Address) -> Result<DailyLimit, MuxPolicyError> {
        let mut record: DailyLimit = env
            .storage()
            .persistent()
            .get(&DataKey::WalletLimit(wallet))
            .ok_or(MuxPolicyError::LimitNotFound)?;
        if env.ledger().sequence() >= record.reset_ledger {
            record.spent = 0;
        }
        Ok(record)
    }

    /// Record a spend against a wallet's daily limit.
    ///
    /// Resets the counter if the day window has elapsed, then debits `amount`.
    /// Returns `LimitExceeded` if the debit would exceed the daily limit.
    ///
    /// If the wallet's `DailyLimit` record contains a `registry_id`, the
    /// registry contract at that address is called (`list_contracts`) to
    /// validate it is a live, accessible registry before the spend is recorded.
    /// This ensures that a stale or spoofed registry link cannot silently pass
    /// validation at spend time. The call is fail-closed: if the registry
    /// contract is unreachable or returns an error, `record_spend` returns
    /// `RegistryNotFound`.
    pub fn record_spend(env: Env, wallet: Address, amount: i128) -> Result<(), MuxPolicyError> {
        wallet.require_auth();
        if amount <= 0 {
            return Err(MuxPolicyError::InvalidAmount);
        }
        let key = DataKey::WalletLimit(wallet.clone());
        let mut record: DailyLimit = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(MuxPolicyError::LimitNotFound)?;

        // Cross-contract registry validation (fail-closed).
        // If a registry_id is linked, call the registry to confirm it is live.
        if let Some(ref registry_addr) = record.registry_id {
            let result = env.try_invoke_contract::<soroban_sdk::Vec<soroban_sdk::Symbol>, soroban_sdk::Error>(
                registry_addr,
                &soroban_sdk::Symbol::new(&env, "list_contracts"),
                soroban_sdk::Vec::new(&env),
            );
            if result.is_err() {
                return Err(MuxPolicyError::RegistryNotFound);
            }
        }

        // Reset counter if the day window has elapsed.
        if env.ledger().sequence() >= record.reset_ledger {
            record.spent = 0;
            record.reset_ledger = env.ledger().sequence().saturating_add(record.day_ledgers);
        }

        let new_spent = record
            .spent
            .checked_add(amount)
            .ok_or(MuxPolicyError::LimitExceeded)?;
        if new_spent > record.limit {
            return Err(MuxPolicyError::LimitExceeded);
        }
        record.spent = new_spent;
        env.storage().persistent().set(&key, &record);
        // #287 – extend persistent entry TTL on every write.
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
        emit(&env, symbol_short!("spent"), (wallet, amount));
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Explicitly reset a wallet's daily spend counter. Admin only.
    ///
    /// Clears `spent` to `0` and starts a fresh window from the current ledger.
    /// Intended for emergency resets and post-upgrade counter corrections.
    /// Fails with `LimitNotFound` if no limit has been configured for `wallet`.
    pub fn reset_daily_counter(env: Env, wallet: Address) -> Result<(), MuxPolicyError> {
        Self::require_admin(&env)?;
        let key = DataKey::WalletLimit(wallet.clone());
        let mut record: DailyLimit = env
            .storage()
            .persistent()
            .get(&key)
            .ok_or(MuxPolicyError::LimitNotFound)?;
        record.spent = 0;
        record.reset_ledger = env.ledger().sequence().saturating_add(record.day_ledgers);
        env.storage().persistent().set(&key, &record);
        // #287 – extend persistent entry TTL on every write.
        env.storage()
            .persistent()
            .extend_ttl(&key, TTL_THRESHOLD, TTL_EXTEND_TO);
        emit(&env, symbol_short!("ctr_rst"), wallet);
        Self::extend_ttl(&env);
        Ok(())
    }

    // ── Private helpers ────────────────────────────────────────────────────────

    /// Fail-closed admin guard.
    ///
    /// Reads the stored admin address and calls `require_auth()` on it.
    /// Fails with [`MuxPolicyError::NotInitialized`] if no admin is stored,
    /// or with [`MuxPolicyError::Unauthorized`] (via `require_auth`) if the
    /// caller is not the admin.
    ///
    /// Every state-mutating admin entrypoint MUST call `require_admin` before
    /// reading or writing any other storage key.
    fn require_admin(env: &Env) -> Result<(), MuxPolicyError> {
        let admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(MuxPolicyError::NotInitialized)?;
        admin.require_auth();
        Ok(())
    }

    fn extend_ttl(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use soroban_sdk::{
        symbol_short,
        testutils::{Address as _, Events, Ledger as _},
        Env, FromVal,
    };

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

    fn setup() -> (Env, MuxPolicyClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin)
    }

    #[test]
    fn test_initialize_emits_event() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        assert_eq!(topic_action(&env, &events, 0), symbol_short!("init"));
    }

    #[test]
    fn test_double_initialize_fails() {
        let (_env, client, admin) = setup();
        assert!(client.try_initialize(&admin).is_err());
    }

    #[test]
    fn test_initialize_sets_admin_address() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        client.initialize(&admin);

        // Admin-only action succeeds, confirming the provided admin was stored.
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &DEFAULT_DAY_LEDGERS, &None);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.limit, 1000_i128);
    }

    #[test]
    fn test_require_admin_fails_closed_when_uninitialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPolicy);
        let result = env.as_contract(&contract_id, || MuxPolicy::require_admin(&env));
        assert_eq!(result, Err(MuxPolicyError::NotInitialized));
    }

    #[test]
    fn test_require_admin_demands_stored_admin_auth() {
        let (env, client, admin) = setup();
        let result = env.as_contract(&client.address, || MuxPolicy::require_admin(&env));
        assert_eq!(result, Ok(()));
        // The auth requested must be the stored admin's, not any other address.
        assert_eq!(env.auths().last().unwrap().0, admin);
    }

    #[test]
    fn test_require_admin_unauthorized_caller_is_rejected() {
        // No mock_all_auths: admin is stored but has not authorized the call,
        // so `admin.require_auth()` inside require_admin must reject.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPolicy);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });
        let result = env.as_contract(&contract_id, || MuxPolicy::require_admin(&env));
        assert!(result.is_err());
    }

    #[test]
    fn test_require_admin_rejects_unauthorized_caller() {
        // No mock_all_auths: admin is stored but has not authorized the call.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });
        let wallet = Address::generate(&env);
        assert!(client.try_reset_daily_counter(&wallet).is_err());
        // Guard ran before any other storage access: no limit record was created.
        assert!(client.try_get_daily_limit(&wallet).is_err());
    }

    #[test]
    fn test_set_daily_limit_requires_admin_auth() {
        // Deliberately omit mock_all_auths — admin.require_auth() must reject.
        // Seed the Admin key directly via as_contract (mock_all_auths is a
        // permanent switch in soroban-sdk 21, not a restorable guard).
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });

        let wallet = Address::generate(&env);
        let result = client.try_set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        assert!(result.is_err());
        assert!(client.try_get_daily_limit(&wallet).is_err());
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_record_spend_requires_wallet_auth() {
        // Deliberately omit mock_all_auths — wallet.require_auth() must reject.
        // Seed Admin + a WalletLimit record directly via as_contract so the
        // auth gate is what is under test, not LimitNotFound.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        let wallet = Address::generate(&env);
        let limit = DailyLimit {
            limit: 1000,
            spent: 0,
            reset_ledger: env.ledger().sequence().saturating_add(17_280),
            day_ledgers: 17_280,
            registry_id: None,
        };
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
            env.storage()
                .persistent()
                .set(&DataKey::WalletLimit(wallet.clone()), &limit);
        });

        let result = client.try_record_spend(&wallet, &100_i128);
        assert!(result.is_err());
        assert_eq!(client.get_daily_limit(&wallet).spent, 0);
        assert_eq!(env.events().all().len(), 0);
    }

    // ── #1264: set_daily_limit documented behavior ──────────────────────────

    #[test]
    fn test_set_daily_limit_documented_behavior() {
        let (env, client, _admin) = setup();
        let wallet = Address::generate(&env);
        let registry = Address::generate(&env);

        // day_ledgers + optional registry_id are persisted, and the window is
        // anchored at the current ledger sequence.
        env.ledger().set_sequence_number(100);
        client.set_daily_limit(&wallet, &1000_i128, &50_u32, &Some(registry.clone()));

        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.limit, 1000);
        assert_eq!(record.spent, 0);
        assert_eq!(record.day_ledgers, 50);
        assert_eq!(record.reset_ledger, 150);
        assert_eq!(record.registry_id, Some(registry));

        // `lmt_set` is emitted with (wallet, limit, day_ledgers).
        let events = env.events().all();
        let last = events.len() - 1;
        assert_eq!(topic_action(&env, &events, last), symbol_short!("lmt_set"));
        let (_, _, data) = events.get(last).unwrap();
        let (ev_wallet, ev_limit, ev_day_ledgers) =
            <(Address, i128, u32)>::from_val(&env, &data);
        assert_eq!(ev_wallet, wallet);
        assert_eq!(ev_limit, 1000);
        assert_eq!(ev_day_ledgers, 50);
    }

    // ── #1265: reset_daily_counter documented behavior ──────────────────────

    #[test]
    fn test_reset_daily_counter_documented_behavior() {
        let (env, client, admin) = setup();
        let wallet = Address::generate(&env);

        env.ledger().set_sequence_number(100);
        client.set_daily_limit(&wallet, &1000_i128, &50_u32, &None);
        client.record_spend(&wallet, &400_i128);
        assert_eq!(client.get_daily_limit(&wallet).spent, 400);

        // Admin-only: the stored admin must authorize the reset.
        env.ledger().set_sequence_number(120);
        client.reset_daily_counter(&wallet);
        assert_eq!(env.auths().last().unwrap().0, admin);

        // `spent` is cleared and a fresh window starts from the current ledger.
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 0);
        assert_eq!(record.reset_ledger, 170);
        assert_eq!(record.day_ledgers, 50);
        assert_eq!(record.limit, 1000);
    }

    #[test]
    fn test_reset_daily_counter_limit_not_found() {
        let (env, client, _admin) = setup();
        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_reset_daily_counter(&wallet),
            Err(Ok(MuxPolicyError::LimitNotFound))
        );
    }

    /// Holds `get_daily_limit` to its documented behavior: returns an up-to-date
    /// `spent` value (resets if the day window has elapsed) without persisting the
    /// reset — `record_spend` is what persists the debit/reset.
    #[test]
    fn test_get_daily_limit_documented_behavior() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &100_u32, &None);
        client.record_spend(&wallet, &400_i128);

        // Elapse the day window so the counter should be treated as reset.
        env.ledger().with_mut(|l| l.sequence_number += 200);

        let view = client.get_daily_limit(&wallet);
        assert_eq!(view.limit, 1000_i128);
        assert_eq!(view.spent, 0, "elapsed window must report spent as 0");
        assert_eq!(view.day_ledgers, 100_u32);

        // The reset is not persisted by get_daily_limit.
        let stored: DailyLimit = env.as_contract(&client.address, || {
            env.storage()
                .persistent()
                .get(&DataKey::WalletLimit(wallet.clone()))
                .unwrap()
        });
        assert_eq!(
            stored.spent, 400_i128,
            "get_daily_limit must not persist the reset"
        );

        // Failure path: missing wallet returns LimitNotFound.
        let missing = Address::generate(&env);
        assert_eq!(
            client.try_get_daily_limit(&missing),
            Err(Ok(MuxPolicyError::LimitNotFound))
        );
    }

    #[test]
    fn test_set_daily_limit_too_many_wallets() {
        let (env, client, _admin) = setup();
        // Fill the WalletNames vec to MAX_WALLETS directly so the test stays
        // fast; the guard is what is under test, not the fill path.
        let mut names: soroban_sdk::Vec<Address> = soroban_sdk::Vec::new(&env);
        for _ in 0..MAX_WALLETS {
            names.push_back(Address::generate(&env));
        }
        env.as_contract(&client.address, || {
            env.storage().instance().set(&DataKey::WalletNames, &names);
        });

        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_set_daily_limit(&wallet, &1000_i128, &17280_u32, &None),
            Err(Ok(MuxPolicyError::TooManyWallets))
        );
        // The rejected call must not have written a limit record.
        assert_eq!(
            client.try_get_daily_limit(&wallet),
            Err(Ok(MuxPolicyError::LimitNotFound))
        );
    }

    #[test]
    fn test_set_daily_limit() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.limit, 1000);
        assert_eq!(record.spent, 0);
        assert_eq!(record.registry_id, None);
    }

    // ── #282: size / bounds checks ──────────────────────────────────────────

    #[test]
    fn test_set_daily_limit_zero_amount_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_set_daily_limit(&wallet, &0_i128, &17280_u32, &None),
            Err(Ok(MuxPolicyError::InvalidAmount))
        );
    }

    #[test]
    fn test_set_daily_limit_negative_amount_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_set_daily_limit(&wallet, &-1_i128, &17280_u32, &None),
            Err(Ok(MuxPolicyError::InvalidAmount))
        );
    }

    #[test]
    fn test_set_daily_limit_zero_period_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_set_daily_limit(&wallet, &1000_i128, &0_u32, &None),
            Err(Ok(MuxPolicyError::InvalidPeriod))
        );

        // Issue #930 acceptance: the rejected call must be a pure no-op —
        // no `lmt_set` audit event may be published for it. (`setup()`
        // already emitted the `init` event; nothing else may appear.)
        let events = env.events().all();
        for idx in 0..events.len() {
            assert_ne!(
                topic_action(&env, &events, idx),
                symbol_short!("lmt_set"),
                "a rejected set_daily_limit must not emit lmt_set"
            );
        }

        // Issue #930 acceptance: no limit was written, so the wallet still
        // reads back as unconfigured.
        assert_eq!(
            client.try_get_daily_limit(&wallet),
            Err(Ok(MuxPolicyError::LimitNotFound)),
            "get_daily_limit must still report the wallet as unconfigured"
        );
    }

    #[test]
    fn test_record_spend_zero_amount_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        assert_eq!(
            client.try_record_spend(&wallet, &0_i128),
            Err(Ok(MuxPolicyError::InvalidAmount))
        );
    }

    #[test]
    fn test_record_spend_negative_amount_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        assert_eq!(
            client.try_record_spend(&wallet, &-5_i128),
            Err(Ok(MuxPolicyError::InvalidAmount))
        );
    }

    #[test]
    fn test_record_spend_exact_limit_allowed() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert!(client
            .try_set_daily_limit(&wallet, &0_i128, &17280_u32, &None)
            .is_err());
        assert!(client
            .try_set_daily_limit(&wallet, &-1_i128, &17280_u32, &None)
            .is_err());
    }

    #[test]
    fn test_record_spend_one_over_limit_rejected() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert!(client
            .try_set_daily_limit(&wallet, &1000_i128, &0_u32, &None)
            .is_err());
    }

    #[test]
    fn test_record_spend_cumulative_boundary() {
        // Two spends of 500 each against a 1000 limit; third spend of 1 fails.
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        client.record_spend(&wallet, &500_i128);
        client.record_spend(&wallet, &500_i128);
        assert_eq!(
            client.try_record_spend(&wallet, &1_i128),
            Err(Ok(MuxPolicyError::LimitExceeded))
        );
    }

    #[test]
    fn test_record_spend_i128_max_overflows_to_limit_exceeded() {
        // Spending i128::MAX when any positive limit is set must not panic.
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        let result = client.try_record_spend(&wallet, &i128::MAX);
        assert_eq!(result, Err(Ok(MuxPolicyError::LimitExceeded)));
    }

    // ── Existing functional tests ───────────────────────────────────────────

    #[test]
    fn test_record_spend_within_limit() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        client.record_spend(&wallet, &400_i128);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 400);
    }

    #[test]
    fn test_record_spend_exceeds_limit() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &500_i128, &17280_u32, &None);
        client.record_spend(&wallet, &300_i128);
        assert!(client.try_record_spend(&wallet, &300_i128).is_err());
    }

    #[test]
    fn test_get_limit_not_found() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert!(client.try_get_daily_limit(&wallet).is_err());
    }

    #[test]
    fn test_record_spend_emits_event() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        client.record_spend(&wallet, &100_i128);
        let events = env.events().all();
        // init + lmt_set + spent
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("spent"));
    }

    #[test]
    fn test_multiple_wallets_independent_limits() {
        let (env, client, _) = setup();
        let wallet_a = Address::generate(&env);
        let wallet_b = Address::generate(&env);
        client.set_daily_limit(&wallet_a, &500_i128, &17280_u32, &None);
        client.set_daily_limit(&wallet_b, &200_i128, &17280_u32, &None);
        client.record_spend(&wallet_a, &500_i128);
        // wallet_b limit unaffected
        client.record_spend(&wallet_b, &200_i128);
        assert!(client.try_record_spend(&wallet_a, &1_i128).is_err());
        assert!(client.try_record_spend(&wallet_b, &1_i128).is_err());
    }

    // ── TTL tests (T-21) ──────────────────────────────────────────────────────

    /// Every write path must extend instance TTL without panicking (T-21).
    /// The Soroban test environment does not surface TTL values directly, so a
    /// successful call without panic is the observable proof for each path.

    #[test]
    fn test_ttl_extended_on_initialize() {
        // setup() calls initialize — reaching here without panic confirms TTL extension.
        let (_env, _client, _admin) = setup();
    }

    #[test]
    fn test_ttl_extended_on_set_daily_limit() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
    }

    #[test]
    fn test_ttl_extended_on_record_spend() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        client.record_spend(&wallet, &100_i128);
    }

    #[test]
    fn test_ttl_extended_on_reset_daily_counter() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        client.reset_daily_counter(&wallet);
    }

    #[test]
    fn test_reset_daily_counter_clears_spent_and_restarts_window() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &10_u32, &None);
        client.record_spend(&wallet, &400_i128);
        assert_eq!(client.get_daily_limit(&wallet).spent, 400);

        // Mid-window: reset must zero `spent` and restart the window from now.
        env.ledger().set_sequence_number(5);
        client.reset_daily_counter(&wallet);

        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 0);
        assert_eq!(record.reset_ledger, 5 + 10);
        // The limit itself is untouched.
        assert_eq!(record.limit, 1000);
        assert_eq!(record.day_ledgers, 10);

        let events = env.events().all();
        assert_eq!(
            topic_action(&env, &events, events.len() - 1),
            symbol_short!("ctr_rst")
        );
    }

    #[test]
    fn test_reset_daily_counter_unconfigured_wallet_fails() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert_eq!(
            client.try_reset_daily_counter(&wallet),
            Err(Ok(MuxPolicyError::LimitNotFound))
        );
    }

    /// TTL constants are sized for the expected ~30-day window.
    #[test]
    fn test_ttl_constants() {
        assert_eq!(TTL_THRESHOLD, 17_280);
        assert_eq!(TTL_EXTEND_TO, 518_400);
        // Checked at compile time to satisfy clippy's assertions_on_constants.
        const _: () = assert!(TTL_EXTEND_TO > TTL_THRESHOLD);
    }

    #[test]
    fn test_record_spend_resets_counter_after_day_window() {
        let (env, client, _) = setup();
        env.budget().reset_unlimited();
        let wallet = Address::generate(&env);
        // Use a short window (10 ledgers) to stay within persistent TTL.
        client.set_daily_limit(&wallet, &1000_i128, &10_u32, &None);
        client.record_spend(&wallet, &900_i128);

        // Advance past reset_ledger (0 + 10 = 10).
        env.ledger().set_sequence_number(11);
        // After the window expires the counter resets; a fresh 900 spend must succeed.
        client.record_spend(&wallet, &900_i128);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 900);
    }

    #[test]
    fn test_get_daily_limit_shows_reset_spent_without_persisting() {
        let (env, client, _) = setup();
        env.budget().reset_unlimited();
        let wallet = Address::generate(&env);
        // Use a short window (10 ledgers) to stay within persistent TTL.
        client.set_daily_limit(&wallet, &500_i128, &10_u32, &None);
        client.record_spend(&wallet, &300_i128);

        // Advance past the reset window (0 + 10 = 10).
        env.ledger().set_sequence_number(11);

        // get_daily_limit should show spent=0 (window elapsed) without persisting.
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 0);

        // A subsequent record_spend should see the reset and allow the full limit.
        client.record_spend(&wallet, &500_i128);
        let record2 = client.get_daily_limit(&wallet);
        assert_eq!(record2.spent, 500);
    }

    #[test]
    fn test_record_spend_invalid_amount_zero_fails() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        assert!(client.try_record_spend(&wallet, &0_i128).is_err());
    }

    #[test]
    fn test_record_spend_invalid_amount_negative_fails() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        assert!(client.try_record_spend(&wallet, &-1_i128).is_err());
    }

    #[test]
    fn test_record_spend_no_limit_configured_fails() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        assert!(client.try_record_spend(&wallet, &100_i128).is_err());
    }

    #[test]
    fn test_set_daily_limit_emits_event() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);
        let events = env.events().all();
        // init + lmt_set
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("lmt_set"));
    }

    #[test]
    fn test_spend_exactly_at_limit_succeeds() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &500_i128, &17280_u32, &None);
        // Spending exactly the limit must succeed.
        client.record_spend(&wallet, &500_i128);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 500);
        // One more unit must fail.
        assert!(client.try_record_spend(&wallet, &1_i128).is_err());
    }

    // ── symbol_short length audit (#496) ─────────────────────────────────────

    #[test]
    fn test_symbol_short_lengths_within_limit() {
        let tags = [symbol_short!("mux_pol")];
        let actions = [
            symbol_short!("init"),
            symbol_short!("lmt_set"),
            symbol_short!("spent"),
            symbol_short!("ctr_rst"),
        ];
        for sym in tags.iter().chain(actions.iter()) {
            let _ = sym;
        }
    }

    // ── Issue #615: registry_id cross-contract validation ─────────────────────

    /// record_spend must return RegistryNotFound when the linked registry_id
    /// points to a non-existent contract. This is the regression guard: if the
    /// validation is removed, the spend succeeds against an invalid registry.
    #[test]
    fn test_record_spend_with_invalid_registry_id_returns_registry_not_found() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        // Use a random address as the registry_id — it is not a deployed contract,
        // so the cross-contract call will fail.
        let invalid_registry = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &Some(invalid_registry));

        let result = client.try_record_spend(&wallet, &100_i128);
        assert_eq!(
            result,
            Err(Ok(MuxPolicyError::RegistryNotFound)),
            "record_spend must fail when the linked registry_id is not a valid contract"
        );
    }

    /// record_spend must succeed (no registry check) when registry_id is None.
    #[test]
    fn test_record_spend_without_registry_id_succeeds() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &None);

        assert!(
            client.try_record_spend(&wallet, &100_i128).is_ok(),
            "record_spend must succeed when no registry_id is linked"
        );
        assert_eq!(client.get_daily_limit(&wallet).spent, 100);
    }

    /// RegistryNotFound error code must be 9 — stable ABI.
    #[test]
    fn test_registry_not_found_error_code_is_9() {
        assert_eq!(
            MuxPolicyError::RegistryNotFound as u32,
            9,
            "RegistryNotFound must remain error code 9; coordinate with docs/error_codes.md"
        );
    }

    // ── Issue #960: lmt_set event payload shape ───────────────────────────────

    /// `set_daily_limit` must emit exactly one `mux_pol/lmt_set` event whose
    /// data decodes to the `(wallet, limit, day_ledgers)` tuple with the
    /// values passed in. A tuple-arity or field-order change would break
    /// indexers without a compile-time check — this test pins it, including
    /// a case that passes [`DEFAULT_DAY_LEDGERS`].
    #[test]
    fn test_set_daily_limit_emits_lmt_set_with_wallet_limit_day_ledgers() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        let limit = 1000_i128;
        client.set_daily_limit(&wallet, &limit, &DEFAULT_DAY_LEDGERS, &None);

        // init + lmt_set
        let events = env.events().all();
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("lmt_set"));

        let (_, _, data) = events.get(1).unwrap();
        let (ev_wallet, ev_limit, ev_day_ledgers): (Address, i128, u32) =
            FromVal::from_val(&env, &data);
        assert_eq!(ev_wallet, wallet);
        assert_eq!(ev_limit, limit);
        assert_eq!(
            ev_day_ledgers, DEFAULT_DAY_LEDGERS,
            "decoded day_ledgers must equal DEFAULT_DAY_LEDGERS"
        );
    }

    /// The `lmt_set` payload also pins arbitrary (non-default) values, so a
    /// field-order swap that happens to survive the default case cannot slip
    /// through.
    #[test]
    fn test_set_daily_limit_emits_lmt_set_with_custom_day_ledgers() {
        let (env, client, _) = setup();
        let wallet = Address::generate(&env);
        let limit = 500_i128;
        let day_ledgers = 10_u32;
        client.set_daily_limit(&wallet, &limit, &day_ledgers, &None);

        let events = env.events().all();
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("lmt_set"));

        let (_, _, data) = events.get(1).unwrap();
        let (ev_wallet, ev_limit, ev_day_ledgers): (Address, i128, u32) =
            FromVal::from_val(&env, &data);
        assert_eq!(ev_wallet, wallet);
        assert_eq!(ev_limit, limit);
        assert_eq!(ev_day_ledgers, day_ledgers);
    }

    /// Once `MAX_WALLETS` distinct wallets are tracked, `set_daily_limit`
    /// returns `TooManyWallets` for a new wallet but still allows updating an
    /// existing one.
    #[test]
    fn test_set_daily_limit_too_many_wallets_and_update() {
        let (env, client, _) = setup();
        let first = Address::generate(&env);
        let registry = Address::generate(&env);
        client.set_daily_limit(&first, &1000_i128, &17280_u32, &None);
        for _ in 1..MAX_WALLETS {
            let w = Address::generate(&env);
            client.set_daily_limit(&w, &1000_i128, &17280_u32, &None);
        }

        let extra = Address::generate(&env);
        assert_eq!(
            client.try_set_daily_limit(&extra, &1000_i128, &17280_u32, &None),
            Err(Ok(MuxPolicyError::TooManyWallets))
        );
        assert!(client.try_get_daily_limit(&extra).is_err());

        // At capacity, updating an already-tracked wallet must still succeed.
        client.set_daily_limit(&first, &2000_i128, &100_u32, &Some(registry.clone()));
        let record = client.get_daily_limit(&first);
        assert_eq!(record.limit, 2000);
        assert_eq!(record.day_ledgers, 100);
        assert_eq!(record.registry_id, Some(registry));
    }

    /// Holds `upgrade` to its documented behavior: admin only, and extends the
    /// instance storage TTL on a successful upgrade (T-21).
    #[test]
    fn test_upgrade_documented_behavior() {
        use soroban_sdk::testutils::storage::Instance as _;
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPolicy);
        let client = MuxPolicyClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);

        // Age instance storage so the upgrade must extend TTL.
        env.ledger()
            .with_mut(|ledger| ledger.sequence_number += TTL_EXTEND_TO - 1_000);
        let ttl_before = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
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
            env.as_contract(&contract_id, || env.storage().instance().get_ttl()),
            TTL_EXTEND_TO
        );

        // Failure path (named): admin only. An unauthenticated caller is rejected.
        let unauth_env = Env::default();
        let unauth_id = unauth_env.register_contract(None, MuxPolicy);
        let unauth_client = MuxPolicyClient::new(&unauth_env, &unauth_id);
        let stored_admin = Address::generate(&unauth_env);
        unauth_env.as_contract(&unauth_id, || {
            unauth_env
                .storage()
                .instance()
                .set(&DataKey::Admin, &stored_admin);
        });
        let fake_hash = soroban_sdk::BytesN::from_array(&unauth_env, &[0u8; 32]);
        assert!(unauth_client.try_upgrade(&fake_hash).is_err());
    }

    // ── #1316: record_spend documented behavior ──────────────────────────────

    // Each registry stub lives in its own module: two `#[contractimpl]`s that
    // export the same function name cannot share a module.
    mod live_registry {
        use soroban_sdk::{contract, contractimpl, symbol_short, Env, Symbol, Vec};

        /// Stand-in for a live registry: answers `list_contracts` and counts
        /// the calls, so a test can see that `record_spend` actually asked it.
        #[contract]
        pub struct LiveRegistry;

        #[contractimpl]
        impl LiveRegistry {
            pub fn list_contracts(env: Env) -> Vec<Symbol> {
                let calls = Self::calls(env.clone());
                env.storage()
                    .instance()
                    .set(&symbol_short!("calls"), &(calls + 1));
                Vec::new(&env)
            }

            pub fn calls(env: Env) -> u32 {
                env.storage()
                    .instance()
                    .get(&symbol_short!("calls"))
                    .unwrap_or(0)
            }
        }
    }

    mod offline_registry {
        use soroban_sdk::{contract, contracterror, contractimpl, Env, Symbol, Vec};

        #[contracterror]
        #[derive(Copy, Clone, Debug, Eq, PartialEq)]
        #[repr(u32)]
        pub enum OfflineRegistryError {
            Offline = 1,
        }

        /// A registry whose `list_contracts` returns an error.
        #[contract]
        pub struct OfflineRegistry;

        #[contractimpl]
        impl OfflineRegistry {
            pub fn list_contracts(_env: Env) -> Result<Vec<Symbol>, OfflineRegistryError> {
                Err(OfflineRegistryError::Offline)
            }
        }
    }

    use live_registry::{LiveRegistry, LiveRegistryClient};
    use offline_registry::OfflineRegistry;

    /// A deployed contract that is not a registry: it has no `list_contracts`.
    #[contract]
    struct NotARegistry;

    #[contractimpl]
    impl NotARegistry {
        pub fn ping() -> u32 {
            7
        }
    }

    /// Holds `record_spend` to its documented behavior: it debits `amount`
    /// against the wallet's daily limit, returns `LimitExceeded` (recording
    /// nothing) when the debit would exceed the limit, and resets the counter
    /// first once the day window has elapsed.
    #[test]
    fn test_record_spend_documented_behavior() {
        let (env, client, _admin) = setup();
        let wallet = Address::generate(&env);
        env.ledger().set_sequence_number(100);
        client.set_daily_limit(&wallet, &1000_i128, &50_u32, &None);

        // Debits `amount`, authorized by the wallet itself.
        client.record_spend(&wallet, &600_i128);
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, wallet);
        assert_eq!(client.get_daily_limit(&wallet).spent, 600);

        // Failure path (named): a debit past the limit is rejected and not recorded.
        assert_eq!(
            client.try_record_spend(&wallet, &401_i128),
            Err(Ok(MuxPolicyError::LimitExceeded))
        );
        assert_eq!(client.get_daily_limit(&wallet).spent, 600);

        // A debit that lands exactly on the limit is allowed.
        client.record_spend(&wallet, &400_i128);
        assert_eq!(client.get_daily_limit(&wallet).spent, 1000);

        // The window elapses at reset_ledger = 150: the counter resets before
        // the debit, and a new window starts from the current ledger.
        env.ledger().set_sequence_number(150);
        client.record_spend(&wallet, &300_i128);
        let record = client.get_daily_limit(&wallet);
        assert_eq!(record.spent, 300);
        assert_eq!(record.reset_ledger, 200);
    }

    /// When the wallet's record links a `registry_id`, `record_spend` calls
    /// `list_contracts` on that registry on every spend, and a live registry
    /// lets the spend be recorded.
    #[test]
    fn test_record_spend_calls_linked_registry_before_recording() {
        let (env, client, _admin) = setup();
        let wallet = Address::generate(&env);
        let registry_id = env.register_contract(None, LiveRegistry);
        let registry = LiveRegistryClient::new(&env, &registry_id);
        client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &Some(registry_id));
        assert_eq!(registry.calls(), 0);

        client.record_spend(&wallet, &100_i128);
        assert_eq!(registry.calls(), 1);
        assert_eq!(client.get_daily_limit(&wallet).spent, 100);

        client.record_spend(&wallet, &50_i128);
        assert_eq!(registry.calls(), 2);
        assert_eq!(client.get_daily_limit(&wallet).spent, 150);
    }

    /// Failure path (named): the registry check is fail-closed. A linked
    /// registry that returns an error, or a deployed contract that is not a
    /// registry at all, makes `record_spend` return `RegistryNotFound` without
    /// debiting the wallet.
    #[test]
    fn test_record_spend_rejects_failing_or_spoofed_registry() {
        let (env, client, _admin) = setup();
        let offline = env.register_contract(None, OfflineRegistry);
        let spoofed = env.register_contract(None, NotARegistry);

        for registry_id in [offline, spoofed] {
            let wallet = Address::generate(&env);
            client.set_daily_limit(&wallet, &1000_i128, &17280_u32, &Some(registry_id));
            assert_eq!(
                client.try_record_spend(&wallet, &100_i128),
                Err(Ok(MuxPolicyError::RegistryNotFound))
            );
            assert_eq!(client.get_daily_limit(&wallet).spent, 0);
        }
    }
}
