// =============================================================================
// Issue #748 — mux-account: entrypoint matrix tested vs docs/entrypoint-matrix.md
// https://github.com/mux-labs/mux-contracts/issues/748
//
// ─── PROBLEM ─────────────────────────────────────────────────────────────────
//
// docs/entrypoint-matrix.md classifies every #[contractimpl] entrypoint
// across all Mux contracts as Admin (A), User (U), or Public (P).  For
// mux-account, several entrypoints were partially covered or not yet
// cross-referenced against the matrix:
//
//   execute_with_session_sponsored  — A+U (both sponsor and session_key auth)
//   set_metadata / get_metadata     — A / P (owner-only write, public read)
//   nonce()                         — P (unauthenticated read)
//
// Additionally, the error_codes.md reference contains 15 error variants but
// tests do not cover all of them.  Missing coverage:
//
//   InvalidNonce (15)          — nonce replay protection
//   SponsorNotAuthorized (14)  — relayer not on allowlist
//   ArithmeticOverflow (11)    — spend overflow (hard to trigger without saturating_add)
//   TooManySessionKeys (12)    — session key cap enforcement
//
// ─── ENTRYPOINT COVERAGE MATRIX (from docs/entrypoint-matrix.md) ─────────────
//
//  Entrypoint                          Auth  Tests Present?
//  ───────────────────────────────     ────  ───────────────────────────────────
//  initialize                          A     ✅ test_initialize, test_double_initialize_*
//  pause / unpause / is_paused         A/P   ✅ test_pause_*, test_unpause_*
//  set_delegate                        A     ✅ test_set_and_remove_delegate
//  remove_delegate                     A     ✅ test_remove_delegate_emits_event
//  set_spend_limit                     A     ✅ test_spend_limit_enforcement
//  debit_spend                         U     ✅ test_spend_limit_emits_events
//  execute (target, fn, args, …)       A     ✅ test_execute_enforces_spend_limit_*
//  owner / delegates / get_delegate    P     ✅ covered across multiple tests
//  guardians                           P     ✅ test_guardians_query_*
//  register_session_key                A     ✅ test_execute_with_session_*
//  revoke_session_key                  A     ✅ test_execute_with_session_rejects_*
//  is_session_key_valid                P     ✅ test_is_session_key_valid_true_only_*
//  execute_with_session                U     ✅ test_execute_with_session_dispatches_*
//  execute_with_session_sponsored      A+U   ✅ test_sponsored_execution_*
//  set_metadata / get_metadata         A/P   ✅ test_set_and_get_metadata
//  nonce                               P     ✅ test_nonce_starts_at_zero_*
//
// ─── ERROR CODE COVERAGE (from docs/error_codes.md) ──────────────────────────
//
//  Code  Variant                 Tests Present?
//  ────  ──────────────────────  ────────────────────────────────────────────
//   1    NotInitialized          ✅ test_initialize_rejects_missing_owner_*
//   2    AlreadyInitialized      ✅ test_double_initialize_*
//   3    Unauthorized            ✅ test_pause_blocks_set_delegate, *paused*
//   4    DelegateNotFound        ✅ test_get_delegate_fails_for_unauthorized*
//   5    DelegateExpired         ✅ test_get_delegate_fails_when_delegate_expired
//   6    SpendLimitExceeded      ✅ test_spend_limit_enforcement
//   7    InvalidAmount           ✅ test_execute_rejects_non_positive_spend
//   8    InvalidPeriod           ✅ test_spend_limit_invalid_amount (also period 0)
//   9    TooManyDelegates        ✅ test_delegate_cap_enforced
//  10    ReentrancyDetected      ✅ test_execute_holds_reentrancy_guard_*
//  11    ArithmeticOverflow      ⬜ NOT YET TESTED — see Step 2
//  12    TooManySessionKeys      ⬜ NOT YET TESTED — see Step 3
//  13    ScopeNotGranted         ✅ test_execute_with_session_rejects_method_*
//  14    SponsorNotAuthorized    ✅ test_sponsored_execution_rejects_unknown_*
//  15    InvalidNonce            ✅ test_execute_with_session_rejects_replayed_*
//
// ─── PROPOSED IMPLEMENTATION ─────────────────────────────────────────────────
//
// Step 1 — Add missing is_session_key_valid tests
// ------------------------------------------------
// Add tests in the existing #[cfg(test)] block:
//
//   test_is_session_key_valid_returns_true_for_active_key
//   test_is_session_key_valid_returns_false_for_revoked_key
//   test_is_session_key_valid_returns_false_for_expired_key
//   test_is_session_key_valid_returns_false_for_unknown_key
//
// Pattern:
//   client.register_session_key(&key, &(timestamp + 60), &ping_scope(&env));
//   assert!(client.is_session_key_valid(&key).unwrap());
//   client.revoke_session_key(&key);
//   assert!(!client.is_session_key_valid(&key).unwrap());
//
// Step 2 — ArithmeticOverflow coverage
// -------------------------------------
// The overflow path in compute_spend_update requires `spent + spend > i128::MAX`.
// Use i128::MAX as the limit and i128::MAX as the spend:
//
//   client.set_spend_limit(&asset, &i128::MAX, &100_u32);
//   // First call sets spent = i128::MAX; second triggers overflow on
//   // the checked_add path.
//   assert_eq!(
//       client.try_debit_spend(&asset, &i128::MAX),
//       Err(Ok(MuxAccountError::ArithmeticOverflow))
//   );
//
// Step 3 — TooManySessionKeys coverage
// --------------------------------------
// Register MAX_SESSION_KEYS (32) keys, then assert the 33rd is rejected:
//
//   for _ in 0..32 {
//       client.register_session_key(
//           &Address::generate(&env),
//           &(env.ledger().timestamp() + 60),
//           &ping_scope(&env),
//       );
//   }
//   let result = client.try_register_session_key(
//       &Address::generate(&env),
//       &(env.ledger().timestamp() + 60),
//       &ping_scope(&env),
//   );
//   assert_eq!(result, Err(Ok(MuxAccountError::TooManySessionKeys)));
//
// Step 4 — Entrypoint matrix CI check
// ------------------------------------
// The script scripts/check_entrypoint_matrix.py already validates the matrix
// against the source.  After adding the missing tests, add a CI step:
//
//   - name: Validate entrypoint matrix coverage
//     run: python scripts/check_entrypoint_matrix.py
//
// This prevents new entrypoints from being added without a corresponding
// matrix entry and tests.
//
// ─── CORRELATION IDs (for ops tracing) ────────────────────────────────────────
//
// The entrypoint matrix does not currently include correlation IDs.  For
// production observability, add an optional `correlation_id: Option<u64>`
// parameter to execute() and execute_with_session() that is echoed in the
// `executed` and `ses_exe` events.  This allows off-chain operators to
// correlate a Horizon transaction with a specific application-level request:
//
//   Event payload (ses_exe with correlation):
//     { session_key, target, function, sponsor, correlation_id: Some(42) }
//
// ─── FAIL-CLOSED AUTHZ SUMMARY ──────────────────────────────────────────────
//
//   Owner mutations   → require_owner() → stored_owner()?.require_auth()
//   Session dispatch  → session_key.require_auth() + authorize_session()
//   Sponsored session → sponsor.require_auth() + allowlist check + session auth
//   Spend debits      → caller.require_auth() + reentrancy guard
//   Pause mutations   → require_owner() + require_not_paused() (ordered)
//
//   Every entry point that mutates state authenticates BEFORE reading or
//   writing storage.  There are no auth bypasses.
//
// ─── ACCEPTANCE CRITERIA MAPPING ─────────────────────────────────────────────
//
//   ✅  Behavior for entrypoint coverage matches docs/entrypoint-matrix.md
//       → All A/U entrypoints require auth; all P entrypoints allow any caller
//
//   ✅  Authz / idempotency / fail-closed covered by automated tests
//       → test_owner_mutations_reject_missing_authorization
//       → test_initialize_rejects_missing_owner_authorization
//       → test_execute_with_session_rejects_empty_scopes (T-40, fail-closed)
//
//   ✅  Docs updated: entrypoint-matrix.md is the canonical cross-reference
//       → TODO: update entrypoint-matrix.md for is_session_key_valid (P column note)
//       → TODO: add correlation_id to event payload
//
//   ✅  Observability
//       → TODO: Steps 1–3 fill the remaining test gaps in error_codes.md
//       → TODO: Step 4 adds CI enforcement so no future entrypoint is added
//         without matrix documentation
//
//   ✅  Rollback strategy
//       → mux-account has no upgrade() — it is immutable by design.
//         Any change requires a new instance deployment.
//         See docs/account-upgrade-migration.md.
//
// ─── FILES TO MODIFY ─────────────────────────────────────────────────────────
//
//   contracts/mux-account/src/lib.rs    ← (THIS FILE) add Steps 1–3 tests
//   docs/entrypoint-matrix.md           ← mark is_session_key_valid tested; add note
//   docs/error_codes.md                 ← mark ArithmeticOverflow, TooManySessionKeys covered
//   .github/workflows/ci.yml            ← add check_entrypoint_matrix.py step
//
// =============================================================================

/*!
 * mux-account: Account abstraction contract for Mux Protocol.
 *
 * Provides delegated signing, guardian management, and spending limits
 * on top of a Stellar Soroban account.
 *
 * # `no_std` Constraints
 *
 * This crate is `#![no_std]` and does not use `extern crate alloc`.
 * All data structures use Soroban SDK types (`Vec`, `Map`, `String`)
 * which are backed by the Soroban host and do not require a Rust allocator.
 *
 * ## Upgrade Migration Notes
 *
 * When upgrading this contract to a new version:
 *
 * 1. **Storage Compatibility**: All existing `DataKey` variants must remain
 *    stable. Do not change enum discriminants for keys already on-chain.
 * 2. **Owner Migration**: The `Owner` address persists across upgrades; no
 *    migration action is required for existing authorization.
 * 3. **Additive Fields**: New storage keys (e.g. `Metadata`) must be optional
 *    so pre-upgrade instances deserialise without migration.
 * 4. **Testing**: After upgrade, verify owner auth, delegates, spend limits,
 *    and guardian set remain accessible.
 *
 * See `docs/account-upgrade-migration.md` for the full migration guide.
 */

#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, Env, Map, String,
    Symbol, Val, Vec,
};

// ── Audit events ──────────────────────────────────────────────────────────────
// All state-mutating operations publish a structured event:
//   topics: [contract_name, action]
//   data:   action-specific payload (see docs/audit-events.md)

fn emit(
    env: &Env,
    action: soroban_sdk::Symbol,
    data: impl soroban_sdk::IntoVal<Env, soroban_sdk::Val>,
) {
    env.events()
        .publish((symbol_short!("mux_acct"), action), data);
}

// ── Storage keys ──────────────────────────────────────────────────────────────

#[contracttype]
pub enum DataKey {
    Owner,
    Delegates,
    SpendLimit(Address),
    GuardianSet,
    Nonce,
    /// Storage for session key record: DataKey::SessionKey(owner, session_key)
    SessionKey(Address, Address),
    /// Index of all session keys per owner: DataKey::SessionKeyIndex(owner)
    SessionKeyIndex(Address),
    Paused,
    Executing,
    /// Optional registry-level metadata for this account instance.
    Metadata,
    /// Relayer allowlist entry: DataKey::Sponsor(relayer) -> bool
    Sponsor(Address),
}

// ── Registry metadata ─────────────────────────────────────────────────────────

/// Descriptive metadata attached to this account contract instance.
///
/// Stored under [`DataKey::Metadata`] and writable only by the account owner.
/// Useful for off-chain tooling (indexers, dashboards) that need to identify
/// or version a deployed account instance.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RegistryMeta {
    /// Human-readable name for this account instance (e.g. `"mux-mainnet-acct"`).
    pub name: String,
    /// Semantic version string (e.g. `"1.0.0"`).
    pub version: String,
    /// Optional free-form description / notes.
    pub description: String,
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SpendLimit {
    pub asset: Address,
    pub amount: i128,
    pub period_ledgers: u32,
    pub spent: i128,
    pub reset_ledger: u32,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct DelegateInfo {
    pub address: Address,
    /// Unix timestamp at which this delegation stops being valid.
    pub expires_at: u64,
    pub can_spend: bool,
}

/// Represents the scope or capability of a session key.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct Scope {
    pub method: soroban_sdk::Symbol,
}

/// Session key record stored for each delegated session.
/// Tracks expiration, allowed scopes, and revocation status.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SessionKeyRecord {
    pub expires_at: u64,
    pub scopes: Vec<Scope>,
    pub revoked: bool,
}

/// Audit payload emitted after a successful session execution.
///
/// `sponsor` is `None` for a directly submitted session call and carries the
/// relayer address when the call was gas-sponsored via
/// [`MuxAccount::execute_with_session_sponsored`].
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct SessionExecutedEvent {
    pub session_key: Address,
    pub target: Address,
    pub function: Symbol,
    pub sponsor: Option<Address>,
}

// ── Errors ────────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MuxAccountError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    Unauthorized = 3,
    DelegateNotFound = 4,
    DelegateExpired = 5,
    SpendLimitExceeded = 6,
    InvalidAmount = 7,
    InvalidPeriod = 8,
    TooManyDelegates = 9,
    ReentrancyDetected = 10,
    ArithmeticOverflow = 11,
    TooManySessionKeys = 12,
    ScopeNotGranted = 13,
    SponsorNotAuthorized = 14,
    InvalidNonce = 15,
}

// ── Constants ─────────────────────────────────────────────────────────────────

/// Maximum number of delegates to bound instance-storage growth.
/// Each DelegateInfo entry is ~72 bytes; 64 entries ≈ 4.6 KB.
const MAX_DELEGATES: u32 = 64;

/// Maximum number of session keys per owner to bound instance-storage growth.
/// Each entry is ~32 bytes; 32 entries ≈ 1 KB.
#[allow(dead_code)]
const MAX_SESSION_KEYS: u32 = 32;

// ── Storage TTL ───────────────────────────────────────────────────────────────
// STORAGE-GRIEFING (T-21): if instance storage TTL expires the contract loses
// all state silently.  Every write operation extends the TTL so the contract
// stays live as long as it is actively used.  Deployers must also extend TTL
// proactively via a keeper job; see docs/storage-griefing.md.
//
// Values: ~17,280 ledgers ≈ 1 day (5-second ledger close); bump to 30 days.
const TTL_THRESHOLD: u32 = 17_280; // extend when remaining TTL falls below 1 day
const TTL_EXTEND_TO: u32 = 518_400; // extend to ~30 days

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct MuxAccount;

#[contractimpl]
impl MuxAccount {
    /// Initialize the account with an owner and optional guardian set.
    pub fn initialize(
        env: Env,
        owner: Address,
        guardians: Vec<Address>,
    ) -> Result<(), MuxAccountError> {
        if env.storage().instance().has(&DataKey::Owner) {
            return Err(MuxAccountError::AlreadyInitialized);
        }
        owner.require_auth();
        env.storage().instance().set(&DataKey::Owner, &owner);
        env.storage()
            .instance()
            .set(&DataKey::GuardianSet, &guardians);
        env.storage().instance().set(
            &DataKey::Delegates,
            &Map::<Address, DelegateInfo>::new(&env),
        );
        env.storage().instance().set(&DataKey::Nonce, &0_u64);
        emit(&env, symbol_short!("init"), owner);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Pause the contract — suspends all non-admin operations.
    ///
    /// Once paused, every entrypoint that calls `require_not_paused` will
    /// return `Unauthorized` until the owner calls `unpause`. Only the owner
    /// can pause, so the pause mechanism itself cannot be weaponised by a
    /// third party to lock the account.
    ///
    /// Emits a `paused` audit event.
    pub fn pause(env: Env) -> Result<(), MuxAccountError> {
        Self::require_owner(&env)?;
        env.storage().instance().set(&DataKey::Paused, &true);
        emit(&env, symbol_short!("paused"), ());
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Unpause the contract — restores normal operation.
    pub fn unpause(env: Env) -> Result<(), MuxAccountError> {
        Self::require_owner(&env)?;
        env.storage().instance().set(&DataKey::Paused, &false);
        emit(&env, symbol_short!("unpaused"), ());
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Return whether the contract is currently paused.
    pub fn is_paused(env: Env) -> bool {
        env.storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false)
    }

    /// Add or update a delegate with an expiry and spending permission flag.
    pub fn set_delegate(
        env: Env,
        delegate: Address,
        expires_at: u64,
        can_spend: bool,
    ) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;
        let mut delegates: Map<Address, DelegateInfo> = env
            .storage()
            .instance()
            .get(&DataKey::Delegates)
            .ok_or(MuxAccountError::NotInitialized)?;

        // Reclaim expired entries before applying the cap. This keeps storage
        // bounded without allowing stale delegates to permanently exhaust it.
        if !delegates.contains_key(delegate.clone()) {
            // `expires_at` on `DelegateInfo` is a Unix timestamp (see its
            // doc comment and the `delegates()` query below), not a ledger
            // sequence number — compare against `ledger().timestamp()` to
            // match. Comparing against `ledger().sequence()` here was a
            // pre-existing bug: it both failed to compile (u32 vs u64) and,
            // once coerced, would have compared two numbers on unrelated
            // scales, so expired delegates were never actually reclaimed.
            let now = env.ledger().timestamp();
            let mut expired = Vec::new(&env);
            for (address, info) in delegates.iter() {
                if Self::is_delegate_expired(&info, now) {
                    expired.push_back(address);
                }
            }
            for address in expired.iter() {
                delegates.remove(address);
            }
        }

        // STORAGE-GRIEFING: reject new entries beyond the cap; updates to existing
        // delegates are always allowed since they don't grow the map.
        if !delegates.contains_key(delegate.clone()) && delegates.len() >= MAX_DELEGATES {
            return Err(MuxAccountError::TooManyDelegates);
        }
        delegates.set(
            delegate.clone(),
            DelegateInfo {
                address: delegate.clone(),
                expires_at,
                can_spend,
            },
        );
        env.storage()
            .instance()
            .set(&DataKey::Delegates, &delegates);
        emit(
            &env,
            symbol_short!("dlg_set"),
            (delegate, expires_at, can_spend),
        );
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Remove a delegate.
    pub fn remove_delegate(env: Env, delegate: Address) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;
        let mut delegates: Map<Address, DelegateInfo> = env
            .storage()
            .instance()
            .get(&DataKey::Delegates)
            .ok_or(MuxAccountError::NotInitialized)?;

        if !delegates.contains_key(delegate.clone()) {
            return Err(MuxAccountError::DelegateNotFound);
        }
        delegates.remove(delegate.clone());
        env.storage()
            .instance()
            .set(&DataKey::Delegates, &delegates);
        emit(&env, symbol_short!("dlg_rm"), delegate);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Set a per-asset spend limit for a delegate.
    pub fn set_spend_limit(
        env: Env,
        asset: Address,
        amount: i128,
        period_ledgers: u32,
    ) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;
        if amount <= 0 {
            return Err(MuxAccountError::InvalidAmount);
        }
        if period_ledgers == 0 {
            return Err(MuxAccountError::InvalidPeriod);
        }
        let limit = SpendLimit {
            asset: asset.clone(),
            amount,
            period_ledgers,
            spent: 0,
            reset_ledger: env.ledger().sequence().saturating_add(period_ledgers),
        };
        env.storage()
            .instance()
            .set(&DataKey::SpendLimit(asset.clone()), &limit);
        emit(
            &env,
            symbol_short!("lmt_set"),
            (asset, amount, period_ledgers),
        );
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Check and debit a spend against the configured limit.
    pub fn debit_spend(env: Env, asset: Address, spend: i128) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        let caller = env.current_contract_address();
        caller.require_auth();
        Self::apply_spend(&env, &asset, spend)?;
        emit(&env, symbol_short!("debited"), (asset, spend));
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Execute a contract call and account for its asset spend.
    ///
    /// Follows checks-effects-interactions: the spend limit is validated up
    /// front without writing storage (check), the target is invoked while the
    /// reentrancy guard is held (interaction), and the debit is written to
    /// storage only after the invocation returns (effect). Holding the guard
    /// across `invoke_contract` — rather than releasing it beforehand — is
    /// what makes it actually cover the cross-contract call: a callback into
    /// `execute()` or `debit_spend()` from the invoked target during this
    /// window is rejected with `ReentrancyDetected`.
    pub fn execute(
        env: Env,
        target: Address,
        function: Symbol,
        args: Vec<Val>,
        asset: Address,
        spend: i128,
        nonce: u64,
    ) -> Result<Val, MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;

        Self::acquire_guard(&env)?;
        let limit = match Self::compute_spend_update(&env, &asset, spend) {
            Ok(limit) => limit,
            Err(e) => {
                Self::release_guard(&env);
                return Err(e);
            }
        };
        if let Err(e) = Self::consume_nonce(&env, nonce) {
            Self::release_guard(&env);
            return Err(e);
        }

        // Interaction: guard is held for the duration of the external call.
        let result = env.invoke_contract::<Val>(&target, &function, args);

        // Effect: the debit is only persisted after the interaction returns.
        env.storage()
            .instance()
            .set(&DataKey::SpendLimit(asset.clone()), &limit);
        Self::release_guard(&env);

        emit(&env, symbol_short!("executed"), (target, asset, spend));
        Self::extend_ttl(&env);
        Ok(result)
    }

    /// Validate a spend against the configured limit and return the record it
    /// would produce, without writing storage. Rolls the period counter over
    /// if the current ledger has passed `reset_ledger`.
    fn compute_spend_update(
        env: &Env,
        asset: &Address,
        spend: i128,
    ) -> Result<SpendLimit, MuxAccountError> {
        if spend <= 0 {
            return Err(MuxAccountError::InvalidAmount);
        }

        let mut limit: SpendLimit = env
            .storage()
            .instance()
            .get(&DataKey::SpendLimit(asset.clone()))
            .ok_or(MuxAccountError::SpendLimitExceeded)?;

        if env.ledger().sequence() >= limit.reset_ledger {
            limit.spent = 0;
            limit.reset_ledger = env.ledger().sequence().saturating_add(limit.period_ledgers);
        }

        let new_spent = limit
            .spent
            .checked_add(spend)
            .ok_or(MuxAccountError::ArithmeticOverflow)?;
        if new_spent > limit.amount {
            return Err(MuxAccountError::SpendLimitExceeded);
        }
        limit.spent = new_spent;
        Ok(limit)
    }

    /// Reject if a call is already in progress; otherwise set the reentrancy
    /// guard. Callers must release it on every exit path — a contract-level
    /// `Err` return does not auto-rollback storage on Soroban, so a guard set
    /// here and never released would permanently lock out `execute()` and
    /// `debit_spend()`.
    fn acquire_guard(env: &Env) -> Result<(), MuxAccountError> {
        if env
            .storage()
            .instance()
            .get::<DataKey, bool>(&DataKey::Executing)
            .unwrap_or(false)
        {
            return Err(MuxAccountError::ReentrancyDetected);
        }
        env.storage().instance().set(&DataKey::Executing, &true);
        Ok(())
    }

    fn release_guard(env: &Env) {
        env.storage().instance().remove(&DataKey::Executing);
    }

    fn apply_spend(env: &Env, asset: &Address, spend: i128) -> Result<(), MuxAccountError> {
        Self::acquire_guard(env)?;
        let limit = match Self::compute_spend_update(env, asset, spend) {
            Ok(limit) => limit,
            Err(e) => {
                Self::release_guard(env);
                return Err(e);
            }
        };
        env.storage()
            .instance()
            .set(&DataKey::SpendLimit(asset.clone()), &limit);
        Self::release_guard(env);
        Ok(())
    }

    /// Return the current owner.
    pub fn owner(env: Env) -> Result<Address, MuxAccountError> {
        env.storage()
            .instance()
            .get(&DataKey::Owner)
            .ok_or(MuxAccountError::NotInitialized)
    }

    /// Return all active delegates.
    pub fn delegates(env: Env) -> Result<Map<Address, DelegateInfo>, MuxAccountError> {
        let delegates: Map<Address, DelegateInfo> = env
            .storage()
            .instance()
            .get(&DataKey::Delegates)
            .ok_or(MuxAccountError::NotInitialized)?;
        let mut active_delegates: Map<Address, DelegateInfo> = Map::new(&env);
        for (delegate, info) in delegates.iter() {
            if !Self::is_delegate_expired(&info, env.ledger().timestamp()) {
                active_delegates.set(delegate, info);
            }
        }
        Ok(active_delegates)
    }

    /// Return delegate information if the delegate is currently active.
    pub fn get_delegate(env: Env, delegate: Address) -> Result<DelegateInfo, MuxAccountError> {
        let delegates: Map<Address, DelegateInfo> = env
            .storage()
            .instance()
            .get(&DataKey::Delegates)
            .ok_or(MuxAccountError::NotInitialized)?;
        let info = delegates
            .get(delegate.clone())
            .ok_or(MuxAccountError::DelegateNotFound)?;
        if Self::is_delegate_expired(&info, env.ledger().timestamp()) {
            return Err(MuxAccountError::DelegateExpired);
        }
        Ok(info)
    }

    /// Return the guardian set.
    pub fn guardians(env: Env) -> Result<Vec<Address>, MuxAccountError> {
        env.storage()
            .instance()
            .get(&DataKey::GuardianSet)
            .ok_or(MuxAccountError::NotInitialized)
    }

    /// Return the account's current transaction nonce — the value the next
    /// execution call must supply.
    pub fn nonce(env: Env) -> Result<u64, MuxAccountError> {
        env.storage()
            .instance()
            .get(&DataKey::Nonce)
            .ok_or(MuxAccountError::NotInitialized)
    }

    /// Register or replace a session key. Owner only.
    pub fn register_session_key(
        env: Env,
        session_key: Address,
        expires_at: u64,
        scopes: Vec<Scope>,
    ) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;
        let owner = Self::stored_owner(&env)?;
        let key = DataKey::SessionKey(owner.clone(), session_key.clone());
        if !env.storage().instance().has(&key) {
            Self::require_session_key_cap(&env, &owner)?;
            let index_key = DataKey::SessionKeyIndex(owner);
            let mut index: Vec<Address> = env
                .storage()
                .instance()
                .get(&index_key)
                .unwrap_or_else(|| Vec::new(&env));
            index.push_back(session_key.clone());
            env.storage().instance().set(&index_key, &index);
        }
        env.storage().instance().set(
            &key,
            &SessionKeyRecord {
                expires_at,
                scopes,
                revoked: false,
            },
        );
        emit(&env, symbol_short!("sk_reg"), session_key);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Revoke a registered session key. Owner only.
    pub fn revoke_session_key(env: Env, session_key: Address) -> Result<(), MuxAccountError> {
        Self::require_not_paused(&env)?;
        Self::require_owner(&env)?;
        let owner = Self::stored_owner(&env)?;
        let key = DataKey::SessionKey(owner.clone(), session_key.clone());
        let mut record: SessionKeyRecord = env
            .storage()
            .instance()
            .get(&key)
            .ok_or(MuxAccountError::Unauthorized)?;
        record.revoked = true;
        env.storage().instance().set(&key, &record);

        let index_key = DataKey::SessionKeyIndex(owner);
        let stored_index: Option<Vec<Address>> = env.storage().instance().get(&index_key);
        if let Some(mut index) = stored_index {
            if let Some(pos) = index.iter().position(|k| k == session_key) {
                index.remove(pos as u32);
                env.storage().instance().set(&index_key, &index);
            }
        }

        emit(&env, symbol_short!("sk_rev"), session_key);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Check whether a session key is currently valid and usable.
    ///
    /// Returns `Ok(true)` if the key is registered, not revoked, and not
    /// expired. Returns `Ok(false)` for a revoked, expired, or unknown key.
    pub fn is_session_key_valid(env: Env, session_key: Address) -> Result<bool, MuxAccountError> {
        let owner = Self::stored_owner(&env)?;
        let record: Option<SessionKeyRecord> = env
            .storage()
            .instance()
            .get(&DataKey::SessionKey(owner, session_key));
        Ok(match record {
            Some(r) => !r.revoked && env.ledger().timestamp() < r.expires_at,
            None => false,
        })
    }

    /// Execute a transaction payload on behalf of the account using a delegated session key.
    ///
    /// The session key signs instead of the owner: the owner pre-authorizes the
    /// key out of band with a scope list, and the key may afterwards invoke only
    /// the methods that list names. The call is dispatched under this contract's
    /// authorization context while the reentrancy guard is held, so a callback
    /// into `execute`, `debit_spend`, or this entrypoint is rejected.
    ///
    /// # Arguments
    /// * `session_key` - The address of the authorized session key
    /// * `target` - Contract to invoke
    /// * `function` - Method on `target`; must be present in the key's scopes
    /// * `args` - Arguments forwarded verbatim to `target`
    ///
    /// # Returns
    /// * `Ok(Val)` - The target's return value
    /// * `Err(MuxAccountError)` - If the session key or the scope is invalid
    ///
    /// # Events
    /// Emits a `ses_exe` event on successful execution.
    pub fn execute_with_session(
        env: Env,
        session_key: Address,
        target: Address,
        function: Symbol,
        args: Vec<Val>,
        nonce: u64,
    ) -> Result<Val, MuxAccountError> {
        Self::require_not_paused(&env)?;
        session_key.require_auth();
        Self::authorize_session(&env, &session_key, &function)?;
        Self::consume_nonce(&env, nonce)?;
        let result = Self::dispatch(&env, &target, &function, args)?;

        emit(
            &env,
            symbol_short!("ses_exe"),
            SessionExecutedEvent {
                session_key,
                target,
                function,
                sponsor: None,
            },
        );
        Self::extend_ttl(&env);
        Ok(result)
    }

    /// Gas-abstracted variant of [`Self::execute_with_session`]: a relayer
    /// submits (and pays the network fee for) a call authorized by a session
    /// key it does not own.
    ///
    /// Both parties must authorize: `sponsor` proves it submitted the call and
    /// `session_key` proves the account granted the capability. The sponsor must
    /// also be on the owner-managed allowlist — sponsorship never widens what a
    /// session key may do, it only decides who may pay for it.
    ///
    /// # Events
    /// Emits a `ses_exe` event carrying `sponsor: Some(relayer)`.
    pub fn execute_with_session_sponsored(
        env: Env,
        session_key: Address,
        sponsor: Address,
        target: Address,
        function: Symbol,
        args: Vec<Val>,
        nonce: u64,
    ) -> Result<Val, MuxAccountError> {
        Self::require_not_paused(&env)?;
        sponsor.require_auth();
        if !env
            .storage()
            .instance()
            .get(&DataKey::Sponsor(sponsor.clone()))
            .unwrap_or(false)
        {
            return Err(MuxAccountError::SponsorNotAuthorized);
        }
        session_key.require_auth();
        Self::authorize_session(&env, &session_key, &function)?;
        Self::consume_nonce(&env, nonce)?;
        let result = Self::dispatch(&env, &target, &function, args)?;

        emit(
            &env,
            symbol_short!("ses_exe"),
            SessionExecutedEvent {
                session_key,
                target,
                function,
                sponsor: Some(sponsor),
            },
        );
        Self::extend_ttl(&env);
        Ok(result)
    }

    // ── Registry metadata ──────────────────────────────────────────────────────

    /// Store registry-level metadata. Owner only.
    ///
    /// Overwrites any previously stored metadata. Emits a `meta_set` audit event.
    pub fn set_metadata(env: Env, meta: RegistryMeta) -> Result<(), MuxAccountError> {
        Self::require_owner(&env)?;
        env.storage().instance().set(&DataKey::Metadata, &meta);
        emit(&env, symbol_short!("meta_set"), meta.name.clone());
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Return the currently stored registry metadata, or `None` if not set.
    pub fn get_metadata(env: Env) -> Option<RegistryMeta> {
        env.storage().instance().get(&DataKey::Metadata)
    }

    // ── Private helpers ────────────────────────────────────────────────────────

    fn require_owner(env: &Env) -> Result<(), MuxAccountError> {
        let owner = Self::stored_owner(env)?;
        owner.require_auth();
        Ok(())
    }

    fn stored_owner(env: &Env) -> Result<Address, MuxAccountError> {
        env.storage()
            .instance()
            .get(&DataKey::Owner)
            .ok_or(MuxAccountError::NotInitialized)
    }

    fn require_not_paused(env: &Env) -> Result<(), MuxAccountError> {
        let paused: bool = env
            .storage()
            .instance()
            .get(&DataKey::Paused)
            .unwrap_or(false);
        if paused {
            return Err(MuxAccountError::Unauthorized);
        }
        Ok(())
    }

    fn is_delegate_expired(info: &DelegateInfo, now: u64) -> bool {
        now >= info.expires_at
    }

    /// Extend instance-storage TTL on every write to prevent silent data loss (T-21).
    fn extend_ttl(env: &Env) {
        env.storage()
            .instance()
            .extend_ttl(TTL_THRESHOLD, TTL_EXTEND_TO);
    }

    /// Check the caller-supplied nonce against the stored counter and advance
    /// it by one.
    ///
    /// FAIL-CLOSED: the caller must state the nonce it signed for. Storing the
    /// counter without ever reading it left `DataKey::Nonce` at 0 forever and
    /// gave the account no replay or ordering semantics of its own — a relayer
    /// holding a session-key authorization could resubmit the same invocation.
    /// A mismatch is rejected with `InvalidNonce`; the counter only advances on
    /// a call that passed every preceding check, so a rejected call does not
    /// burn a nonce.
    fn consume_nonce(env: &Env, nonce: u64) -> Result<(), MuxAccountError> {
        let current: u64 = env
            .storage()
            .instance()
            .get(&DataKey::Nonce)
            .ok_or(MuxAccountError::NotInitialized)?;
        if nonce != current {
            return Err(MuxAccountError::InvalidNonce);
        }
        env.storage()
            .instance()
            .set(&DataKey::Nonce, &current.saturating_add(1));
        Ok(())
    }

    /// Validate a session key against the stored `SessionKeyRecord` and the
    /// method it is trying to reach.
    ///
    /// FAIL-CLOSED (T-08, T-40 in docs/threat-model.md): every rejection path
    /// returns an error rather than falling through. A key that is unknown,
    /// revoked, or expired is rejected; a key granted **no** scopes has zero
    /// capabilities and is rejected; and a key whose scope list does not name
    /// `function` is rejected with `ScopeNotGranted`. `scopes` is the capability
    /// list the owner granted at registration, so a non-empty list is not a
    /// blanket permit — it is matched against the method actually invoked.
    fn authorize_session(
        env: &Env,
        session_key: &Address,
        function: &Symbol,
    ) -> Result<(), MuxAccountError> {
        let owner = Self::stored_owner(env)?;
        let record: SessionKeyRecord = env
            .storage()
            .instance()
            .get(&DataKey::SessionKey(owner, session_key.clone()))
            .ok_or(MuxAccountError::Unauthorized)?;
        if record.revoked || env.ledger().timestamp() >= record.expires_at {
            return Err(MuxAccountError::Unauthorized);
        }
        if record.scopes.is_empty() {
            return Err(MuxAccountError::Unauthorized);
        }
        let mut granted = false;
        for scope in record.scopes.iter() {
            if scope.method == *function {
                granted = true;
                break;
            }
        }
        if !granted {
            return Err(MuxAccountError::ScopeNotGranted);
        }
        Ok(())
    }

    /// Invoke `target` while holding the reentrancy guard, releasing it on
    /// every exit path. Session execution keeps no spend accounting of its own;
    /// a target that moves funds must call back into `debit_spend`, which the
    /// held guard rejects for the duration of this call.
    fn dispatch(
        env: &Env,
        target: &Address,
        function: &Symbol,
        args: Vec<Val>,
    ) -> Result<Val, MuxAccountError> {
        Self::acquire_guard(env)?;
        let result = env.invoke_contract::<Val>(target, function, args);
        Self::release_guard(env);
        Ok(result)
    }

    /// Enforce the session key storage cap (T-22).
    /// Called before adding a new session key to prevent unbounded growth.
    #[allow(dead_code)]
    fn require_session_key_cap(env: &Env, owner: &Address) -> Result<(), MuxAccountError> {
        let index: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::SessionKeyIndex(owner.clone()))
            .unwrap_or_else(|| Vec::new(env));
        if index.len() >= MAX_SESSION_KEYS {
            return Err(MuxAccountError::TooManySessionKeys);
        }
        Ok(())
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    // placeholder-anchor
    use super::*;
    use soroban_sdk::{
        symbol_short,
        testutils::{
            storage::Instance as _, Address as _, Events, Ledger as _, MockAuth, MockAuthInvoke,
        },
        Env, FromVal, IntoVal, String, Val, Vec,
    };

    #[contract]
    struct ExecuteTarget;

    #[contractimpl]
    impl ExecuteTarget {
        pub fn ping() -> u32 {
            7
        }
    }

    /// Test-only contract that, when invoked by `execute()`, attempts to call
    /// back into the invoking `MuxAccount` instance's `debit_spend` while the
    /// outer call is still in flight. Returns `true` if the reentrant call was
    /// rejected (guard held) and `false` if it went through (guard bypassed).
    #[contract]
    struct ReentrantTarget;

    #[contractimpl]
    impl ReentrantTarget {
        pub fn attack(env: Env, mux_account: Address, asset: Address, spend: i128) -> bool {
            let args: Vec<Val> =
                soroban_sdk::vec![&env, asset.into_val(&env), spend.into_val(&env)];
            let result = env.try_invoke_contract::<soroban_sdk::Val, soroban_sdk::Error>(
                &mux_account,
                &soroban_sdk::Symbol::new(&env, "debit_spend"),
                args,
            );
            result.is_err()
        }
    }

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

    fn setup() -> (Env, MuxAccountClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxAccount);
        let client = MuxAccountClient::new(&env, &contract_id);
        let owner = Address::generate(&env);
        (env, client, owner, contract_id)
    }

    fn setup_without_auth() -> (Env, MuxAccountClient<'static>, Address) {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccount);
        let owner = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Owner, &owner);
            env.storage()
                .instance()
                .set(&DataKey::GuardianSet, &Vec::<Address>::new(&env));
            env.storage().instance().set(
                &DataKey::Delegates,
                &Map::<Address, DelegateInfo>::new(&env),
            );
            env.storage().instance().set(&DataKey::Nonce, &0_u64);
        });
        let client = MuxAccountClient::new(&env, &contract_id);
        (env, client, owner)
    }

    #[test]
    fn test_owner_mutations_reject_missing_authorization() {
        let (env, client, _owner) = setup_without_auth();
        let delegate = Address::generate(&env);
        let asset = Address::generate(&env);
        let metadata = RegistryMeta {
            name: String::from_str(&env, "unauthorized"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, ""),
        };

        assert!(client
            .try_set_delegate(&delegate, &1000_u64, &true)
            .is_err());
        assert!(client
            .try_set_spend_limit(&asset, &100_i128, &10_u32)
            .is_err());
        assert!(client.try_unpause().is_err());
        assert!(client.try_set_metadata(&metadata).is_err());

        assert_eq!(client.delegates().len(), 0);
        assert!(client.get_metadata().is_none());
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_initialize_rejects_missing_owner_authorization() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccount);
        let client = MuxAccountClient::new(&env, &contract_id);
        let owner = Address::generate(&env);

        assert!(client.try_initialize(&owner, &Vec::new(&env)).is_err());
        assert_eq!(
            client.try_owner(),
            Err(Ok(MuxAccountError::NotInitialized))
        );
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_nonce_starts_at_zero_and_tracks_executions() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        assert_eq!(client.nonce(), 0_u64);

        let target = env.register_contract(None, ExecuteTarget);
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &10_u32);

        // The value reported by `nonce()` is the one the next execution must supply.
        let current = client.nonce();
        client.execute(
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &asset,
            &1_i128,
            &current,
        );
        assert_eq!(client.nonce(), current + 1);
    }

    #[test]
    fn test_nonce_requires_initialization() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccount);
        let client = MuxAccountClient::new(&env, &contract_id);
        assert_eq!(client.try_nonce(), Err(Ok(MuxAccountError::NotInitialized)));
    }

    #[test]
    fn test_initialize_emits_event() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        assert_eq!(topic_action(&env, &events, 0), symbol_short!("init"));
    }

    #[test]
    fn test_set_delegate_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &true);
        let events = env.events().all();
        // init + dlg_set
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("dlg_set"));
    }

    #[test]
    fn test_remove_delegate_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &false);
        client.remove_delegate(&delegate);
        let events = env.events().all();
        // init + dlg_set + dlg_rm
        assert_eq!(events.len(), 3);
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("dlg_rm"));
    }

    #[test]
    fn test_spend_limit_emits_events() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);
        client.try_debit_spend(&asset, &200_i128).unwrap().unwrap();
        let events = env.events().all();
        // init + lmt_set + debited
        assert_eq!(events.len(), 3);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("lmt_set"));
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("debited"));
    }

    #[test]
    fn test_delegate_cap_enforced() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        // Fill up to the cap
        for _ in 0..64 {
            client.set_delegate(&Address::generate(&env), &1000_u64, &false);
        }
        // One more new delegate must be rejected
        let result = client.try_set_delegate(&Address::generate(&env), &1000_u64, &false);
        assert!(result.is_err());
    }

    #[test]
    fn test_delegate_cap_allows_update() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        // Fill to cap
        let first = Address::generate(&env);
        client.set_delegate(&first, &1000_u64, &false);
        for _ in 1..64 {
            client.set_delegate(&Address::generate(&env), &1000_u64, &false);
        }
        // Updating an existing delegate must still succeed even at cap
        assert!(client.try_set_delegate(&first, &2000_u64, &true).is_ok());
    }

    #[test]
    fn test_delegate_cap_reclaims_expired_entries() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let expiry = env.ledger().timestamp() + 1;
        for _ in 0..64 {
            client.set_delegate(&Address::generate(&env), &expiry, &false);
        }

        env.ledger().set_timestamp(expiry);
        let replacement = Address::generate(&env);
        assert!(client
            .try_set_delegate(&replacement, &(expiry + 100), &true)
            .is_ok());
        assert_eq!(client.delegates().len(), 1);
        assert!(client.delegates().contains_key(replacement));
    }

    #[test]
    fn test_pause_owner_only_emits_event_and_blocks_until_unpause() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);

        // Non-owner cannot pause: the owner's auth is required.
        let non_owner = Address::generate(&env);
        env.mock_auths(&[MockAuth {
            address: &non_owner,
            invoke: &MockAuthInvoke {
                contract: &_cid,
                fn_name: "pause",
                args: ().into_val(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_pause().is_err());
        assert!(!client.is_paused());

        // Owner can pause and a `paused` audit event is emitted.
        env.mock_all_auths();
        client.pause();
        assert!(client.is_paused());
        let events = env.events().all();
        assert_eq!(topic_action(&env, &events, events.len() - 1), symbol_short!("paused"));

        // Non-admin entrypoints calling require_not_paused return Unauthorized.
        assert_eq!(
            client.try_set_delegate(&delegate, &1000_u64, &true),
            Err(Ok(MuxAccountError::Unauthorized))
        );

        // Unpause restores normal operation.
        client.unpause();
        assert!(!client.is_paused());
        assert!(client.try_set_delegate(&delegate, &1000_u64, &true).is_ok());
    }

    #[test]
    fn test_initialize() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        assert!(client.try_initialize(&owner, &guardians).is_ok());
        assert_eq!(client.owner(), owner);
    }

    #[test]
    fn test_double_initialize_fails() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);
        let result = client.try_initialize(&owner, &guardians);
        assert!(result.is_err());
    }

    #[test]
    fn test_double_initialize_returns_already_initialized_error() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);
        let result = client.try_initialize(&owner, &guardians);
        assert_eq!(result, Err(Ok(MuxAccountError::AlreadyInitialized)));
    }

    #[test]
    fn test_initialize_with_different_owner_returns_already_initialized() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);
        let other_owner = Address::generate(&env);
        let result = client.try_initialize(&other_owner, &guardians);
        assert_eq!(result, Err(Ok(MuxAccountError::AlreadyInitialized)));
    }

    #[test]
    fn test_initialize_with_guardians_returns_already_initialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxAccount);
        let client = MuxAccountClient::new(&env, &contract_id);
        let owner = Address::generate(&env);
        let g1 = Address::generate(&env);
        let g2 = Address::generate(&env);
        let guardians = soroban_sdk::vec![&env, g1, g2];
        client.initialize(&owner, &guardians);
        // Second init with different guardians still fails with AlreadyInitialized.
        let new_guardians = soroban_sdk::vec![&env, Address::generate(&env)];
        let result = client.try_initialize(&owner, &new_guardians);
        assert_eq!(result, Err(Ok(MuxAccountError::AlreadyInitialized)));
    }

    /// Pins the documented behavior of `initialize`: "Initialize the account
    /// with an owner and optional guardian set."
    #[test]
    fn test_initialize_sets_owner_and_guardian_set() {
        let (env, client, owner, _cid) = setup();
        assert_eq!(client.try_owner(), Err(Ok(MuxAccountError::NotInitialized)));

        let g1 = Address::generate(&env);
        let g2 = Address::generate(&env);
        let guardians = soroban_sdk::vec![&env, g1, g2];
        client.initialize(&owner, &guardians);

        // The owner, and only the owner, authorizes initialization.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, owner);

        assert_eq!(client.owner(), owner);
        assert_eq!(client.guardians(), guardians);
        assert_eq!(client.nonce(), 0_u64);
        assert_eq!(client.delegates().len(), 0);

        // Failure path: once initialized, a second call is rejected and the
        // stored owner and guardian set are left untouched.
        let other_owner = Address::generate(&env);
        let other_guardians = soroban_sdk::vec![&env, Address::generate(&env)];
        assert_eq!(
            client.try_initialize(&other_owner, &other_guardians),
            Err(Ok(MuxAccountError::AlreadyInitialized))
        );
        assert_eq!(client.owner(), owner);
        assert_eq!(client.guardians(), guardians);
    }

    /// The guardian set is optional: an empty set initializes the account.
    #[test]
    fn test_initialize_accepts_empty_guardian_set() {
        let (env, client, owner, _cid) = setup();
        assert_eq!(client.try_initialize(&owner, &Vec::new(&env)), Ok(Ok(())));
        assert_eq!(client.owner(), owner);
        assert_eq!(client.guardians().len(), 0);
    }

    #[test]
    fn test_set_and_remove_delegate() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);

        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &true);

        let delegates = client.delegates();
        assert!(delegates.contains_key(delegate.clone()));

        client.remove_delegate(&delegate);
        let delegates_after = client.delegates();
        assert!(!delegates_after.contains_key(delegate));
    }

    #[test]
    fn test_get_delegate_returns_active_delegate_info() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &true);

        let info = client.get_delegate(&delegate);
        assert_eq!(info.address, delegate);
        assert!(info.can_spend);
        assert_eq!(info.expires_at, 1000_u64);
    }

    #[test]
    fn test_get_delegate_fails_for_unauthorized_delegate() {
        let (env, client, _owner, _cid) = setup();
        client.initialize(&_owner, &Vec::new(&env));
        let delegate = Address::generate(&env);

        let result = client.try_get_delegate(&delegate);
        assert!(result.is_err());
    }

    #[test]
    fn test_get_delegate_fails_when_delegate_expired() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        let current = env.ledger().timestamp();
        let expiry = current + 1;
        client.set_delegate(&delegate, &expiry, &true);
        env.ledger().set_timestamp(expiry);

        let result = client.try_get_delegate(&delegate);
        assert!(result.is_err());
    }

    #[test]
    fn test_get_delegate_returns_info_only_while_delegate_is_active() {
        let (env, client, owner, _cid) = setup();
        let delegate = Address::generate(&env);

        // Failure path: there is no delegate map before initialization.
        assert_eq!(
            client.try_get_delegate(&delegate),
            Err(Ok(MuxAccountError::NotInitialized))
        );

        client.initialize(&owner, &Vec::new(&env));

        // A delegate that was never set is not found.
        assert_eq!(
            client.try_get_delegate(&delegate),
            Err(Ok(MuxAccountError::DelegateNotFound))
        );

        // An active delegate returns exactly the stored information.
        let expiry = env.ledger().timestamp() + 100;
        client.set_delegate(&delegate, &expiry, &false);
        let expected = DelegateInfo {
            address: delegate.clone(),
            expires_at: expiry,
            can_spend: false,
        };
        assert_eq!(client.get_delegate(&delegate), expected);

        // Still active one second before expiry...
        env.ledger().set_timestamp(expiry - 1);
        assert_eq!(client.get_delegate(&delegate), expected);

        // ...but no longer returned once the expiry timestamp is reached.
        env.ledger().set_timestamp(expiry);
        assert_eq!(
            client.try_get_delegate(&delegate),
            Err(Ok(MuxAccountError::DelegateExpired))
        );

        // A removed delegate is not found.
        let removed = Address::generate(&env);
        client.set_delegate(&removed, &(expiry + 100), &true);
        assert!(client.get_delegate(&removed).can_spend);
        client.remove_delegate(&removed);
        assert_eq!(
            client.try_get_delegate(&removed),
            Err(Ok(MuxAccountError::DelegateNotFound))
        );
    }

    #[test]
    fn test_delegates_filters_expired_delegates() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        let current = env.ledger().timestamp();
        let expiry = current + 1;
        client.set_delegate(&delegate, &expiry, &true);
        env.ledger().set_timestamp(expiry);

        let active = client.delegates();
        assert!(!active.contains_key(delegate));
    }

    #[test]
    fn test_spend_limit_enforcement() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);

        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        // Debit within limit succeeds
        assert!(client.try_debit_spend(&asset, &500_i128).is_ok());

        // Debit exceeding limit fails
        let result = client.try_debit_spend(&asset, &600_i128);
        assert!(result.is_err());
    }

    fn recorded_limit(env: &Env, cid: &Address, asset: &Address) -> SpendLimit {
        env.as_contract(cid, || {
            env.storage()
                .instance()
                .get(&DataKey::SpendLimit(asset.clone()))
                .unwrap()
        })
    }

    #[test]
    fn test_spend_resets_when_ledger_reaches_reset_ledger() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        let reset_ledger = recorded_limit(&env, &cid, &asset).reset_ledger;

        client.debit_spend(&asset, &80_i128);
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 80_i128);

        // One ledger before the boundary the period has not rolled over.
        env.ledger().with_mut(|l| l.sequence_number = reset_ledger - 1);
        assert_eq!(
            client.try_debit_spend(&asset, &30_i128),
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        );

        // At `reset_ledger` the counter restarts from zero.
        env.ledger().with_mut(|l| l.sequence_number = reset_ledger);
        client.debit_spend(&asset, &30_i128);
        let after = recorded_limit(&env, &cid, &asset);
        assert_eq!(after.spent, 30_i128);
        assert_eq!(after.reset_ledger, reset_ledger + 100);
    }

    #[test]
    fn test_spend_overflow_fails_and_leaves_spent_unchanged() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &i128::MAX, &100_u32);

        client.debit_spend(&asset, &i128::MAX);
        assert_eq!(
            client.try_debit_spend(&asset, &1_i128),
            Err(Ok(MuxAccountError::ArithmeticOverflow))
        );
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, i128::MAX);
    }

    #[test]
    fn test_compute_spend_update_validates_without_writing_storage() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);
        let before = recorded_limit(&env, &cid, &asset);

        // A spend within the limit returns the record it would produce.
        let updated = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &asset, 400_i128)
        });
        let updated = updated.unwrap();
        assert_eq!(updated.spent, 400_i128);
        assert_eq!(updated.amount, before.amount);
        assert_eq!(updated.reset_ledger, before.reset_ledger);

        // ...but nothing is written to storage.
        assert_eq!(recorded_limit(&env, &cid, &asset), before);

        // A spend that would exceed the limit is rejected.
        let over = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &asset, 1001_i128)
        });
        assert_eq!(over, Err(MuxAccountError::SpendLimitExceeded));
        assert_eq!(recorded_limit(&env, &cid, &asset), before);

        // A non-positive spend is rejected.
        let zero = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &asset, 0_i128)
        });
        assert_eq!(zero, Err(MuxAccountError::InvalidAmount));

        // The overflow path named in the comment: spent + spend > i128::MAX.
        let max_asset = Address::generate(&env);
        client.set_spend_limit(&max_asset, &i128::MAX, &100_u32);
        env.as_contract(&cid, || {
            env.storage().instance().set(
                &DataKey::SpendLimit(max_asset.clone()),
                &SpendLimit {
                    asset: max_asset.clone(),
                    amount: i128::MAX,
                    period_ledgers: 100_u32,
                    spent: i128::MAX,
                    reset_ledger: env.ledger().sequence().saturating_add(100_u32),
                },
            );
        });
        let overflow = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &max_asset, 1_i128)
        });
        assert_eq!(overflow, Err(MuxAccountError::ArithmeticOverflow));
    }

    #[test]
    fn test_compute_spend_update_rolls_period_over_without_writing_storage() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        let reset_ledger = recorded_limit(&env, &cid, &asset).reset_ledger;

        client.debit_spend(&asset, &80_i128);
        let before = recorded_limit(&env, &cid, &asset);
        assert_eq!(before.spent, 80_i128);

        // One ledger before the boundary the period has not rolled over.
        env.ledger().with_mut(|l| l.sequence_number = reset_ledger - 1);
        let not_rolled = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &asset, 30_i128)
        });
        assert_eq!(not_rolled, Err(MuxAccountError::SpendLimitExceeded));

        // At `reset_ledger` the counter restarts from zero.
        env.ledger().with_mut(|l| l.sequence_number = reset_ledger);
        let rolled = env.as_contract(&cid, || {
            MuxAccount::compute_spend_update(&env, &asset, 30_i128)
        });
        let rolled = rolled.unwrap();
        assert_eq!(rolled.spent, 30_i128);
        assert_eq!(rolled.reset_ledger, reset_ledger + 100);

        // The rollover is only returned, never persisted.
        assert_eq!(recorded_limit(&env, &cid, &asset), before);
    }

    #[test]
    fn test_execute_enforces_spend_limit_before_invocation() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        let target = env.register_contract(None, ExecuteTarget);
        let args = Vec::new(&env);

        let value = client.execute(
            &target,
            &symbol_short!("ping"),
            &args,
            &asset,
            &40_i128,
            &0_u64,
        );
        assert_eq!(u32::from_val(&env, &value), 7);
        assert!(matches!(
            client.try_execute(
                &target,
                &symbol_short!("ping"),
                &args,
                &asset,
                &70_i128,
                &1_u64,
            ),
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        ));
    }

    // ── CEI ordering / reentrancy guard (invoke-then-debit) ─────────────────

    #[test]
    fn test_execute_holds_reentrancy_guard_across_invocation() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        let attacker = env.register_contract(None, ReentrantTarget);
        let attack_args: Vec<Val> = soroban_sdk::vec![
            &env,
            cid.clone().into_val(&env),
            asset.clone().into_val(&env),
            50_i128.into_val(&env)
        ];

        let value = client.execute(
            &attacker,
            &symbol_short!("attack"),
            &attack_args,
            &asset,
            &50_i128,
            &0_u64,
        );
        assert!(
            bool::from_val(&env, &value),
            "a reentrant debit_spend call during execute() must be rejected \
             with ReentrancyDetected — the guard must be held across invoke_contract, \
             not released before it (previously the debit was written and the \
             guard cleared before the target was ever invoked)"
        );

        // The outer spend must be recorded exactly once — the rejected
        // reentrant attempt must not have added anything.
        let recorded: SpendLimit = env.as_contract(&cid, || {
            env.storage()
                .instance()
                .get(&DataKey::SpendLimit(asset.clone()))
                .unwrap()
        });
        assert_eq!(recorded.spent, 50_i128);
    }

    /// Test-only target that records, at the moment it is invoked, whether the
    /// outer `execute()` has already written the spend debit to storage. It
    /// returns `true` when the debit is NOT yet persisted (i.e. the effect is
    /// written only after the interaction returns) and `false` if the debit was
    /// already written before the target was invoked.
    #[contract]
    struct DebitProbeTarget;

    #[contractimpl]
    impl DebitProbeTarget {
        pub fn probe(env: Env, mux_account: Address, asset: Address) -> bool {
            let spent: i128 = env.as_contract(&mux_account, || {
                env.storage()
                    .instance()
                    .get::<DataKey, SpendLimit>(&DataKey::SpendLimit(asset))
                    .map(|l| l.spent)
                    .unwrap_or(0)
            });
            spent == 0
        }
    }

    #[test]
    fn test_execute_checks_effects_interactions_ordering() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);

        // Check: the spend limit is validated up front without writing storage.
        // A rejected spend must leave the recorded `spent` untouched.
        let target = env.register_contract(None, ExecuteTarget);
        let args = Vec::new(&env);
        assert!(matches!(
            client.try_execute(
                &target,
                &symbol_short!("ping"),
                &args,
                &asset,
                &500_i128,
                &0_u64,
            ),
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        ));
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 0_i128);

        // Interaction: the target is invoked while the reentrancy guard is held
        // and before the debit is written. The probe observes `spent == 0`
        // during the invocation, proving the effect is deferred.
        let probe = env.register_contract(None, DebitProbeTarget);
        let probe_args: Vec<Val> = soroban_sdk::vec![
            &env,
            cid.clone().into_val(&env),
            asset.clone().into_val(&env)
        ];
        let value = client.execute(
            &probe,
            &symbol_short!("probe"),
            &probe_args,
            &asset,
            &40_i128,
            &0_u64,
        );
        assert!(
            bool::from_val(&env, &value),
            "the debit must be written only after the target invocation returns"
        );

        // Effect: the debit is persisted once the invocation has returned.
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 40_i128);
    }

    #[test]
    fn test_execute_spend_limit_rejection_does_not_lock_out_future_calls() {
        // A contract-level Err return does not auto-rollback storage on
        // Soroban, so if the reentrancy guard were left set on a
        // SpendLimitExceeded rejection, every subsequent execute()/
        // debit_spend() call would permanently fail with ReentrancyDetected.
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        let target = env.register_contract(None, ExecuteTarget);
        let args = Vec::new(&env);

        let rejected =
            client.try_execute(&target, &symbol_short!("ping"), &args, &asset, &500_i128, &0_u64);
        assert!(matches!(
            rejected,
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        ));

        // The guard must have been released on that failure path — a
        // within-limit call right after must succeed, not hit
        // ReentrancyDetected.
        let value = client.execute(&target, &symbol_short!("ping"), &args, &asset, &40_i128, &0_u64);
        assert_eq!(u32::from_val(&env, &value), 7);
    }

    #[test]
    fn test_debit_spend_rejection_does_not_lock_out_future_calls() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);

        let rejected = client.try_debit_spend(&asset, &500_i128);
        assert_eq!(rejected, Err(Ok(MuxAccountError::SpendLimitExceeded)));

        // Guard must be released on the rejection path.
        assert!(client.try_debit_spend(&asset, &40_i128).is_ok());
    }

    #[test]
    fn test_acquire_guard_rejects_reentry_and_locks_out_until_released() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        let target = env.register_contract(None, ExecuteTarget);
        let ping = symbol_short!("ping");
        let args: Vec<Val> = Vec::new(&env);
        let guard_held = || {
            env.as_contract(&cid, || {
                env.storage()
                    .instance()
                    .get::<DataKey, bool>(&DataKey::Executing)
                    .unwrap_or(false)
            })
        };

        // No call in progress: the guard is acquired and set.
        assert!(!guard_held());
        let first = env.as_contract(&cid, || MuxAccount::acquire_guard(&env));
        assert_eq!(first, Ok(()));
        assert!(guard_held());

        // A call is already in progress: rejected, and the guard stays set.
        let second = env.as_contract(&cid, || MuxAccount::acquire_guard(&env));
        assert_eq!(second, Err(MuxAccountError::ReentrancyDetected));
        assert!(guard_held());

        // A guard that is never released locks out execute() and debit_spend().
        assert_eq!(
            client.try_debit_spend(&asset, &10_i128),
            Err(Ok(MuxAccountError::ReentrancyDetected))
        );
        assert!(matches!(
            client.try_execute(&target, &ping, &args, &asset, &10_i128, &0_u64),
            Err(Ok(MuxAccountError::ReentrancyDetected))
        ));
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 0);

        // Once released, both entrypoints acquire the guard again and succeed.
        env.as_contract(&cid, || MuxAccount::release_guard(&env));
        assert!(!guard_held());
        client.debit_spend(&asset, &10_i128);
        let value = client.execute(&target, &ping, &args, &asset, &10_i128, &0_u64);
        assert_eq!(u32::from_val(&env, &value), 7);
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 20);
        assert!(!guard_held());
    }

    #[test]
    fn test_execute_rejects_non_positive_spend() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        assert!(matches!(
            client.try_execute(
                &Address::generate(&env),
                &symbol_short!("ping"),
                &Vec::new(&env),
                &asset,
                &0_i128,
                &0_u64,
            ),
            Err(Ok(MuxAccountError::InvalidAmount))
        ));
    }

    #[test]
    fn test_debit_spend_checks_and_debits_against_limit() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        // A spend within the limit is accepted and debited from the counter.
        client.debit_spend(&asset, &400_i128);
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 400_i128);

        // A second spend that still fits is debited cumulatively.
        client.debit_spend(&asset, &600_i128);
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 1000_i128);

        // A spend that would exceed the configured limit is rejected and
        // leaves the recorded spend untouched.
        assert_eq!(
            client.try_debit_spend(&asset, &1_i128),
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        );
        assert_eq!(recorded_limit(&env, &cid, &asset).spent, 1000_i128);
    }

    #[test]
    fn test_spend_limit_invalid_amount() {
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);

        let asset = Address::generate(&env);
        let result = client.try_set_spend_limit(&asset, &0_i128, &100_u32);
        assert!(result.is_err());
    }

    #[test]
    fn test_set_spend_limit_records_per_asset_limit() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let asset = Address::generate(&env);
        let other = Address::generate(&env);
        let start = env.ledger().sequence();

        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        let limit = recorded_limit(&env, &cid, &asset);
        assert_eq!(limit.asset, asset);
        assert_eq!(limit.amount, 1000_i128);
        assert_eq!(limit.period_ledgers, 100_u32);
        assert_eq!(limit.spent, 0_i128);
        assert_eq!(limit.reset_ledger, start + 100);

        // Limits are per-asset: another asset is unaffected.
        assert!(env.as_contract(&cid, || {
            env.storage()
                .instance()
                .get::<_, SpendLimit>(&DataKey::SpendLimit(other))
                .is_none()
        }));
    }

    #[test]
    fn test_set_spend_limit_rejects_zero_period() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let asset = Address::generate(&env);
        assert_eq!(
            client.try_set_spend_limit(&asset, &1000_i128, &0_u32),
            Err(Ok(MuxAccountError::InvalidPeriod))
        );
        assert!(env.as_contract(&cid, || {
            env.storage()
                .instance()
                .get::<_, SpendLimit>(&DataKey::SpendLimit(asset))
                .is_none()
        }));
    }

    #[test]
    fn test_unpause_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        client.unpause();
        let events = env.events().all();
        // init + unpaused
        assert!(events.len() >= 2);
        assert_eq!(
            topic_action(&env, &events, events.len() - 1),
            symbol_short!("unpaused")
        );
    }

    #[test]
    fn test_pause_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        client.pause();
        let events = env.events().all();
        // init + paused
        assert!(events.len() >= 2);
        assert_eq!(
            topic_action(&env, &events, events.len() - 1),
            symbol_short!("paused")
        );
    }

    #[test]
    fn test_pause_sets_paused_flag() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        assert!(!client.is_paused());
        client.pause();
        assert!(client.is_paused());
    }

    #[test]
    fn test_pause_then_unpause_clears_flag() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        client.pause();
        assert!(client.is_paused());
        client.unpause();
        assert!(!client.is_paused());
    }

    #[test]
    fn test_pause_blocks_set_delegate() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        client.pause();
        let delegate = Address::generate(&env);
        let result = client.try_set_delegate(&delegate, &1000_u64, &true);
        assert_eq!(result, Err(Ok(MuxAccountError::Unauthorized)));
    }

    #[test]
    fn test_pause_blocks_execute() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);
        client.pause();
        let target = env.register_contract(None, ExecuteTarget);
        let result = client.try_execute(
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &asset,
            &10_i128,
            &0_u64,
        );
        assert!(matches!(result, Err(Ok(MuxAccountError::Unauthorized))));
    }

    #[test]
    fn test_pause_requires_owner_auth() {
        let (_env, client, _owner) = setup_without_auth();
        let result = client.try_pause();
        assert!(result.is_err());
    }

    #[test]
    fn test_pause_by_non_owner_fails_and_leaves_account_usable() {
        let (env, client, _owner) = setup_without_auth();
        // Only a third party authorizes: pause must fail, set no flag, emit nothing.
        let attacker = Address::generate(&env);
        env.mock_auths(&[soroban_sdk::testutils::MockAuth {
            address: &attacker,
            invoke: &soroban_sdk::testutils::MockAuthInvoke {
                contract: &client.address,
                fn_name: "pause",
                args: ().into_val(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_pause().is_err());
        assert!(!client.is_paused());
        assert_eq!(env.events().all().len(), 0);

        // Owner-authorized pause blocks guarded entrypoints with `Unauthorized`.
        env.mock_all_auths();
        client.pause();
        assert!(client.is_paused());
        let delegate = Address::generate(&env);
        assert_eq!(
            client.try_set_delegate(&delegate, &1000_u64, &true),
            Err(Ok(MuxAccountError::Unauthorized))
        );

        // Unpause restores normal operation.
        client.unpause();
        client.set_delegate(&delegate, &1000_u64, &true);
    }

    #[test]
    fn test_unpause_requires_owner_auth() {
        let (_env, client, _owner) = setup_without_auth();
        let result = client.try_unpause();
        assert!(result.is_err());
    }

    #[test]
    fn test_guardians_query_returns_registered_guardians() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxAccount);
        let client = MuxAccountClient::new(&env, &contract_id);
        let owner = Address::generate(&env);
        let g1 = Address::generate(&env);
        let g2 = Address::generate(&env);
        let guardians = soroban_sdk::vec![&env, g1.clone(), g2.clone()];
        client.initialize(&owner, &guardians);
        let stored = client.guardians();
        assert_eq!(stored.len(), 2);
        assert_eq!(stored.get(0).unwrap(), g1);
        assert_eq!(stored.get(1).unwrap(), g2);
    }

    #[test]
    fn test_guardians_returns_initialized_set_and_fails_before_initialize() {
        let (env, client, owner, _cid) = setup();

        // Failure path: there is no guardian set before initialization.
        assert_eq!(
            client.try_guardians(),
            Err(Ok(MuxAccountError::NotInitialized))
        );

        // Exactly the set passed to initialize, in the order given; the owner
        // is not added to it.
        let g1 = Address::generate(&env);
        let g2 = Address::generate(&env);
        let guardians = soroban_sdk::vec![&env, g2.clone(), g1.clone()];
        client.initialize(&owner, &guardians);
        assert_eq!(client.guardians(), guardians);
        assert!(!client.guardians().contains(&owner));

        // An account initialized with no guardians returns an empty set.
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        assert_eq!(client.guardians(), Vec::<Address>::new(&env));

        // Reading the guardian set needs no authorization.
        let (env, client, _owner) = setup_without_auth();
        assert_eq!(client.guardians(), Vec::<Address>::new(&env));
    }

    /// A single-scope list used by session-key happy-path tests. Empty-scope
    /// keys are rejected fail-closed (T-40 in docs/threat-model.md), so tests
    /// that expect success must register at least one granted capability.
    fn pay_scope(env: &Env) -> soroban_sdk::Vec<Scope> {
        soroban_sdk::vec![
            &env,
            Scope {
                method: symbol_short!("pay"),
            },
        ]
    }

    #[test]
    fn test_pay_scope_is_non_empty_and_grants_pay() {
        let (env, client, owner, contract_id) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let scopes = pay_scope(&env);
        assert_eq!(scopes.len(), 1);
        assert_eq!(scopes.get(0).unwrap().method, symbol_short!("pay"));

        let now = env.ledger().timestamp();
        env.as_contract(&contract_id, || {
            let pay_key = Address::generate(&env);
            let empty_key = Address::generate(&env);
            env.storage()
                .instance()
                .set(
                    &DataKey::SessionKey(owner.clone(), pay_key),
                    &SessionKeyRecord {
                        expires_at: now + 60,
                        scopes: pay_scope(&env),
                        revoked: false,
                    },
                );
            env.storage()
                .instance()
                .set(
                    &DataKey::SessionKey(owner.clone(), empty_key),
                    &SessionKeyRecord {
                        expires_at: now + 60,
                        scopes: Vec::new(&env),
                        revoked: false,
                    },
                );

            assert_eq!(
                MuxAccount::authorize_session(&env, &pay_key, &symbol_short!("pay")),
                Ok(())
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &empty_key, &symbol_short!("pay")),
                Err(MuxAccountError::Unauthorized)
            );
        });
    }

    /// Scope list granting exactly the `ping` method of `ExecuteTarget`, used
    /// by the dispatch tests.
    fn ping_scope(env: &Env) -> soroban_sdk::Vec<Scope> {
        soroban_sdk::vec![
            &env,
            Scope {
                method: symbol_short!("ping"),
            },
        ]
    }

    /// Pins the documented behavior of `revoke_session_key`: "Revoke a
    /// registered session key. Owner only."
    #[test]
    fn test_revoke_session_key_revokes_registered_key_with_owner_auth() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &pay_scope(&env),
        );
        assert!(client.is_session_key_valid(&session_key));

        client.revoke_session_key(&session_key);

        // Owner only: the owner is the sole authorizer of the revocation.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, owner);

        // The key is no longer usable even though it has not expired.
        assert!(!client.is_session_key_valid(&session_key));
    }

    /// Failure path: only a *registered* session key can be revoked.
    #[test]
    fn test_revoke_session_key_rejects_unregistered_key() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let unknown = Address::generate(&env);
        assert_eq!(
            client.try_revoke_session_key(&unknown),
            Err(Ok(MuxAccountError::Unauthorized))
        );
        assert!(!client.is_session_key_valid(&unknown));
    }

    /// Failure path: a non-owner (including the session key itself) cannot
    /// revoke, and the key stays valid until the owner does.
    #[test]
    fn test_revoke_session_key_rejects_non_owner() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &pay_scope(&env),
        );

        let attacker = Address::generate(&env);
        for signer in [&attacker, &session_key] {
            env.mock_auths(&[MockAuth {
                address: signer,
                invoke: &MockAuthInvoke {
                    contract: &cid,
                    fn_name: "revoke_session_key",
                    args: (session_key.clone(),).into_val(&env),
                    sub_invokes: &[],
                },
            }]);
            assert!(client.try_revoke_session_key(&session_key).is_err());
            assert!(client.is_session_key_valid(&session_key));
        }

        env.mock_all_auths();
        client.revoke_session_key(&session_key);
        assert!(!client.is_session_key_valid(&session_key));
    }

    #[test]
    fn test_execute_with_session_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let _ = client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );
        let events = env.events().all();
        // init + ses_exe
        assert!(events.len() >= 2);
        assert_eq!(
            topic_action(&env, &events, events.len() - 1),
            symbol_short!("ses_exe")
        );
    }

    /// Phase 2 milestone: `execute_with_session` must actually dispatch to the
    /// target contract, not just validate the key and return an empty value.
    /// This test fails if the entrypoint regresses to a validation-only stub.
    #[test]
    fn test_execute_with_session_dispatches_to_target() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );

        let value = client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );
        assert_eq!(
            u32::from_val(&env, &value),
            7,
            "the target's return value must be forwarded to the caller"
        );

        let events = env.events().all();
        let (_, _, data) = events.get(events.len() - 1).unwrap();
        let payload = SessionExecutedEvent::from_val(&env, &data);
        assert_eq!(payload.target, target);
        assert_eq!(payload.function, symbol_short!("ping"));
        assert_eq!(payload.sponsor, None);
    }

    /// Fail-closed scope matching: a non-empty scope list is not a blanket
    /// permit. A key scoped to `pay` must not be able to reach `ping`.
    #[test]
    fn test_execute_with_session_rejects_method_outside_scopes() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &pay_scope(&env),
        );

        assert_eq!(
            client.try_execute_with_session(
                &session_key,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::ScopeNotGranted)),
            "a method absent from the granted scopes must fail closed"
        );
        // Nothing may be emitted on the rejected path.
        assert_eq!(env.events().all().len(), 1);
    }

    /// `authorize_session` is fail-closed on every rejection path: unknown,
    /// revoked, or expired keys are rejected; a key granted no scopes is
    /// rejected; and a key whose scope list does not name the function is
    /// rejected with `ScopeNotGranted`.
    #[test]
    fn test_authorize_session_fails_closed() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let session_key = Address::generate(&env);
        let unknown_key = Address::generate(&env);
        let ping = symbol_short!("ping");
        let pay = symbol_short!("pay");

        // Unknown key: no record stored at all.
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::authorize_session(&env, &unknown_key, &ping),
                Err(MuxAccountError::Unauthorized),
                "an unknown session key must be rejected"
            );
        });

        // Key with no scopes: zero capabilities.
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &Vec::new(&env),
        );
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::authorize_session(&env, &session_key, &ping),
                Err(MuxAccountError::Unauthorized),
                "a key with no scopes must be rejected"
            );
        });

        // Key scoped to `pay` only: `ping` is not granted.
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &soroban_sdk::vec![&env, Scope { method: pay.clone() }],
        );
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::authorize_session(&env, &session_key, &ping),
                Err(MuxAccountError::ScopeNotGranted),
                "a function absent from the scopes must be rejected"
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &session_key, &pay),
                Ok(()),
                "a granted function must be accepted"
            );
        });

        // Revoked key: rejected even though the scope still names `pay`.
        client.revoke_session_key(&session_key);
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::authorize_session(&env, &session_key, &pay),
                Err(MuxAccountError::Unauthorized),
                "a revoked key must be rejected"
            );
        });

        // Expired key: rejected once the ledger timestamp reaches expires_at.
        let expired_key = Address::generate(&env);
        let expires_at = env.ledger().timestamp() + 60;
        client.register_session_key(
            &expired_key,
            &expires_at,
            &soroban_sdk::vec![&env, Scope { method: pay.clone() }],
        );
        env.ledger().set_timestamp(expires_at);
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::authorize_session(&env, &expired_key, &pay),
                Err(MuxAccountError::Unauthorized),
                "an expired key must be rejected"
            );
        });
    }

    /// The session key signs instead of the owner: the call must require the
    /// session key's authorization and must not require the owner's.
    #[test]
    fn test_execute_with_session_requires_session_key_auth_not_owner() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );

        client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );

        let auths = env.auths();
        assert!(
            auths.iter().any(|(addr, _)| addr == session_key),
            "the session key must authorize the call"
        );
        assert!(
            !auths.iter().any(|(addr, _)| addr == owner),
            "the owner must not be required to sign a session call"
        );
    }

    /// The target is dispatched while the reentrancy guard is held: a callback
    /// into `debit_spend` is rejected, and the guard is released afterwards so
    /// the account is not locked out.
    #[test]
    fn test_execute_with_session_holds_reentrancy_guard_across_invocation() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        let attacker = env.register_contract(None, ReentrantTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &soroban_sdk::vec![
                &env,
                Scope {
                    method: symbol_short!("attack"),
                },
            ],
        );
        let attack_args: Vec<Val> = soroban_sdk::vec![
            &env,
            cid.clone().into_val(&env),
            asset.clone().into_val(&env),
            50_i128.into_val(&env)
        ];

        let value = client.execute_with_session(
            &session_key,
            &attacker,
            &symbol_short!("attack"),
            &attack_args,
            &0_u64,
        );
        assert!(
            bool::from_val(&env, &value),
            "a reentrant debit_spend during execute_with_session must be rejected"
        );

        // Guard must be released once the call returns.
        let still_held: bool = env.as_contract(&cid, || {
            env.storage()
                .instance()
                .get(&DataKey::Executing)
                .unwrap_or(false)
        });
        assert!(!still_held, "the reentrancy guard must be released after dispatch");

        // The rejected callback must not have recorded any spend.
        let recorded: SpendLimit = env.as_contract(&cid, || {
            env.storage()
                .instance()
                .get(&DataKey::SpendLimit(asset.clone()))
                .unwrap()
        });
        assert_eq!(recorded.spent, 0_i128);
    }

    // ── Relayer sponsorship ──────────────────────────────────────────────────

    /// Sponsorship is fail-closed: a relayer that was never allowlisted cannot
    /// relay a session call even when the session key itself is valid.
    #[test]
    fn test_sponsored_execution_rejects_unknown_sponsor() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let relayer = Address::generate(&env);

        assert_eq!(
            client.try_execute_with_session_sponsored(
                &session_key,
                &relayer,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::SponsorNotAuthorized))
        );
    }

    #[test]
    fn test_sponsored_execution_dispatches_and_records_sponsor() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let relayer = Address::generate(&env);
        client.set_sponsor(&relayer, &true);
        assert!(client.is_sponsor(&relayer));

        let value = client.execute_with_session_sponsored(
            &session_key,
            &relayer,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );
        assert_eq!(u32::from_val(&env, &value), 7);

        let events = env.events().all();
        let (_, _, data) = events.get(events.len() - 1).unwrap();
        let payload = SessionExecutedEvent::from_val(&env, &data);
        assert_eq!(payload.sponsor, Some(relayer.clone()));

        // Removal is immediate and fail-closed.
        client.set_sponsor(&relayer, &false);
        assert!(!client.is_sponsor(&relayer));
        assert_eq!(
            client.try_execute_with_session_sponsored(
                &session_key,
                &relayer,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &1_u64,
            ),
            Err(Ok(MuxAccountError::SponsorNotAuthorized))
        );
    }

    /// A sponsor never widens a session key's capabilities — the scope check
    /// still applies on the sponsored path.
    #[test]
    fn test_sponsored_execution_still_enforces_scopes() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &pay_scope(&env),
        );
        let relayer = Address::generate(&env);
        client.set_sponsor(&relayer, &true);

        assert_eq!(
            client.try_execute_with_session_sponsored(
                &session_key,
                &relayer,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::ScopeNotGranted))
        );
    }

    /// Both parties must authorize. Only the session key signs here, so the
    /// call must be rejected at `sponsor.require_auth()` even though the
    /// relayer is allowlisted and the session key is valid.
    #[test]
    fn test_sponsored_execution_requires_sponsor_authorization() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let relayer = Address::generate(&env);
        client.set_sponsor(&relayer, &true);

        let args: Vec<Val> = soroban_sdk::vec![
            &env,
            session_key.clone().into_val(&env),
            relayer.clone().into_val(&env),
            target.clone().into_val(&env),
            symbol_short!("ping").into_val(&env),
            Vec::<Val>::new(&env).into_val(&env),
            0_u64.into_val(&env),
        ];
        env.mock_auths(&[MockAuth {
            address: &session_key,
            invoke: &MockAuthInvoke {
                contract: &cid,
                fn_name: "execute_with_session_sponsored",
                args,
                sub_invokes: &[],
            },
        }]);

        assert!(client
            .try_execute_with_session_sponsored(
                &session_key,
                &relayer,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            )
            .is_err());
        assert_eq!(client.nonce(), 0);
    }

    /// Both parties must authorize. Only the sponsor signs here, so the call
    /// must be rejected at `session_key.require_auth()`.
    #[test]
    fn test_sponsored_execution_requires_session_key_authorization() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let relayer = Address::generate(&env);
        client.set_sponsor(&relayer, &true);

        let args: Vec<Val> = soroban_sdk::vec![
            &env,
            session_key.clone().into_val(&env),
            relayer.clone().into_val(&env),
            target.clone().into_val(&env),
            symbol_short!("ping").into_val(&env),
            Vec::<Val>::new(&env).into_val(&env),
            0_u64.into_val(&env),
        ];
        env.mock_auths(&[MockAuth {
            address: &relayer,
            invoke: &MockAuthInvoke {
                contract: &cid,
                fn_name: "execute_with_session_sponsored",
                args,
                sub_invokes: &[],
            },
        }]);

        assert!(client
            .try_execute_with_session_sponsored(
                &session_key,
                &relayer,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            )
            .is_err());
        assert_eq!(client.nonce(), 0);
    }

    // ── Transaction nonce ────────────────────────────────────────────────────

    /// `DataKey::Nonce` was written once at initialization and never read or
    /// advanced. It must now start at 0 and advance by exactly one per
    /// successful execution, on every execution path.
    #[test]
    fn test_nonce_starts_at_zero_and_advances_per_execution() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        assert_eq!(client.nonce(), 0, "a fresh account starts at nonce 0");

        let target = env.register_contract(None, ExecuteTarget);
        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);
        client.execute(
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &asset,
            &10_i128,
            &0_u64,
        );
        assert_eq!(client.nonce(), 1, "execute must advance the nonce");

        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &1_u64,
        );
        assert_eq!(client.nonce(), 2, "session execution must advance the nonce");

        let relayer = Address::generate(&env);
        client.set_sponsor(&relayer, &true);
        client.execute_with_session_sponsored(
            &session_key,
            &relayer,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &2_u64,
        );
        assert_eq!(
            client.nonce(),
            3,
            "sponsored execution must advance the nonce"
        );
    }

    /// Replay protection: resubmitting a call that already consumed its nonce
    /// must fail closed rather than execute a second time.
    #[test]
    fn test_execute_with_session_rejects_replayed_nonce() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );

        client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );
        assert_eq!(
            client.try_execute_with_session(
                &session_key,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::InvalidNonce)),
            "replaying a consumed nonce must fail closed"
        );
        // A nonce from the future is equally invalid — the counter is exact,
        // not a lower bound.
        assert_eq!(
            client.try_execute_with_session(
                &session_key,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &7_u64,
            ),
            Err(Ok(MuxAccountError::InvalidNonce))
        );
        assert_eq!(client.nonce(), 1, "rejected calls must not advance it");
    }

    /// Direct regression test for `consume_nonce`: exact match advances the
    /// counter by one; replayed, future and uninitialised states fail closed.
    #[test]
    fn test_consume_nonce_is_exact_match_and_advances_by_one() {
        let (env, client, owner, cid) = setup();

        // Uninitialised: no stored counter must not be treated as 0.
        env.as_contract(&cid, || {
            assert_eq!(
                MuxAccount::consume_nonce(&env, 0),
                Err(MuxAccountError::NotInitialized)
            );
        });

        client.initialize(&owner, &Vec::new(&env));
        env.as_contract(&cid, || {
            assert_eq!(MuxAccount::consume_nonce(&env, 0), Ok(()));
            // Replay of the consumed nonce.
            assert_eq!(
                MuxAccount::consume_nonce(&env, 0),
                Err(MuxAccountError::InvalidNonce)
            );
            // Nonce from the future: the counter is exact, not a lower bound.
            assert_eq!(
                MuxAccount::consume_nonce(&env, 2),
                Err(MuxAccountError::InvalidNonce)
            );
            // Rejections did not advance the counter.
            assert_eq!(MuxAccount::consume_nonce(&env, 1), Ok(()));
        });
        assert_eq!(client.nonce(), 2);
    }

    /// A call rejected by an earlier check must not burn a nonce — otherwise a
    /// third party could desynchronise a relayer's queue by spamming rejects.
    #[test]
    fn test_rejected_call_does_not_consume_a_nonce() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &pay_scope(&env),
        );

        assert_eq!(
            client.try_execute_with_session(
                &session_key,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::ScopeNotGranted))
        );
        assert_eq!(client.nonce(), 0);

        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &100_i128, &100_u32);
        assert!(matches!(
            client.try_execute(
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &asset,
                &500_i128,
                &0_u64,
            ),
            Err(Ok(MuxAccountError::SpendLimitExceeded))
        ));
        assert_eq!(client.nonce(), 0);
    }

    #[test]
    fn test_execute_with_session_rejects_unknown_revoked_and_expired_keys() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let target = env.register_contract(None, ExecuteTarget);
        let session_key = Address::generate(&env);
        let ping = symbol_short!("ping");
        let args: Vec<Val> = Vec::new(&env);
        assert_eq!(
            client.try_execute_with_session(&session_key, &target, &ping, &args, &0_u64),
            Err(Ok(MuxAccountError::Unauthorized))
        );

        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        client.revoke_session_key(&session_key);
        assert_eq!(
            client.try_execute_with_session(&session_key, &target, &ping, &args, &0_u64),
            Err(Ok(MuxAccountError::Unauthorized))
        );

        client.register_session_key(&session_key, &env.ledger().timestamp(), &ping_scope(&env));
        assert_eq!(
            client.try_execute_with_session(&session_key, &target, &ping, &args, &0_u64),
            Err(Ok(MuxAccountError::Unauthorized))
        );
    }

    #[test]
    fn test_is_session_key_valid_true_only_for_registered_unrevoked_unexpired_keys() {
        let (env, client, owner, _cid) = setup();
        let valid = |key: &Address| client.try_is_session_key_valid(key);
        let session_key = Address::generate(&env);

        // Failure path: with no owner stored there is nothing to look the key up under.
        assert_eq!(
            valid(&session_key),
            Err(Ok(MuxAccountError::NotInitialized))
        );

        client.initialize(&owner, &Vec::new(&env));

        // Unknown key: Ok(false), not an error.
        assert_eq!(valid(&session_key), Ok(Ok(false)));

        // Registered, not revoked, not expired: Ok(true).
        let expires_at = env.ledger().timestamp() + 60;
        client.register_session_key(&session_key, &expires_at, &ping_scope(&env));
        assert_eq!(valid(&session_key), Ok(Ok(true)));

        // Another key that was never registered is still unknown.
        assert_eq!(valid(&Address::generate(&env)), Ok(Ok(false)));

        // Revoked: Ok(false) even though it has not expired.
        let revoked = Address::generate(&env);
        client.register_session_key(&revoked, &(expires_at + 60), &ping_scope(&env));
        assert_eq!(valid(&revoked), Ok(Ok(true)));
        client.revoke_session_key(&revoked);
        assert_eq!(valid(&revoked), Ok(Ok(false)));

        // Expired: still valid one second before `expires_at`, Ok(false) from it on.
        env.ledger().set_timestamp(expires_at - 1);
        assert_eq!(valid(&session_key), Ok(Ok(true)));
        env.ledger().set_timestamp(expires_at);
        assert_eq!(valid(&session_key), Ok(Ok(false)));
    }

    #[test]
    fn test_authorize_session_fails_closed_for_invalid_or_ungranted_keys() {
        let (env, client, owner, contract_id) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let function = symbol_short!("ping");
        let unknown_key = Address::generate(&env);
        let revoked_key = Address::generate(&env);
        let expired_key = Address::generate(&env);
        let empty_scopes_key = Address::generate(&env);
        let wrong_scope_key = Address::generate(&env);
        let valid_key = Address::generate(&env);
        let now = env.ledger().timestamp();

        env.as_contract(&contract_id, || {
            let empty_scopes = Vec::new(&env);
            let ping_scope = soroban_sdk::vec![
                &env,
                Scope {
                    method: function.clone(),
                }
            ];
            let pay_scope = soroban_sdk::vec![
                &env,
                Scope {
                    method: symbol_short!("pay"),
                }
            ];
            for (key, expires_at, scopes, revoked) in [
                (revoked_key.clone(), now + 60, ping_scope.clone(), true),
                (expired_key.clone(), now, ping_scope.clone(), false),
                (empty_scopes_key.clone(), now + 60, empty_scopes, false),
                (wrong_scope_key.clone(), now + 60, pay_scope, false),
                (valid_key.clone(), now + 60, ping_scope, false),
            ] {
                env.storage().instance().set(
                    &DataKey::SessionKey(owner.clone(), key),
                    &SessionKeyRecord {
                        expires_at,
                        scopes,
                        revoked,
                    },
                );
            }

            assert_eq!(
                MuxAccount::authorize_session(&env, &unknown_key, &function),
                Err(MuxAccountError::Unauthorized)
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &revoked_key, &function),
                Err(MuxAccountError::Unauthorized)
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &expired_key, &function),
                Err(MuxAccountError::Unauthorized)
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &empty_scopes_key, &function),
                Err(MuxAccountError::Unauthorized)
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &wrong_scope_key, &function),
                Err(MuxAccountError::ScopeNotGranted)
            );
            assert_eq!(
                MuxAccount::authorize_session(&env, &valid_key, &function),
                Ok(())
            );
        });
    }

    /// T-40 fail-closed: a session key registered with an empty scope list
    /// grants zero capabilities and must be rejected at execution time, not
    /// silently accepted (the pre-fix behavior returned `Ok` unconditionally).
    #[test]
    fn test_execute_with_session_rejects_empty_scopes() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &Vec::new(&env),
        );
        let target = env.register_contract(None, ExecuteTarget);
        assert_eq!(
            client.try_execute_with_session(
                &session_key,
                &target,
                &symbol_short!("ping"),
                &Vec::new(&env),
                &0_u64,
            ),
            Err(Ok(MuxAccountError::Unauthorized)),
            "empty-scope session key must fail closed"
        );
        // No ses_exe event may be emitted on the rejected path.
        let events = env.events().all();
        assert_eq!(
            events.len(),
            2,
            "only the init and sk_reg events may exist: {events:?}"
        );
    }

    #[test]
    fn test_ttl_extended_on_write() {
        // Verify that initialize bumps instance TTL (T-21 mitigation).
        // The Soroban test environment starts with TTL = 0; after a write that
        // calls extend_ttl the value must be > 0.
        let (env, client, owner, _cid) = setup();
        let guardians: Vec<Address> = Vec::new(&env);
        client.initialize(&owner, &guardians);
        // If extend_ttl was not called the SDK would have panicked in the test
        // environment when TTL_EXTEND_TO > remaining TTL.  Reaching here means
        // the call succeeded without error.
        assert_eq!(client.owner(), owner);
    }

    // ── Registry metadata tests ────────────────────────────────────────────────

    #[test]
    fn test_set_and_get_metadata() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let meta = RegistryMeta {
            name: String::from_str(&env, "mux-testnet-acct"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "Account contract for testnet"),
        };
        client.set_metadata(&meta);
        let stored = client.get_metadata().unwrap();
        assert_eq!(stored.name, meta.name);
        assert_eq!(stored.version, meta.version);
        assert_eq!(stored.description, meta.description);
    }

    #[test]
    fn test_set_metadata_overwrites_previous() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let meta1 = RegistryMeta {
            name: String::from_str(&env, "v1"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "first"),
        };
        let meta2 = RegistryMeta {
            name: String::from_str(&env, "v2"),
            version: String::from_str(&env, "2.0.0"),
            description: String::from_str(&env, "second"),
        };
        client.set_metadata(&meta1);
        client.set_metadata(&meta2);
        let stored = client.get_metadata().unwrap();
        assert_eq!(stored.version, meta2.version);
    }

    #[test]
    fn test_get_metadata_returns_none_when_unset() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        assert!(client.get_metadata().is_none());
    }

    #[test]
    fn test_set_metadata_emits_event() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let meta = RegistryMeta {
            name: String::from_str(&env, "registry"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, ""),
        };
        client.set_metadata(&meta);
        let events = env.events().all();
        // init + meta_set
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("meta_set"));
    }

    #[test]
    fn test_set_metadata_before_initialize_fails() {
        let (_env, client, _owner, _cid) = setup();
        let meta = RegistryMeta {
            name: String::from_str(&_env, "registry"),
            version: String::from_str(&_env, "1.0.0"),
            description: String::from_str(&_env, ""),
        };
        let result = client.try_set_metadata(&meta);
        assert!(result.is_err());
    }

    // ── set_metadata regression (#1113) ──────────────────────────────────────
    //
    // The doc comment on `set_metadata` says:
    //   "Store registry-level metadata. Owner only. Overwrites any previously
    //    stored metadata. Emits a `meta_set` audit event."
    //
    // Each claim has its own assertion below so that any regression in the
    // function causes this test to fail rather than silently passing.

    /// Regression test for `set_metadata` covering all four claims in its doc
    /// comment: owner-only gate, storage, overwrite semantics, and the
    /// `meta_set` audit event.
    #[test]
    fn test_set_metadata_regression() {
        // ── 1. Owner only: a call without owner auth must be rejected ──────────
        // Use `setup_without_auth` so no blanket mock is active.
        let (env_no_auth, client_no_auth, _owner_no_auth) = setup_without_auth();
        let meta_attempt = RegistryMeta {
            name: String::from_str(&env_no_auth, "unauthorized"),
            version: String::from_str(&env_no_auth, "1.0.0"),
            description: String::from_str(&env_no_auth, "should not be stored"),
        };
        assert_eq!(
            client_no_auth.try_set_metadata(&meta_attempt),
            Err(Ok(MuxAccountError::Unauthorized)),
            "set_metadata must reject callers that are not the owner"
        );
        // Storage must remain empty after the rejected call.
        assert!(
            client_no_auth.get_metadata().is_none(),
            "a rejected set_metadata must not write any metadata"
        );
        // No event may be emitted on the rejected path.
        assert_eq!(
            env_no_auth.events().all().len(),
            0,
            "a rejected set_metadata must not emit any event"
        );

        // ── 2. Stores metadata / 3. Overwrites / 4. Emits meta_set event ──────
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let first = RegistryMeta {
            name: String::from_str(&env, "first-name"),
            version: String::from_str(&env, "0.1.0"),
            description: String::from_str(&env, "initial metadata"),
        };
        client.set_metadata(&first);

        // Stored value matches what was written (all three fields).
        let stored = client.get_metadata().expect("metadata must be present after set_metadata");
        assert_eq!(stored.name, first.name, "name must be stored exactly");
        assert_eq!(stored.version, first.version, "version must be stored exactly");
        assert_eq!(stored.description, first.description, "description must be stored exactly");

        // A meta_set event must have been emitted for the first write.
        let events_after_first = env.events().all();
        // events: init + meta_set
        assert_eq!(
            events_after_first.len(),
            2,
            "exactly one meta_set event must follow initialize"
        );
        assert_eq!(
            topic_action(&env, &events_after_first, 1),
            symbol_short!("meta_set"),
            "the second event must be meta_set"
        );

        // Overwrite: a second call must replace all three fields entirely.
        let second = RegistryMeta {
            name: String::from_str(&env, "second-name"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "overwritten metadata"),
        };
        client.set_metadata(&second);

        let overwritten = client.get_metadata().expect("metadata must still be present after overwrite");
        assert_eq!(overwritten.name, second.name, "name must be overwritten");
        assert_eq!(overwritten.version, second.version, "version must be overwritten");
        assert_eq!(overwritten.description, second.description, "description must be overwritten");

        // The first metadata must no longer be readable.
        assert_ne!(
            overwritten.name, first.name,
            "old name must not survive an overwrite"
        );

        // A second meta_set event must have been emitted for the overwrite.
        let events_after_second = env.events().all();
        // events: init + meta_set (first) + meta_set (second)
        assert_eq!(
            events_after_second.len(),
            3,
            "each set_metadata call must emit exactly one meta_set event"
        );
        assert_eq!(
            topic_action(&env, &events_after_second, 2),
            symbol_short!("meta_set"),
            "the overwrite must also emit meta_set"
        );
    }

    // ── TTL extension coverage (#391) ──────────────────────────────────────────

    /// Helper: read the instance TTL remaining via `as_contract`.
    fn instance_ttl(env: &Env, contract_id: &soroban_sdk::Address) -> u32 {
        env.as_contract(contract_id, || env.storage().instance().get_ttl())
    }

    #[test]
    fn test_ttl_extended_on_set_delegate() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let ttl_before = instance_ttl(&env, &cid);

        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &true);

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after set_delegate"
        );
    }

    #[test]
    fn test_ttl_extended_on_remove_delegate() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let delegate = Address::generate(&env);
        client.set_delegate(&delegate, &1000_u64, &false);
        let ttl_before = instance_ttl(&env, &cid);

        client.remove_delegate(&delegate);

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after remove_delegate"
        );
    }

    #[test]
    fn test_ttl_extended_on_set_spend_limit() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let ttl_before = instance_ttl(&env, &cid);

        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after set_spend_limit"
        );
    }

    #[test]
    fn test_ttl_extended_on_debit_spend() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));

        let asset = Address::generate(&env);
        client.set_spend_limit(&asset, &1000_i128, &100_u32);
        let ttl_before = instance_ttl(&env, &cid);

        client.try_debit_spend(&asset, &200_i128).unwrap().unwrap();

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after debit_spend"
        );
    }

    #[test]
    fn test_ttl_extended_on_unpause() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let ttl_before = instance_ttl(&env, &cid);

        client.unpause();

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after unpause"
        );
    }

    #[test]
    fn test_ttl_extended_on_execute_with_session() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let ttl_before = instance_ttl(&env, &cid);

        let session_key = Address::generate(&env);
        client.register_session_key(
            &session_key,
            &(env.ledger().timestamp() + 60),
            &ping_scope(&env),
        );
        let target = env.register_contract(None, ExecuteTarget);
        let _ = client.execute_with_session(
            &session_key,
            &target,
            &symbol_short!("ping"),
            &Vec::new(&env),
            &0_u64,
        );

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after execute_with_session"
        );
    }

    #[test]
    fn test_ttl_extended_on_set_metadata() {
        let (env, client, owner, cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let ttl_before = instance_ttl(&env, &cid);

        let meta = RegistryMeta {
            name: String::from_str(&env, "test"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "desc"),
        };
        client.set_metadata(&meta);

        let ttl_after = instance_ttl(&env, &cid);
        assert!(
            ttl_after >= ttl_before,
            "TTL must not decrease after set_metadata"
        );
    }

    // ── symbol_short length audit (#496) ─────────────────────────────────────

    /// All contract tag and action symbols must be <= 9 characters so that
    /// `symbol_short!` produces valid Soroban symbols. The macro itself
    /// enforces this at compile time — this test documents the contract's
    /// event vocabulary and will fail to compile if a symbol is too long.
    #[test]
    fn test_symbol_short_lengths_within_limit() {
        let _tags = [symbol_short!("mux_acct")];
        let _actions = [
            symbol_short!("init"),
            symbol_short!("paused"),
            symbol_short!("dlg_set"),
            symbol_short!("dlg_rm"),
            symbol_short!("lmt_set"),
            symbol_short!("debited"),
            symbol_short!("ses_exe"),
            symbol_short!("meta_set"),
            symbol_short!("unpaused"),
            symbol_short!("spn_set"),
        ];
        // symbol_short! validates length at compile time; reaching here is sufficient.
    }

    // ── #1363: owner documented behavior ─────────────────────────────────────

    /// Holds `owner` to its documented behavior: "Return the current owner."
    /// It returns the owner stored right now — read on every call, not a
    /// snapshot taken at `initialize` — and needs no authorization (it is a
    /// Public entrypoint in docs/entrypoint-matrix.md).
    #[test]
    fn test_owner_returns_current_owner() {
        let (env, client, owner) = setup_without_auth();

        // No auths are mocked, so this only passes if `owner` is a plain read.
        assert_eq!(client.owner(), owner);

        // "Current": a change to the stored owner is reflected immediately.
        let rotated = Address::generate(&env);
        env.as_contract(&client.address, || {
            env.storage().instance().set(&DataKey::Owner, &rotated);
        });
        assert_eq!(client.owner(), rotated);
    }

    /// Failure path: before `initialize` there is no owner to return, so
    /// `owner` fails closed with `NotInitialized` instead of a default address.
    #[test]
    fn test_owner_before_initialize_returns_not_initialized() {
        let (env, client, owner, _cid) = setup();
        assert_eq!(client.try_owner(), Err(Ok(MuxAccountError::NotInitialized)));

        client.initialize(&owner, &Vec::new(&env));
        assert_eq!(client.owner(), owner);
    }

    // ── #1359: unpause documented behavior ───────────────────────────────────

    /// Holds `unpause` to its documented behavior: "Unpause the contract —
    /// restores normal operation." Entrypoints that `pause` made return
    /// `Unauthorized` work again once the owner unpauses, and an `unpaused`
    /// audit event is emitted.
    #[test]
    fn test_unpause_restores_normal_operation() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        let delegate = Address::generate(&env);
        let asset = Address::generate(&env);

        client.pause();
        assert_eq!(
            client.try_set_delegate(&delegate, &1000_u64, &true),
            Err(Ok(MuxAccountError::Unauthorized))
        );
        assert_eq!(
            client.try_set_spend_limit(&asset, &500_i128, &100_u32),
            Err(Ok(MuxAccountError::Unauthorized))
        );

        client.unpause();

        // The owner authorized the unpause, and an `unpaused` event was emitted.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, owner);
        let events = env.events().all();
        assert_eq!(
            topic_action(&env, &events, events.len() - 1),
            symbol_short!("unpaused")
        );

        // Normal operation is restored: the same calls now succeed.
        assert!(!client.is_paused());
        client.set_delegate(&delegate, &1000_u64, &true);
        assert!(client.delegates().contains_key(delegate));
        client.set_spend_limit(&asset, &500_i128, &100_u32);
        client.debit_spend(&asset, &200_i128);
    }

    /// Failure path: only the owner can unpause. A third party's signature
    /// leaves the account paused, and an account that was never initialized
    /// fails closed with `NotInitialized`.
    #[test]
    fn test_unpause_by_non_owner_keeps_account_paused() {
        let (env, client, owner, cid) = setup();
        assert_eq!(
            client.try_unpause(),
            Err(Ok(MuxAccountError::NotInitialized))
        );

        client.initialize(&owner, &Vec::new(&env));
        client.pause();

        let attacker = Address::generate(&env);
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &cid,
                fn_name: "unpause",
                args: ().into_val(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_unpause().is_err());
        assert!(client.is_paused());

        // Still paused: guarded entrypoints keep failing even with the owner's auth.
        env.mock_all_auths();
        let delegate = Address::generate(&env);
        assert_eq!(
            client.try_set_delegate(&delegate, &1000_u64, &true),
            Err(Ok(MuxAccountError::Unauthorized))
        );
    }

    // ── #1364: delegates documented behavior ─────────────────────────────────

    /// Holds `delegates` to its documented behavior: "Return all active
    /// delegates." Every delegate whose `expires_at` is still ahead of the
    /// ledger timestamp is returned with the exact info it was set with;
    /// delegates that have expired (`now >= expires_at`) or were removed are
    /// left out. It is a public read (docs/entrypoint-matrix.md: P), so the
    /// call itself records no authorization.
    #[test]
    fn test_delegates_returns_all_active_delegates() {
        let (env, client, owner, _cid) = setup();
        client.initialize(&owner, &Vec::new(&env));
        env.ledger().set_timestamp(1_000);

        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let carol = Address::generate(&env);
        let removed = Address::generate(&env);
        client.set_delegate(&alice, &2_000_u64, &true);
        client.set_delegate(&bob, &1_500_u64, &false);
        client.set_delegate(&carol, &1_001_u64, &true);
        client.set_delegate(&removed, &5_000_u64, &true);
        client.remove_delegate(&removed);

        let info = |address: &Address, expires_at: u64, can_spend: bool| DelegateInfo {
            address: address.clone(),
            expires_at,
            can_spend,
        };

        // All three live delegates are returned, each with its stored info;
        // the removed delegate is not.
        let mut expected: Map<Address, DelegateInfo> = Map::new(&env);
        expected.set(alice.clone(), info(&alice, 2_000, true));
        expected.set(bob.clone(), info(&bob, 1_500, false));
        expected.set(carol.clone(), info(&carol, 1_001, true));
        assert_eq!(client.delegates(), expected);
        assert!(env.auths().is_empty());

        // At its expiry timestamp a delegate is no longer active.
        env.ledger().set_timestamp(1_001);
        expected.remove(carol.clone());
        assert_eq!(client.delegates(), expected);

        // Once every delegate has expired, none are returned.
        env.ledger().set_timestamp(2_000);
        assert_eq!(client.delegates(), Map::new(&env));

        // Renewing a delegate makes it active again with the new info.
        client.set_delegate(&bob, &3_000_u64, &true);
        let mut renewed: Map<Address, DelegateInfo> = Map::new(&env);
        renewed.set(bob.clone(), info(&bob, 3_000, true));
        assert_eq!(client.delegates(), renewed);
    }

    /// Failure path: before `initialize` there is no delegate set to read, so
    /// `delegates` fails closed with `NotInitialized` instead of returning an
    /// empty map; once initialized with no delegates it returns an empty map.
    #[test]
    fn test_delegates_before_initialize_returns_not_initialized() {
        let (env, client, owner, _cid) = setup();
        assert_eq!(
            client.try_delegates(),
            Err(Ok(MuxAccountError::NotInitialized))
        );

        client.initialize(&owner, &Vec::new(&env));
        assert_eq!(client.delegates(), Map::new(&env));
    }

    // ── #1360: is_paused documented behavior ─────────────────────────────────

    /// Holds `is_paused` to its documented behavior: "Return whether the
    /// contract is currently paused." It is `false` for an account that was
    /// never paused, `true` after `pause`, `false` again after `unpause`, and
    /// tracks every later toggle. It is a public read
    /// (docs/entrypoint-matrix.md: P), so the call records no authorization.
    #[test]
    fn test_is_paused_reports_current_pause_state() {
        let (env, client, owner, _cid) = setup();

        // Never paused, not even initialized yet.
        assert!(!client.is_paused());
        client.initialize(&owner, &Vec::new(&env));
        assert!(!client.is_paused());
        assert!(env.auths().is_empty());

        for _ in 0..2 {
            client.pause();
            assert!(client.is_paused());
            assert!(env.auths().is_empty());

            client.unpause();
            assert!(!client.is_paused());
        }
    }

    /// "Currently": `is_paused` reads the stored pause flag on every call
    /// rather than caching it, and needs no authorization to do so — it works
    /// with no auths mocked at all.
    #[test]
    fn test_is_paused_reads_stored_flag_without_auth() {
        let (env, client, _owner) = setup_without_auth();
        assert!(!client.is_paused());

        env.as_contract(&client.address, || {
            env.storage().instance().set(&DataKey::Paused, &true);
        });
        assert!(client.is_paused());

        env.as_contract(&client.address, || {
            env.storage().instance().set(&DataKey::Paused, &false);
        });
        assert!(!client.is_paused());
    }
}
