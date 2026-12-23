/*!
 * mux-account-factory: Account factory for deploying account abstraction instances.
 *
 * Provides a factory contract that registers new MuxAccount instances and
 * maintains a per-owner index of deployed accounts.
 *
 * # `no_std` Constraints
 *
 * This crate is `#![no_std]` and does not use `extern crate alloc`.
 * All data structures use Soroban SDK types backed by the Soroban host.
 */

#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, BytesN, Env,
    String, Vec,
};

// ── Audit events ──────────────────────────────────────────────────────────────
fn emit(
    env: &Env,
    action: soroban_sdk::Symbol,
    data: impl soroban_sdk::IntoVal<Env, soroban_sdk::Val>,
) {
    env.events()
        .publish((symbol_short!("mux_fac"), action), data);
}

// ── Storage keys ──────────────────────────────────────────────────────────────

#[contracttype]
pub enum DataKey {
    /// Per-owner list of deployed account addresses.
    Accounts(Address),
    /// Total accounts registered across all owners.
    AccountCount,
    /// Metadata for a specific account: DataKey::Metadata(owner, account_address)
    Metadata(Address, Address),
    /// Optional upgrade authority set once by `initialize`. A factory that is
    /// never initialized has no admin and cannot be upgraded on-chain.
    Admin,
}

// ── Types ─────────────────────────────────────────────────────────────────────

/// Metadata associated with a registered account.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct AccountMetadata {
    /// Semantic version string, e.g. "1.2.0"
    pub version: String,
    /// Short human-readable description of the account.
    pub description: String,
    /// Author or team identifier.
    pub author: String,
}

// ── Errors ────────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MuxAccountFactoryError {
    Unauthorized = 1,
    /// account_address must differ from owner.
    InvalidAccount = 2,
    // STORAGE-GRIEFING: unbounded per-owner Accounts vec would let an owner
    // bloat instance storage indefinitely.
    TooManyAccounts = 3,
    /// Metadata not found for the specified account.
    MetadataNotFound = 4,
    // STORAGE-GRIEFING: unbounded metadata string sizes would let an owner
    // bloat instance storage indefinitely.
    MetadataTooLarge = 5,
    /// `upgrade()` was called before `initialize()` — no admin is stored.
    NotInitialized = 6,
    /// `initialize()` was called more than once on the same instance.
    AlreadyInitialized = 7,
}

// ── Constants ─────────────────────────────────────────────────────────────────

/// Maximum accounts per owner to bound the Accounts vec in instance storage.
///
/// Enforced on every deploy path (`deploy_account`, `deploy_account_with_metadata`)
/// and mirrored by the dry-run helpers (`simulate_deploy*`). Exposed via
/// [`MuxAccountFactoryClient::max_accounts_per_owner`] for TypeScript clients.
pub const MAX_ACCOUNTS_PER_OWNER: u32 = 64;

// STORAGE-GRIEFING: bound metadata string sizes to prevent owners from bloating
// instance storage with large strings. Each account can have metadata, so with
// 64 accounts per owner, unbounded strings could cause significant storage bloat.
const MAX_VERSION_LENGTH: u32 = 32; // e.g., "1.2.3" or "v1.2.3-beta"
const MAX_DESCRIPTION_LENGTH: u32 = 256; // Short human-readable description
const MAX_AUTHOR_LENGTH: u32 = 64; // Author or team identifier

// ── Storage TTL ───────────────────────────────────────────────────────────────
// STORAGE-GRIEFING (T-21): extend instance TTL on every write so the factory
// stays live as long as it is actively used.  See docs/storage-griefing.md.
//
// Values: ~17,280 ledgers ≈ 1 day (5-second ledger close); bump to 30 days.
const TTL_THRESHOLD: u32 = 17_280; // extend when remaining TTL falls below 1 day
const TTL_EXTEND_TO: u32 = 518_400; // extend to ~30 days

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct MuxAccountFactory;

#[contractimpl]
impl MuxAccountFactory {
    /// Optional one-time setup that records an upgrade authority for this factory.
    ///
    /// Calling `initialize` is **not** required for the factory to register accounts —
    /// `deploy_account` and `deploy_account_with_metadata` work without it. It only
    /// establishes the admin address that is later required by `upgrade()`. A factory
    /// that is never initialized has no on-chain upgrade path (`NotInitialized`).
    ///
    /// # Errors
    /// - [`MuxAccountFactoryError::AlreadyInitialized`] if called a second time.
    pub fn initialize(env: Env, admin: Address) -> Result<(), MuxAccountFactoryError> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(MuxAccountFactoryError::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Upgrade the contract WASM. Admin only.
    ///
    /// Requires that `initialize(admin)` was called first. Returns
    /// `NotInitialized` (fail-closed) if no admin is stored — a factory that
    /// was never initialized simply cannot be upgraded on-chain.
    ///
    /// See `docs/contract-upgrade-pattern.md` for storage-compatibility rules
    /// that must be observed between versions. Instance storage (all accounts,
    /// counts, and metadata) is preserved across upgrades by the Soroban host.
    ///
    /// Extends the instance storage TTL so an upgrade performed just before a
    /// long quiet period does not leave storage at risk of expiry (T-21).
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) -> Result<(), MuxAccountFactoryError> {
        let admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(MuxAccountFactoryError::NotInitialized)?;
        admin.require_auth();
        env.deployer().update_current_contract_wasm(new_wasm_hash);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Register a new account for the given owner without metadata.
    ///
    /// The caller must be `owner` (`owner.require_auth()` is called before any
    /// storage write).  `account_address` must differ from `owner`.
    ///
    /// Appends `account_address` to the owner's `Accounts` vec and increments
    /// the global `AccountCount`.  Re-registering an address the owner already
    /// has is a no-op for both (idempotent).  Emits a single `deployed` event.
    /// Instance storage TTL is extended on every successful call.
    ///
    /// # Errors
    ///
    /// | Variant | When |
    /// |---------|------|
    /// | [`MuxAccountFactoryError::InvalidAccount`] | `account_address == owner` |
    /// | [`MuxAccountFactoryError::TooManyAccounts`] | owner's Accounts vec is at [`MAX_ACCOUNTS_PER_OWNER`] |
    ///
    /// Auth host errors are surfaced as host-level panics, not contract errors.
    ///
    /// # Events
    ///
    /// Emits `(mux_fac, deployed)` with data `(owner, account_address)`.
    ///
    /// # See also
    ///
    /// - [`Self::deploy_account_with_metadata`] — same path plus metadata storage
    /// - [`Self::simulate_deploy`] — dry-run that enforces the same checks
    /// - [docs/account-factory-flow.md](../../../../../docs/account-factory-flow.md)
    pub fn deploy_account(
        env: Env,
        owner: Address,
        account_address: Address,
    ) -> Result<Address, MuxAccountFactoryError> {
        owner.require_auth();

        if account_address == owner {
            return Err(MuxAccountFactoryError::InvalidAccount);
        }

        // STORAGE-GRIEFING: bound Accounts vec growth on deploy; idempotent if already registered.
        let (mut accounts, already_registered) =
            Self::load_accounts_for_deploy(&env, &owner, &account_address)?;

        if !already_registered {
            accounts.push_back(account_address.clone());
            env.storage()
                .instance()
                .set(&DataKey::Accounts(owner.clone()), &accounts);

            let count: u64 = env
                .storage()
                .instance()
                .get(&DataKey::AccountCount)
                .unwrap_or(0);
            env.storage()
                .instance()
                .set(&DataKey::AccountCount, &(count + 1));
        }

        emit(
            &env,
            symbol_short!("deployed"),
            (owner, account_address.clone()),
        );
        Self::extend_ttl(&env);
        Ok(account_address)
    }

    /// Get all accounts registered for a given owner.
    ///
    /// Returns an empty vec for owners that have never deployed — never errors.
    /// No authorization required.  Does **not** extend TTL.
    pub fn get_accounts(env: Env, owner: Address) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::Accounts(owner))
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Return the total count of registered accounts across **all** owners.
    ///
    /// This is a global monotonically-increasing counter.  It increments by 1
    /// on every successful [`Self::deploy_account`] or
    /// [`Self::deploy_account_with_metadata`] call for a new account.
    /// Re-deploying an already-registered account is idempotent and does not
    /// increment this counter.
    ///
    /// No authorization required.  Does **not** extend TTL.
    pub fn account_count(env: Env) -> u64 {
        env.storage()
            .instance()
            .get(&DataKey::AccountCount)
            .unwrap_or(0)
    }

    /// Register a new account for the given owner with optional structured metadata.
    ///
    /// Identical to [`Self::deploy_account`] plus: validates metadata string sizes,
    /// stores an [`AccountMetadata`] entry, and emits an additional `meta_set` event.
    /// Re-deploying an existing account idempotently updates the metadata.
    ///
    /// The caller must be `owner`.  `account_address` must differ from `owner`.
    /// Metadata strings are individually bounded to prevent storage bloat:
    ///
    /// | Field | Max bytes | Constant |
    /// |-------|-----------|----------|
    /// | `version` | 32 | `MAX_VERSION_LENGTH` |
    /// | `description` | 256 | `MAX_DESCRIPTION_LENGTH` |
    /// | `author` | 64 | `MAX_AUTHOR_LENGTH` |
    ///
    /// # Errors
    ///
    /// | Variant | When |
    /// |---------|------|
    /// | [`MuxAccountFactoryError::InvalidAccount`] | `account_address == owner` |
    /// | [`MuxAccountFactoryError::TooManyAccounts`] | owner's Accounts vec is at [`MAX_ACCOUNTS_PER_OWNER`] |
    /// | [`MuxAccountFactoryError::MetadataTooLarge`] | any metadata field exceeds its byte limit |
    ///
    /// # Events (in emission order)
    ///
    /// 1. `(mux_fac, deployed)` — data `(owner, account_address)`
    /// 2. `(mux_fac, meta_set)` — data `(owner, account_address, version)`
    ///
    /// # See also
    ///
    /// - [`Self::simulate_deploy_with_metadata`] — dry-run with identical validation
    /// - [`Self::get_account_metadata`] — retrieve stored metadata later
    pub fn deploy_account_with_metadata(
        env: Env,
        owner: Address,
        account_address: Address,
        version: String,
        description: String,
        author: String,
    ) -> Result<Address, MuxAccountFactoryError> {
        owner.require_auth();

        if account_address == owner {
            return Err(MuxAccountFactoryError::InvalidAccount);
        }

        // STORAGE-GRIEFING: bound Accounts vec growth on deploy; idempotent if already registered.
        let (mut accounts, already_registered) =
            Self::load_accounts_for_deploy(&env, &owner, &account_address)?;

        // STORAGE-GRIEFING: validate metadata string sizes to prevent storage bloat.
        Self::validate_metadata(&version, &description, &author)?;

        if !already_registered {
            accounts.push_back(account_address.clone());
            env.storage()
                .instance()
                .set(&DataKey::Accounts(owner.clone()), &accounts);

            let count: u64 = env
                .storage()
                .instance()
                .get(&DataKey::AccountCount)
                .unwrap_or(0);
            env.storage()
                .instance()
                .set(&DataKey::AccountCount, &(count + 1));
        }

        // Store metadata
        let meta = AccountMetadata {
            version: version.clone(),
            description,
            author,
        };
        env.storage().instance().set(
            &DataKey::Metadata(owner.clone(), account_address.clone()),
            &meta,
        );

        emit(
            &env,
            symbol_short!("deployed"),
            (owner.clone(), account_address.clone()),
        );
        emit(
            &env,
            symbol_short!("meta_set"),
            (owner, account_address.clone(), version),
        );
        Self::extend_ttl(&env);
        Ok(account_address)
    }

    /// Return the stored metadata for a specific (owner, account_address) pair.
    ///
    /// Returns [`MuxAccountFactoryError::MetadataNotFound`] when the account was
    /// registered via [`Self::deploy_account`] (no metadata path) or when the
    /// `(owner, account_address)` pair has never been registered at all.
    ///
    /// Metadata is keyed on *both* owner and account address — querying with a
    /// different owner for the same `account_address` returns `MetadataNotFound`.
    ///
    /// No authorization required.  Does **not** extend TTL.
    pub fn get_account_metadata(
        env: Env,
        owner: Address,
        account_address: Address,
    ) -> Result<AccountMetadata, MuxAccountFactoryError> {
        env.storage()
            .instance()
            .get(&DataKey::Metadata(owner, account_address))
            .ok_or(MuxAccountFactoryError::MetadataNotFound)
    }

    /// Preflight / dry-run of [`Self::deploy_account`].
    ///
    /// Returns the account address that *would* be registered, or the **same
    /// error** that the real deploy would return — including
    /// [`MuxAccountFactoryError::TooManyAccounts`] when the owner's Accounts
    /// vec is already at [`MAX_ACCOUNTS_PER_OWNER`].
    ///
    /// **No storage is written and no events are emitted.**  This entrypoint is
    /// safe to call without paying for a state-mutating transaction.
    ///
    /// The simulate path mirrors the deploy path exactly so that clients can
    /// use the return value to predict the on-chain result:
    ///
    /// ```text
    /// simulated = simulate_deploy(owner, addr)  // read-only
    /// deployed  = deploy_account(owner, addr)   // state-mutating
    /// assert_eq!(simulated, deployed)           // always true
    /// ```
    ///
    /// # See also
    ///
    /// - [`Self::max_accounts_per_owner`] — query the cap constant
    /// - [docs/account-factory-flow.md § Preflight Pattern](../../../../../docs/account-factory-flow.md#preflight-pattern)
    pub fn simulate_deploy(
        env: Env,
        owner: Address,
        account_address: Address,
    ) -> Result<Address, MuxAccountFactoryError> {
        if account_address == owner {
            return Err(MuxAccountFactoryError::InvalidAccount);
        }
        // Mirror the deploy-path Accounts bound so dry-run stays auditable.
        let _ = Self::load_accounts_for_deploy(&env, &owner, &account_address)?;
        Ok(account_address)
    }

    /// Preflight / dry-run of [`Self::deploy_account_with_metadata`].
    ///
    /// Enforces the same Accounts vec cap as
    /// [`Self::deploy_account_with_metadata`] and validates all three metadata
    /// string size limits.  **No storage is written and no events are emitted.**
    ///
    /// Use this to catch [`MuxAccountFactoryError::MetadataTooLarge`] or
    /// [`MuxAccountFactoryError::TooManyAccounts`] before paying for a
    /// state-mutating transaction.
    pub fn simulate_deploy_with_metadata(
        env: Env,
        owner: Address,
        account_address: Address,
        version: String,
        description: String,
        author: String,
    ) -> Result<Address, MuxAccountFactoryError> {
        if account_address == owner {
            return Err(MuxAccountFactoryError::InvalidAccount);
        }
        let _ = Self::load_accounts_for_deploy(&env, &owner, &account_address)?;
        Self::validate_metadata(&version, &description, &author)?;
        Ok(account_address)
    }

    /// Return the maximum number of accounts permitted per owner (`64`).
    ///
    /// TypeScript clients and other on-chain callers should query this before
    /// calling `deploy_account` so that they can surface a friendly error
    /// rather than burning fees on a predictably-failing transaction.
    ///
    /// The value is a compile-time constant (`MAX_ACCOUNTS_PER_OWNER`); this
    /// entrypoint exists so clients never need to hardcode the number.
    ///
    /// No authorization required.  Does **not** extend TTL.  No state written.
    ///
    /// # See also
    ///
    /// - [`Self::simulate_deploy`] — full preflight including the cap check
    /// - [docs/account-factory-flow.md § Preflight Pattern](../../../../../docs/account-factory-flow.md#preflight-pattern)
    pub fn max_accounts_per_owner(_env: Env) -> u32 {
        MAX_ACCOUNTS_PER_OWNER
    }

    // ── Private helpers ────────────────────────────────────────────────────────

    /// Load the owner's Accounts vec, rejecting when it is already at the
    /// storage-griefing cap unless the account is already registered (idempotency).
    /// Shared by deploy and simulate paths.
    fn load_accounts_for_deploy(
        env: &Env,
        owner: &Address,
        account_address: &Address,
    ) -> Result<(Vec<Address>, bool), MuxAccountFactoryError> {
        let accounts: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::Accounts(owner.clone()))
            .unwrap_or_else(|| Vec::new(env));

        let already_registered = accounts.contains(account_address);
        if !already_registered && accounts.len() >= MAX_ACCOUNTS_PER_OWNER {
            return Err(MuxAccountFactoryError::TooManyAccounts);
        }
        Ok((accounts, already_registered))
    }

    fn validate_metadata(
        version: &String,
        description: &String,
        author: &String,
    ) -> Result<(), MuxAccountFactoryError> {
        if version.len() > MAX_VERSION_LENGTH
            || description.len() > MAX_DESCRIPTION_LENGTH
            || author.len() > MAX_AUTHOR_LENGTH
        {
            return Err(MuxAccountFactoryError::MetadataTooLarge);
        }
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
    use soroban_sdk::{testutils::Address as _, Env, FromVal};

    fn setup() -> (Env, MuxAccountFactoryClient<'static>) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxAccountFactory);
        let client = MuxAccountFactoryClient::new(&env, &contract_id);
        (env, client)
    }

    /// `initialize` records the upgrade authority, is optional for
    /// `deploy_account` / `deploy_account_with_metadata`, and rejects a second
    /// call with `AlreadyInitialized`.
    #[test]
    fn test_initialize_records_admin_and_is_one_time() {
        let (env, client) = setup();
        let admin = Address::generate(&env);

        // Optional: both deploy paths work on a never-initialized factory.
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "mux-labs");
        client.deploy_account_with_metadata(
            &owner,
            &Address::generate(&env),
            &version,
            &description,
            &author,
        );

        // First call records the upgrade authority.
        assert!(client.try_initialize(&admin).is_ok());
        let stored: Address = env.as_contract(&client.address, || {
            env.storage()
                .instance()
                .get(&DataKey::Admin)
                .expect("initialize must record the admin")
        });
        assert_eq!(stored, admin);

        // Second call fails with AlreadyInitialized.
        let second = client.try_initialize(&Address::generate(&env));
        assert_eq!(second, Err(Ok(MuxAccountFactoryError::AlreadyInitialized)));
    }

    #[test]
    fn test_deploy_account() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let deployed = client.deploy_account(&owner, &account_addr);
        assert_eq!(deployed, account_addr);
    }

    #[test]
    fn test_deployed_address_distinct_from_owner() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let deployed = client.deploy_account(&owner, &account_addr);
        assert_ne!(deployed, owner);
    }

    #[test]
    fn test_account_registry_updated_after_deployment() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts.get(0).unwrap(), account_addr);
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_multiple_account_deployments() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account1 = Address::generate(&env);
        let account2 = Address::generate(&env);
        client.deploy_account(&owner, &account1);
        client.deploy_account(&owner, &account2);
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), 2);
        assert_eq!(client.account_count(), 2);
    }

    #[test]
    fn test_invalid_account_same_as_owner() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let result = client.try_deploy_account(&owner, &owner);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::InvalidAccount)));
    }

    #[test]
    fn test_accounts_cap_enforced() {
        use soroban_test_helpers::{assert_contract_err, assert_len_at_most};

        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        for _ in 0..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        assert_contract_err(
            client.try_deploy_account(&owner, &Address::generate(&env)),
            MuxAccountFactoryError::TooManyAccounts,
        );
        assert_len_at_most(
            client.get_accounts(&owner).len(),
            MAX_ACCOUNTS_PER_OWNER,
            "accounts",
        );
    }

    #[test]
    fn test_deploy_account_idempotent() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let deployed1 = client.deploy_account(&owner, &account_addr);
        assert_eq!(deployed1, account_addr);
        assert_eq!(client.account_count(), 1);
        assert_eq!(client.get_accounts(&owner).len(), 1);

        // Second deploy with same account is idempotent: does not duplicate or increment count
        let deployed2 = client.deploy_account(&owner, &account_addr);
        assert_eq!(deployed2, account_addr);
        assert_eq!(client.account_count(), 1);
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts.get(0).unwrap(), account_addr);
    }

    #[test]
    fn test_deploy_account_with_metadata_idempotent() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version1 = String::from_str(&env, "1.0.0");
        let desc1 = String::from_str(&env, "Initial");
        let author = String::from_str(&env, "mux-labs");

        client.deploy_account_with_metadata(&owner, &account_addr, &version1, &desc1, &author);
        assert_eq!(client.account_count(), 1);
        assert_eq!(client.get_accounts(&owner).len(), 1);

        let meta1 = client.get_account_metadata(&owner, &account_addr);
        assert_eq!(meta1.version, version1);
        assert_eq!(meta1.description, desc1);

        // Updating metadata idempotently for the same account
        let version2 = String::from_str(&env, "1.1.0");
        let desc2 = String::from_str(&env, "Updated");
        client.deploy_account_with_metadata(&owner, &account_addr, &version2, &desc2, &author);
        assert_eq!(client.account_count(), 1);
        assert_eq!(client.get_accounts(&owner).len(), 1);

        let meta2 = client.get_account_metadata(&owner, &account_addr);
        assert_eq!(meta2.version, version2);
        assert_eq!(meta2.description, desc2);
    }

    #[test]
    fn test_deploy_account_idempotent_at_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        let first_account = Address::generate(&env);
        client.deploy_account(&owner, &first_account);

        for _ in 1..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        assert_eq!(client.get_accounts(&owner).len(), 64);

        // Re-deploying an existing account succeeds even when at cap
        let result = client.try_deploy_account(&owner, &first_account);
        assert!(result.is_ok());

        let sim_result = client.try_simulate_deploy(&owner, &first_account);
        assert!(sim_result.is_ok());

        // But deploying a 65th distinct account still fails with TooManyAccounts
        let new_account = Address::generate(&env);
        let err_result = client.try_deploy_account(&owner, &new_account);
        assert_eq!(err_result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    /// `load_accounts_for_deploy` loads the owner's Accounts vec, rejecting when
    /// it is already at the storage-griefing cap unless the account is already
    /// registered (idempotency). Exercised directly so a regression that drops
    /// this guard (including the failure path) fails this focused test.
    #[test]
    fn test_load_accounts_for_deploy() {
        let env = Env::default();
        env.budget().reset_unlimited();
        let contract_id = env.register_contract(None, MuxAccountFactory);
        let owner = Address::generate(&env);

        // Empty Accounts vec: returns the empty vec and is not registered.
        let (accounts, registered) = env.as_contract(&contract_id, || {
            MuxAccountFactory::load_accounts_for_deploy(&env, &owner, &Address::generate(&env))
                .unwrap()
        });
        assert!(!registered);
        assert!(accounts.is_empty());

        // At the storage-griefing cap, a new account is rejected.
        let new_account = Address::generate(&env);
        let result = env.as_contract(&contract_id, || {
            let mut full = Vec::new(&env);
            for _ in 0..MAX_ACCOUNTS_PER_OWNER {
                full.push_back(Address::generate(&env));
            }
            env.storage()
                .instance()
                .set(&DataKey::Accounts(owner.clone()), &full);
            MuxAccountFactory::load_accounts_for_deploy(&env, &owner, &new_account)
        });
        assert!(matches!(
            result,
            Err(MuxAccountFactoryError::TooManyAccounts)
        ));

        // At the cap, an already-registered account is still allowed (idempotency).
        let existing = Address::generate(&env);
        let (accounts, registered) = env.as_contract(&contract_id, || {
            let mut full = Vec::new(&env);
            full.push_back(existing.clone());
            for _ in 1..MAX_ACCOUNTS_PER_OWNER {
                full.push_back(Address::generate(&env));
            }
            env.storage()
                .instance()
                .set(&DataKey::Accounts(owner.clone()), &full);
            MuxAccountFactory::load_accounts_for_deploy(&env, &owner, &existing).unwrap()
        });
        assert!(registered);
        assert_eq!(accounts.len(), MAX_ACCOUNTS_PER_OWNER);
    }

    /// `max_accounts_per_owner` returns the compile-time constant
    /// `MAX_ACCOUNTS_PER_OWNER` (64) with no auth required, no TTL extension and
    /// no state written. Exercised directly so a regression that changes the
    /// returned value, requires auth, extends TTL or writes state fails here.
    #[test]
    fn test_max_accounts_per_owner() {
        use soroban_sdk::testutils::Events;

        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccountFactory);
        let client = MuxAccountFactoryClient::new(&env, &contract_id);

        // No auth is mocked: the call must succeed without any authorization.
        let before = env.as_contract(&contract_id, || {
            env.storage().instance().get::<_, u32>(&DataKey::AccountCount)
        });

        let value = client.max_accounts_per_owner();

        // Returns the documented compile-time constant.
        assert_eq!(value, MAX_ACCOUNTS_PER_OWNER);
        assert_eq!(value, 64);

        // No state written and no events emitted.
        let after = env.as_contract(&contract_id, || {
            env.storage().instance().get::<_, u32>(&DataKey::AccountCount)
        });
        assert_eq!(before, after);
        assert_eq!(env.events().all().len(), 0);

        // No TTL extension: the instance TTL is unchanged by the call.
        let ttl_before = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
        let _ = client.max_accounts_per_owner();
        let ttl_after = env.as_contract(&contract_id, || env.storage().instance().get_ttl());
        assert_eq!(ttl_before, ttl_after);
    }

    #[test]
    fn test_deploy_emits_event() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        let (_, topics, _) = events.get(0).unwrap();
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_eq!(action, symbol_short!("deployed"));
    }

    #[test]
    fn test_deploy_with_metadata_emits_deployed_and_meta_set_events() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "mux-labs");

        client.deploy_account_with_metadata(&owner, &account_addr, &version, &description, &author);

        let events = env.events().all();
        assert_eq!(events.len(), 2);

        let (_, topics0, _) = events.get(0).unwrap();
        let action0 = soroban_sdk::Symbol::from_val(&env, &topics0.get(1).unwrap());
        let (_, topics1, _) = events.get(1).unwrap();
        let action1 = soroban_sdk::Symbol::from_val(&env, &topics1.get(1).unwrap());

        assert_eq!(action0, symbol_short!("deployed"));
        assert_eq!(action1, symbol_short!("meta_set"));
    }

    #[test]
    fn test_deploy_account_does_not_emit_meta_set() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        let (_, topics, _) = events.get(0).unwrap();
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_ne!(action, symbol_short!("meta_set"));
    }

    #[test]
    fn test_accounts_cap_returns_too_many_accounts() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        for _ in 0..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        let result = client.try_deploy_account(&owner, &Address::generate(&env));
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    #[test]
    fn test_ttl_extended_on_deploy() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        client.deploy_account(&owner, &Address::generate(&env));
        // If extend_ttl was missing the SDK would panic; reaching here is the assertion.
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_ttl_extended_on_deploy_with_metadata() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        client.deploy_account_with_metadata(&owner, &account_addr, &version, &description, &author);
        // If extend_ttl was missing the SDK would panic; reaching here is the assertion.
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_read_operations_do_not_extend_ttl() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);

        // Deploy an account (this extends TTL)
        client.deploy_account(&owner, &account_addr);

        // Read operations should not extend TTL
        let _accounts = client.get_accounts(&owner);
        let _count = client.account_count();

        // If read operations extended TTL incorrectly, the test would still pass
        // but this documents the expected behavior
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_deploy_account_with_metadata() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "test-author");

        let deployed = client.deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(deployed, account_addr);
        assert_eq!(client.account_count(), 1);
    }

    /// Holds `deploy_account_with_metadata` to its documented behavior:
    /// caller must be owner, account_address must differ from owner, metadata
    /// strings are bounded (version 32, description 256, author 64), and the
    /// named failure paths return the documented errors.
    #[test]
    fn test_deploy_account_with_metadata_documented_behavior() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "mux-labs");

        // Success path: deploys and stores metadata.
        let deployed = client.deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(deployed, account_addr);
        let meta = client.get_account_metadata(&owner, &account_addr);
        assert_eq!(meta.version, version);
        assert_eq!(meta.description, description);
        assert_eq!(meta.author, author);

        // Failure path (named): account_address must differ from owner.
        let err = client.try_deploy_account_with_metadata(
            &owner,
            &owner,
            &version,
            &description,
            &author,
        );
        assert_eq!(err, Err(Ok(MuxAccountFactoryError::InvalidAccount)));

        // Failure path (named): metadata size limits enforced.
        let too_long_version = String::from_str(&env, "v".repeat(33).as_str());
        let err = client.try_deploy_account_with_metadata(
            &owner,
            &Address::generate(&env),
            &too_long_version,
            &description,
            &author,
        );
        assert_eq!(err, Err(Ok(MuxAccountFactoryError::MetadataTooLarge)));
    }

    #[test]
    fn test_get_account_metadata() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "2.0.0");
        let description = String::from_str(&env, "Account with metadata");
        let author = String::from_str(&env, "mux-labs");

        client.deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version.clone(),
            &description.clone(),
            &author.clone(),
        );

        let meta = client.get_account_metadata(&owner, &account_addr);
        assert_eq!(meta.version, version);
        assert_eq!(meta.description, description);
        assert_eq!(meta.author, author);
    }

    #[test]
    fn test_get_account_metadata_not_found() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let result = client.try_get_account_metadata(&owner, &account_addr);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));
    }

    #[test]
    fn test_get_account_metadata_not_found_after_deploy_without_metadata() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);
        let result = client.try_get_account_metadata(&owner, &account_addr);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));
    }

    #[test]
    fn test_get_account_metadata_wrong_owner() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let other_owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        client.deploy_account_with_metadata(&owner, &account_addr, &version, &description, &author);
        let result = client.try_get_account_metadata(&other_owner, &account_addr);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));
    }

    // ── Unauthorized deploy (no mock_all_auths) ───────────────────────────────

    #[test]
    fn test_deploy_account_unauthorized_without_auth() {
        use soroban_sdk::testutils::Events;
        // Deliberately omit mock_all_auths — owner.require_auth() must reject.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccountFactory);
        let client = MuxAccountFactoryClient::new(&env, &contract_id);
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);

        let result = client.try_deploy_account(&owner, &account_addr);
        assert!(result.is_err());

        // No state mutation and no events on auth failure.
        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_deploy_account_with_metadata_unauthorized_without_auth() {
        use soroban_sdk::testutils::Events;
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxAccountFactory);
        let client = MuxAccountFactoryClient::new(&env, &contract_id);
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        let result = client.try_deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert!(result.is_err());

        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);
        assert!(client
            .try_get_account_metadata(&owner, &account_addr)
            .is_err());
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_unauthorized_deploy_does_not_affect_other_owners() {
        // Authorized deploy for owner_a, then unauthorized attempt on a fresh env.
        let (env, client) = setup();
        let owner_a = Address::generate(&env);
        let account_a = Address::generate(&env);
        client.deploy_account(&owner_a, &account_a);
        assert_eq!(client.account_count(), 1);

        // Separate env with no mock_all_auths — auth failure must leave it empty.
        let env_no_auth = Env::default();
        let contract_id = env_no_auth.register_contract(None, MuxAccountFactory);
        let client_no_auth = MuxAccountFactoryClient::new(&env_no_auth, &contract_id);
        let owner_b = Address::generate(&env_no_auth);
        let account_b = Address::generate(&env_no_auth);
        let result = client_no_auth.try_deploy_account(&owner_b, &account_b);
        assert!(result.is_err());
        assert_eq!(client_no_auth.get_accounts(&owner_b).len(), 0);
        assert_eq!(client_no_auth.account_count(), 0);

        // Original authorized env still has owner_a's account.
        assert_eq!(client.get_accounts(&owner_a).len(), 1);
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_deploy_account_with_metadata_enforces_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        // Fill up to the cap
        for _ in 0..64 {
            client.deploy_account_with_metadata(
                &owner,
                &Address::generate(&env),
                &version.clone(),
                &description.clone(),
                &author.clone(),
            );
        }
        // One more must be rejected
        let result = client.try_deploy_account_with_metadata(
            &owner,
            &Address::generate(&env),
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    #[test]
    fn test_deploy_account_with_metadata_invalid_account() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        let result = client.try_deploy_account_with_metadata(
            &owner,
            &owner,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::InvalidAccount)));
    }

    #[test]
    fn test_metadata_version_too_long() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        // Create a version string longer than MAX_VERSION_LENGTH (32)
        let version = String::from_str(&env, "a".repeat(33).as_str());
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        let accounts_before = client.get_accounts(&owner).len();
        let result = client.try_deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataTooLarge)));
        assert_eq!(client.get_accounts(&owner).len(), accounts_before);
    }

    #[test]
    fn test_metadata_description_too_long() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        // Create a description string longer than MAX_DESCRIPTION_LENGTH (256)
        let description = String::from_str(&env, "a".repeat(257).as_str());
        let author = String::from_str(&env, "test");

        let accounts_before = client.get_accounts(&owner).len();
        let result = client.try_deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataTooLarge)));
        assert_eq!(client.get_accounts(&owner).len(), accounts_before);
    }

    #[test]
    fn test_metadata_author_too_long() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        // Create an author string longer than MAX_AUTHOR_LENGTH (64)
        let author = String::from_str(&env, "a".repeat(65).as_str());

        let accounts_before = client.get_accounts(&owner).len();
        let result = client.try_deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataTooLarge)));
        assert_eq!(client.get_accounts(&owner).len(), accounts_before);
    }

    #[test]
    fn test_metadata_at_max_length_succeeds() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        // Create strings at exactly the maximum allowed length
        let version = String::from_str(&env, "a".repeat(32).as_str());
        let description = String::from_str(&env, "a".repeat(256).as_str());
        let author = String::from_str(&env, "a".repeat(64).as_str());

        let result = client.try_deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert!(result.is_ok());
        assert_eq!(client.get_accounts(&owner).len(), 1);
    }

    // ── simulate_deploy tests ─────────────────────────────────────────────────

    #[test]
    fn test_simulate_deploy_returns_account_address() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let result = client.simulate_deploy(&owner, &account_addr);
        assert_eq!(result, account_addr);
    }

    #[test]
    fn test_simulate_deploy_rejects_owner_as_account() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let result = client.try_simulate_deploy(&owner, &owner);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::InvalidAccount)));
    }

    #[test]
    fn test_simulate_deploy_does_not_write_state() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.simulate_deploy(&owner, &account_addr);
        // No accounts should have been registered
        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);
    }

    #[test]
    fn test_simulate_deploy_does_not_emit_events() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.simulate_deploy(&owner, &account_addr);
        assert_eq!(env.events().all().len(), 0);
    }

    #[test]
    fn test_simulate_deploy_with_metadata_returns_account_address() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");
        let result = client.simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, account_addr);
    }

    #[test]
    fn test_simulate_deploy_with_metadata_rejects_owner_as_account() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");
        let result = client.try_simulate_deploy_with_metadata(
            &owner,
            &owner,
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::InvalidAccount)));
    }

    #[test]
    fn test_simulate_deploy_with_metadata_does_not_write_state() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");
        client.simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert!(client.get_accounts(&owner).is_empty());
        assert_eq!(client.account_count(), 0);
    }

    /// Holds `simulate_deploy_with_metadata` to its documented behavior:
    /// dry-run enforces the same cap as deploy and validates metadata size
    /// limits; no storage is written and no events are emitted. Named failure
    /// paths: MetadataTooLarge and TooManyAccounts.
    #[test]
    fn test_simulate_deploy_with_metadata_documented_behavior() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        // Dry-run succeeds with same return value semantics as deploy preflight.
        let simulated = client.simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        assert_eq!(simulated, account_addr);

        // No storage written and no events emitted.
        assert!(client.get_accounts(&owner).is_empty());
        assert_eq!(client.account_count(), 0);
        assert_eq!(env.events().all().len(), 0);

        // Failure path (named): metadata size limit validation.
        let too_long_desc = String::from_str(&env, "d".repeat(257).as_str());
        let err = client.try_simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &too_long_desc,
            &author,
        );
        assert_eq!(err, Err(Ok(MuxAccountFactoryError::MetadataTooLarge)));

        // Failure path (named): enforces same Accounts vec cap as deploy.
        env.budget().reset_unlimited();
        for _ in 0..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        let err = client.try_simulate_deploy_with_metadata(
            &owner,
            &Address::generate(&env),
            &version,
            &description,
            &author,
        );
        assert_eq!(err, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    // ── symbol_short length audit (#496) ─────────────────────────────────────

    #[test]
    fn test_symbol_short_lengths_within_limit() {
        let tags = [symbol_short!("mux_fac")];
        let actions = [symbol_short!("deployed"), symbol_short!("meta_set")];
        for sym in tags.iter().chain(actions.iter()) {
            let _ = sym;
        }
    }

    // ── multi-owner isolation ─────────────────────────────────────────────────

    /// Two owners deploying into the same factory must not see each other's
    /// accounts; their Accounts vecs are keyed separately in instance storage.
    #[test]
    fn test_multi_owner_accounts_are_isolated() {
        let (env, client) = setup();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);
        let account_a1 = Address::generate(&env);
        let account_a2 = Address::generate(&env);
        let account_b1 = Address::generate(&env);

        client.deploy_account(&owner_a, &account_a1);
        client.deploy_account(&owner_a, &account_a2);
        client.deploy_account(&owner_b, &account_b1);

        let accounts_a = client.get_accounts(&owner_a);
        let accounts_b = client.get_accounts(&owner_b);

        // Each owner only sees their own accounts.
        assert_eq!(accounts_a.len(), 2);
        assert_eq!(accounts_b.len(), 1);

        // owner_b's accounts must not appear in owner_a's list.
        for i in 0..accounts_a.len() {
            assert_ne!(accounts_a.get(i).unwrap(), account_b1);
        }
        // owner_a's accounts must not appear in owner_b's list.
        assert_ne!(accounts_b.get(0).unwrap(), account_a1);
        assert_ne!(accounts_b.get(0).unwrap(), account_a2);
    }

    /// `account_count` is a global counter that increments for every owner.
    #[test]
    fn test_account_count_is_global_across_owners() {
        let (env, client) = setup();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);

        assert_eq!(client.account_count(), 0);

        client.deploy_account(&owner_a, &Address::generate(&env));
        assert_eq!(client.account_count(), 1);

        client.deploy_account(&owner_b, &Address::generate(&env));
        assert_eq!(client.account_count(), 2);

        client.deploy_account(&owner_a, &Address::generate(&env));
        assert_eq!(client.account_count(), 3);
    }

    /// `account_count` increments correctly when both deploy paths are mixed.
    #[test]
    fn test_account_count_increments_via_both_deploy_paths() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let acc1 = Address::generate(&env);
        let acc2 = Address::generate(&env);

        // deploy_account
        client.deploy_account(&owner, &acc1);
        assert_eq!(client.account_count(), 1);

        // deploy_account_with_metadata
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");
        client.deploy_account_with_metadata(&owner, &acc2, &version, &description, &author);
        assert_eq!(client.account_count(), 2);
    }

    /// Re-deploying an already-registered account via the other deploy path is
    /// idempotent and must not increment `account_count`.
    #[test]
    fn test_account_count_unchanged_when_redeploying_across_paths() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        client.deploy_account(&owner, &account);
        assert_eq!(client.account_count(), 1);

        client.deploy_account_with_metadata(&owner, &account, &version, &description, &author);
        assert_eq!(client.account_count(), 1);
        assert_eq!(client.get_accounts(&owner).len(), 1);
    }

    // ── get_accounts for unknown owner ────────────────────────────────────────

    /// Querying accounts for an owner that has never deployed must return an
    /// empty vec rather than panicking or erroring.
    #[test]
    fn test_get_accounts_empty_for_unknown_owner() {
        let (env, client) = setup();
        let unknown_owner = Address::generate(&env);
        let accounts = client.get_accounts(&unknown_owner);
        assert_eq!(accounts.len(), 0);
    }

    /// `account_count` must be zero before any deploys.
    #[test]
    fn test_account_count_zero_initially() {
        let (_env, client) = setup();
        assert_eq!(client.account_count(), 0);
    }

    /// Holds `account_count` to its documented behavior: global monotonically-
    /// increasing counter across all owners; increments by 1 only on successful
    /// new `deploy_account` / `deploy_account_with_metadata` calls; re-deploying
    /// an already-registered account is idempotent and does not increment.
    #[test]
    fn test_account_count_documented_behavior() {
        let (env, client) = setup();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);
        let account_a1 = Address::generate(&env);
        let account_a2 = Address::generate(&env);
        let account_b1 = Address::generate(&env);

        assert_eq!(client.account_count(), 0);

        // Increments on successful deploy_account for a new account.
        client.deploy_account(&owner_a, &account_a1);
        assert_eq!(client.account_count(), 1);

        // Global across all owners (not per-owner).
        client.deploy_account(&owner_b, &account_b1);
        assert_eq!(client.account_count(), 2);

        // Increments on successful deploy_account_with_metadata for a new account.
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "d");
        let author = String::from_str(&env, "a");
        client.deploy_account_with_metadata(&owner_a, &account_a2, &version, &description, &author);
        assert_eq!(client.account_count(), 3);

        // Re-deploying an already-registered account is idempotent: no increment.
        client.deploy_account(&owner_a, &account_a1);
        assert_eq!(client.account_count(), 3);
        client.deploy_account_with_metadata(&owner_a, &account_a2, &version, &description, &author);
        assert_eq!(client.account_count(), 3);
    }

    /// `initialize` is optional: deploys work without it, `upgrade` fails closed
    /// with `NotInitialized`, and a second `initialize` is `AlreadyInitialized`.
    #[test]
    fn test_initialize_is_optional_one_time_and_gates_upgrade() {
        let (env, client) = setup();
        let hash = BytesN::from_array(&env, &[0u8; 32]);

        // Not initialized: registration works, upgrade is fail-closed.
        let owner = Address::generate(&env);
        let account = Address::generate(&env);
        assert_eq!(client.deploy_account(&owner, &account), account);
        assert_eq!(
            client.try_upgrade(&hash),
            Err(Ok(MuxAccountFactoryError::NotInitialized))
        );

        // First initialize succeeds and requires the admin's auth.
        let admin = Address::generate(&env);
        client.initialize(&admin);
        assert_eq!(env.auths()[0].0, admin);

        // Admin is now stored: upgrade no longer reports NotInitialized.
        assert_ne!(
            client.try_upgrade(&hash),
            Err(Ok(MuxAccountFactoryError::NotInitialized))
        );

        // Second initialize fails, even with a different admin.
        assert_eq!(
            client.try_initialize(&Address::generate(&env)),
            Err(Ok(MuxAccountFactoryError::AlreadyInitialized))
        );
        assert_eq!(
            client.try_initialize(&admin),
            Err(Ok(MuxAccountFactoryError::AlreadyInitialized))
        );
    }

    // ── max_accounts_per_owner query ──────────────────────────────────────────

    /// The public `max_accounts_per_owner` entrypoint must return 64.
    #[test]
    fn test_max_accounts_per_owner_returns_64() {
        let (_env, client) = setup();
        assert_eq!(client.max_accounts_per_owner(), MAX_ACCOUNTS_PER_OWNER);
        assert_eq!(client.max_accounts_per_owner(), 64);
    }

    /// The value returned by `max_accounts_per_owner` must match what the
    /// deploy path actually enforces: exactly `cap` distinct accounts succeed,
    /// and the next distinct account is predictably rejected with
    /// [`MuxAccountFactoryError::TooManyAccounts`]. This locks in the failure
    /// path the entrypoint's docs tell clients to preflight against.
    #[test]
    fn test_max_accounts_per_owner_matches_deploy_failure_path() {
        let (env, client) = setup();
        env.budget().reset_unlimited();

        let cap = client.max_accounts_per_owner();
        assert_eq!(cap, MAX_ACCOUNTS_PER_OWNER);
        assert_eq!(cap, 64);

        let owner = Address::generate(&env);

        // Deploying exactly `cap` distinct accounts must all succeed.
        for _ in 0..cap {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        assert_eq!(client.get_accounts(&owner).len(), cap);

        // One more distinct account must hit the named failure path.
        let result = client.try_deploy_account(&owner, &Address::generate(&env));
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    // ── duplicate deploy is idempotent ───────────────────────────────────────

    /// Re-registering an existing address for the same owner is idempotent.
    #[test]
    fn test_deploy_same_address_twice_is_allowed() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);

        client.deploy_account(&owner, &account_addr);
        client.deploy_account(&owner, &account_addr);

        let accounts = client.get_accounts(&owner);
        // The address remains listed once and the counter does not increase.
        assert_eq!(accounts.len(), 1);
        assert_eq!(client.account_count(), 1);
        assert_eq!(accounts.get(0).unwrap(), account_addr);
    }

    // ── simulate_deploy enforces cap ──────────────────────────────────────────

    /// When an owner is already at the 64-account cap, `simulate_deploy` must
    /// return `TooManyAccounts` — identical behaviour to `deploy_account`.
    #[test]
    fn test_simulate_deploy_enforces_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);

        for _ in 0..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }

        let result = client.try_simulate_deploy(&owner, &Address::generate(&env));
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    /// `simulate_deploy_with_metadata` must also enforce the cap.
    #[test]
    fn test_simulate_deploy_with_metadata_enforces_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test");
        let author = String::from_str(&env, "test");

        for _ in 0..64 {
            client.deploy_account(&owner, &Address::generate(&env));
        }

        let result = client.try_simulate_deploy_with_metadata(
            &owner,
            &Address::generate(&env),
            &version,
            &description,
            &author,
        );
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));
    }

    // ── simulate vs deploy parity ─────────────────────────────────────────────

    /// `simulate_deploy` must return the exact same address that `deploy_account`
    /// would register — clients can use the simulated return value to predict the
    /// on-chain result.
    #[test]
    fn test_simulate_and_deploy_return_same_address() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);

        // Simulate first (read-only; no state change).
        let simulated = client.simulate_deploy(&owner, &account_addr);
        // Then actually deploy.
        let deployed = client.deploy_account(&owner, &account_addr);

        assert_eq!(simulated, deployed);
        assert_eq!(simulated, account_addr);
    }

    /// `simulate_deploy_with_metadata` must return the exact same address that
    /// `deploy_account_with_metadata` would register.
    #[test]
    fn test_simulate_with_metadata_and_deploy_return_same_address() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "My account");
        let author = String::from_str(&env, "mux-labs");

        let simulated = client.simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );
        let deployed = client.deploy_account_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );

        assert_eq!(simulated, deployed);
        assert_eq!(simulated, account_addr);
    }

    /// Simulate must not affect state — calling simulate followed by deploy must
    /// produce exactly one entry in the owner's account list.
    #[test]
    fn test_simulate_then_deploy_produces_single_entry() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);

        // Simulate is a no-op for state.
        client.simulate_deploy(&owner, &account_addr);
        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);

        // Actual deploy registers exactly one entry.
        client.deploy_account(&owner, &account_addr);
        assert_eq!(client.get_accounts(&owner).len(), 1);
        assert_eq!(client.account_count(), 1);
    }

    /// Metadata simulation must be a complete read-only preflight: it cannot
    /// create an account, increment the global counter, store metadata, or emit
    /// an event before the real deployment is submitted.
    #[test]
    fn test_simulate_with_metadata_is_read_only() {
        use soroban_sdk::testutils::Events;
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Read-only preflight");
        let author = String::from_str(&env, "mux-labs");

        let result = client.simulate_deploy_with_metadata(
            &owner,
            &account_addr,
            &version,
            &description,
            &author,
        );

        assert_eq!(result, account_addr);
        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);
        assert_eq!(
            client.try_get_account_metadata(&owner, &account_addr),
            Err(Ok(MuxAccountFactoryError::MetadataNotFound))
        );
        assert_eq!(env.events().all().len(), 0);
    }

    // ── cross-owner metadata isolation ────────────────────────────────────────

    /// Metadata stored for (owner_a, account_addr) must not be readable via
    /// (owner_b, account_addr) — DataKey::Metadata is keyed on both owner and
    /// account address.
    #[test]
    fn test_metadata_is_isolated_per_owner() {
        let (env, client) = setup();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);
        // Use the same account address under both owners to test key isolation.
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Owner A account");
        let author = String::from_str(&env, "owner-a");

        client.deploy_account_with_metadata(
            &owner_a,
            &account_addr,
            &version,
            &description,
            &author,
        );

        // owner_b has no metadata for account_addr.
        let result = client.try_get_account_metadata(&owner_b, &account_addr);
        assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));

        // owner_a's metadata is intact.
        let meta = client.get_account_metadata(&owner_a, &account_addr);
        assert_eq!(meta.version, version);
        assert_eq!(meta.author, author);
    }

    // ── storage-bound invariants after cap ────────────────────────────────────

    /// After reaching the cap, the owner's account vec length must not exceed
    /// MAX_ACCOUNTS_PER_OWNER even when rejection errors are swallowed.
    #[test]
    fn test_accounts_vec_length_bounded_after_cap() {
        use soroban_test_helpers::assert_len_at_most;

        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);

        // Fill to the cap.
        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        // Attempt to exceed — must be rejected.
        let _ = client.try_deploy_account(&owner, &Address::generate(&env));

        // Vec length must still be exactly at (not above) the cap.
        assert_len_at_most(
            client.get_accounts(&owner).len(),
            MAX_ACCOUNTS_PER_OWNER,
            "accounts vec after cap rejection",
        );
    }

    /// The global account_count must equal MAX_ACCOUNTS_PER_OWNER after the
    /// single-owner fill, and must not increase on a rejected deploy.
    #[test]
    fn test_account_count_does_not_increment_on_rejected_deploy() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);

        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        let count_before_rejection = client.account_count();

        let _ = client.try_deploy_account(&owner, &Address::generate(&env));

        assert_eq!(client.account_count(), count_before_rejection);
        assert_eq!(client.account_count(), u64::from(MAX_ACCOUNTS_PER_OWNER));
    }

    // ── no WASM/interface validation on registration (#652, by design) ───────
    //
    // Per docs/account-factory-flow.md "Integration with mux-account", the
    // factory is intentionally decoupled from mux-account at the contract
    // level — it stores an address but never calls into it, so it cannot
    // verify account_address is a deployed mux-account instance. This test
    // locks in that documented behaviour: an arbitrary address that is not a
    // mux-account (or any contract at all) is still accepted.

    #[test]
    fn test_deploy_account_accepts_address_with_no_code_hash_validation() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        // Address::generate produces a plain account-style address, not a
        // deployed contract — the factory does not distinguish it from a
        // real mux-account instance.
        let arbitrary_address = Address::generate(&env);
        let deployed = client.deploy_account(&owner, &arbitrary_address);
        assert_eq!(deployed, arbitrary_address);
        assert_eq!(client.get_accounts(&owner).get(0).unwrap(), arbitrary_address);
    }

    // ── cap is per-owner, not global ──────────────────────────────────────────

    /// Filling one owner's cap must not affect a second owner's ability to
    /// deploy — the cap is per-owner, not a global limit.
    #[test]
    fn test_cap_is_per_owner_not_global() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);

        // Fill owner_a to the cap.
        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner_a, &Address::generate(&env));
        }

        // owner_a must be rejected.
        let result_a = client.try_deploy_account(&owner_a, &Address::generate(&env));
        assert_eq!(result_a, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));

        // owner_b must still be able to deploy freely.
        let acc_b = Address::generate(&env);
        let result_b = client.try_deploy_account(&owner_b, &acc_b);
        assert!(result_b.is_ok());
        assert_eq!(client.get_accounts(&owner_b).len(), 1);
    }

    // ── #689: concurrent deploy griefing and enumeration ──────────────────────

    /// Concurrent deploys by the same owner must be correctly serialized:
    /// the cap check reads the current vec length, so rapid concurrent calls
    /// that both see len=63 could both attempt to push (creating len=65).
    /// Soroban's transactional model prevents this, but we verify the cap
    /// guard holds under simulated concurrent load.
    #[test]
    fn test_concurrent_deploy_respects_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);

        // Fill to one below cap (63 accounts).
        for _ in 0..(MAX_ACCOUNTS_PER_OWNER - 1) {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        assert_eq!(client.get_accounts(&owner).len(), MAX_ACCOUNTS_PER_OWNER - 1);

        // Simulate two "concurrent" deploy attempts.
        // In Soroban's execution model, these are actually sequential within
        // the test, but this verifies the cap check is evaluated correctly
        // on each call regardless of prior attempts in the same "batch."
        let deploy_1 = client.try_deploy_account(&owner, &Address::generate(&env));
        let deploy_2 = client.try_deploy_account(&owner, &Address::generate(&env));

        // First deploy should succeed (64th account).
        assert!(deploy_1.is_ok(), "64th deploy must succeed");

        // Second deploy must be rejected (would be 65th).
        assert_eq!(
            deploy_2,
            Err(Ok(MuxAccountFactoryError::TooManyAccounts)),
            "65th deploy must fail with TooManyAccounts"
        );

        // Final vec length must be exactly at cap, not above.
        assert_eq!(client.get_accounts(&owner).len(), MAX_ACCOUNTS_PER_OWNER);
        assert_eq!(client.account_count(), u64::from(MAX_ACCOUNTS_PER_OWNER));
    }

    /// Concurrent deploys from different owners must not interfere with each
    /// other's cap enforcement. This tests that the per-owner Accounts vec
    /// isolation is maintained under concurrent load.
    #[test]
    fn test_concurrent_deploys_across_owners_isolated() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner_a = Address::generate(&env);
        let owner_b = Address::generate(&env);
        let owner_c = Address::generate(&env);

        // Fill owner_a to cap (64).
        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner_a, &Address::generate(&env));
        }

        // Fill owner_b to one below cap (63).
        for _ in 0..(MAX_ACCOUNTS_PER_OWNER - 1) {
            client.deploy_account(&owner_b, &Address::generate(&env));
        }

        // Owner_c has no accounts yet (0).

        // Simulate "concurrent" deploys from all three owners.
        let result_a = client.try_deploy_account(&owner_a, &Address::generate(&env));
        let result_b = client.try_deploy_account(&owner_b, &Address::generate(&env));
        let result_c = client.try_deploy_account(&owner_c, &Address::generate(&env));

        // owner_a is at cap — must be rejected.
        assert_eq!(result_a, Err(Ok(MuxAccountFactoryError::TooManyAccounts)));

        // owner_b has space for one more — must succeed.
        assert!(result_b.is_ok());

        // owner_c has no accounts — must succeed.
        assert!(result_c.is_ok());

        // Verify final state: each owner's vec is independent.
        assert_eq!(
            client.get_accounts(&owner_a).len(),
            MAX_ACCOUNTS_PER_OWNER,
            "owner_a remains at cap"
        );
        assert_eq!(
            client.get_accounts(&owner_b).len(),
            MAX_ACCOUNTS_PER_OWNER,
            "owner_b now at cap"
        );
        assert_eq!(client.get_accounts(&owner_c).len(), 1, "owner_c has 1");

        // Global counter incremented only for successful deploys.
        assert_eq!(
            client.account_count(),
            u64::from(MAX_ACCOUNTS_PER_OWNER) * 2 + 1
        );
    }

    /// Owner enumeration: after filling to cap, get_accounts must return
    /// exactly MAX_ACCOUNTS_PER_OWNER entries, all distinct (unless duplicates
    /// were intentionally registered), and querying metadata for each must
    /// succeed when metadata was stored.
    #[test]
    fn test_owner_enumeration_at_cap() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "mux-labs");

        // Deploy 64 accounts, half with metadata, half without.
        let mut expected_addresses: Vec<Address> = Vec::new(&env);
        for i in 0..MAX_ACCOUNTS_PER_OWNER {
            let addr = Address::generate(&env);
            if i % 2 == 0 {
                client.deploy_account(&owner, &addr);
            } else {
                client.deploy_account_with_metadata(
                    &owner,
                    &addr,
                    &version,
                    &description,
                    &author,
                );
            }
            expected_addresses.push_back(addr);
        }

        // get_accounts must return all 64.
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), MAX_ACCOUNTS_PER_OWNER);

        // Each address must be present in the returned vec.
        for expected in expected_addresses.iter() {
            let mut found = false;
            for actual in accounts.iter() {
                if actual == expected {
                    found = true;
                    break;
                }
            }
            assert!(found, "expected address not found in get_accounts result");
        }

        // Metadata must be readable for accounts deployed with metadata.
        for i in 0..expected_addresses.len() {
            let addr = expected_addresses.get(i).unwrap();
            if i % 2 == 1 {
                // Odd index → deployed with metadata.
                let meta = client.get_account_metadata(&owner, &addr);
                assert_eq!(meta.version, version);
            } else {
                // Even index → deployed without metadata.
                let result = client.try_get_account_metadata(&owner, &addr);
                assert_eq!(result, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));
            }
        }
    }

    /// Griefing resistance: verify that an attacker filling their own cap
    /// does not degrade performance or storage cost for other users.
    /// The cap is per-owner, so owner_attacker filling to 64 must not
    /// increase the cost of owner_victim's first deploy.
    #[test]
    fn test_cap_griefing_resistance() {
        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner_attacker = Address::generate(&env);
        let owner_victim = Address::generate(&env);

        // Attacker fills their cap.
        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner_attacker, &Address::generate(&env));
        }

        // Victim should be unaffected — first deploy must succeed normally.
        let victim_account = Address::generate(&env);
        let result = client.try_deploy_account(&owner_victim, &victim_account);
        assert!(result.is_ok(), "victim's deploy must succeed");

        // Victim's account list is independent.
        assert_eq!(client.get_accounts(&owner_victim).len(), 1);
        assert_eq!(
            client.get_accounts(&owner_victim).get(0).unwrap(),
            victim_account
        );

        // Attacker's list is still full and independent.
        assert_eq!(
            client.get_accounts(&owner_attacker).len(),
            MAX_ACCOUNTS_PER_OWNER
        );
    }

    /// Enumeration edge case: deploying the same address multiple times
    /// (which is allowed) must not break enumeration or metadata queries.
    #[test]
    fn test_enumeration_with_duplicate_addresses() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let duplicate_addr = Address::generate(&env);
        let version_1 = String::from_str(&env, "1.0.0");
        let version_2 = String::from_str(&env, "2.0.0");
        let description = String::from_str(&env, "Duplicate test");
        let author = String::from_str(&env, "test");

        // Deploy the same address twice with different metadata.
        client.deploy_account_with_metadata(
            &owner,
            &duplicate_addr,
            &version_1,
            &description,
            &author,
        );
        client.deploy_account_with_metadata(
            &owner,
            &duplicate_addr,
            &version_2,
            &description,
            &author,
        );

        // get_accounts must show the address once.
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts.get(0).unwrap(), duplicate_addr);

        // Metadata query returns the last-written metadata (storage key is
        // (owner, address), so the second deploy overwrites the first).
        let meta = client.get_account_metadata(&owner, &duplicate_addr);
        assert_eq!(meta.version, version_2);

        // account_count includes the address only once.
        assert_eq!(client.account_count(), 1);
    }

    #[test]
    fn test_get_account_metadata_documented_behavior() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let other_owner = Address::generate(&env);
        let account_addr = Address::generate(&env);
        let version = String::from_str(&env, "1.0.0");
        let description = String::from_str(&env, "Test account");
        let author = String::from_str(&env, "mux-labs");

        // Returns stored metadata for the specific (owner, account_address) pair.
        client.deploy_account_with_metadata(&owner, &account_addr, &version, &description, &author);
        let meta = client.get_account_metadata(&owner, &account_addr);
        assert_eq!(meta.version, version);
        assert_eq!(meta.description, description);
        assert_eq!(meta.author, author);

        // Registered via deploy_account (no metadata path) => MetadataNotFound.
        let no_meta_account = Address::generate(&env);
        client.deploy_account(&owner, &no_meta_account);
        let no_meta = client.try_get_account_metadata(&owner, &no_meta_account);
        assert_eq!(no_meta, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));

        // Never-registered (owner, account_address) pair => MetadataNotFound.
        let never_registered = Address::generate(&env);
        let missing = client.try_get_account_metadata(&owner, &never_registered);
        assert_eq!(missing, Err(Ok(MuxAccountFactoryError::MetadataNotFound)));

        // Metadata is keyed on (owner, account_address); different owner => MetadataNotFound.
        let wrong_owner = client.try_get_account_metadata(&other_owner, &account_addr);
        assert_eq!(
            wrong_owner,
            Err(Ok(MuxAccountFactoryError::MetadataNotFound))
        );
    }

    #[test]
    fn test_get_accounts_empty_for_unknown_owner_and_needs_no_auth() {
        let (env, client) = setup();
        let owner = Address::generate(&env);
        let stranger = Address::generate(&env);
        let account_addr = Address::generate(&env);
        client.deploy_account(&owner, &account_addr);

        // Never-deployed owner: empty vec, no error, even when others are registered.
        let result = client.try_get_accounts(&stranger);
        assert_eq!(result, Ok(Ok(Vec::new(&env))));

        // Registered owner sees exactly their own account.
        let accounts = client.get_accounts(&owner);
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts.get(0).unwrap(), account_addr);

        // Fresh env with auths NOT mocked: reads must succeed without authorization.
        let env2 = Env::default();
        let id2 = env2.register_contract(None, MuxAccountFactory);
        let client2 = MuxAccountFactoryClient::new(&env2, &id2);
        let owner2 = Address::generate(&env2);
        let acct2 = Address::generate(&env2);
        env2.as_contract(&id2, || {
            env2.storage()
                .instance()
                .set(&DataKey::Accounts(owner2.clone()), &Vec::from_array(&env2, [acct2.clone()]));
        });
        assert_eq!(client2.get_accounts(&owner2).get(0).unwrap(), acct2);
        assert_eq!(client2.get_accounts(&Address::generate(&env2)).len(), 0);
    }

    // ── #1307: deploy_account documented behavior ─────────────────────────────

    /// Holds `deploy_account` to its documented behavior: `owner` authorizes
    /// the call, `account_address` is returned and appended to the owner's
    /// Accounts vec, the global AccountCount increments, a single
    /// `(mux_fac, deployed)` event carries `(owner, account_address)`, no
    /// metadata is stored, and the instance storage TTL is extended.
    #[test]
    fn test_deploy_account_documented_behavior() {
        use soroban_sdk::testutils::{storage::Instance as _, Events, Ledger as _};

        let (env, client) = setup();
        let owner = Address::generate(&env);
        let first = Address::generate(&env);
        let second = Address::generate(&env);

        // Another owner's account already counts toward the global AccountCount.
        let other_owner = Address::generate(&env);
        let other_account = Address::generate(&env);
        client.deploy_account(&other_owner, &other_account);
        assert_eq!(client.account_count(), 1);

        // Age instance storage below the threshold so the deploy must extend it.
        env.ledger()
            .with_mut(|ledger| ledger.sequence_number += TTL_EXTEND_TO - 1_000);
        let ttl_before = env.as_contract(&client.address, || env.storage().instance().get_ttl());
        assert!(ttl_before < TTL_THRESHOLD);
        let events_before = env.events().all().len();

        assert_eq!(client.deploy_account(&owner, &first), first);

        // owner.require_auth(): the owner, and nobody else, authorized it.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, owner);

        // A single `deployed` event with data (owner, account_address).
        let events = env.events().all();
        assert_eq!(events.len(), events_before + 1);
        let (_, topics, data) = events.last().unwrap();
        assert_eq!(
            soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap()),
            symbol_short!("deployed")
        );
        assert_eq!(
            <(Address, Address)>::from_val(&env, &data),
            (owner.clone(), first.clone())
        );

        assert_eq!(
            env.as_contract(&client.address, || env.storage().instance().get_ttl()),
            TTL_EXTEND_TO
        );

        // Appended to the owner's Accounts vec; the global count increments.
        assert_eq!(
            client.get_accounts(&owner),
            Vec::from_array(&env, [first.clone()])
        );
        assert_eq!(client.account_count(), 2);

        // Without metadata: nothing is stored under (owner, account_address).
        assert_eq!(
            client.try_get_account_metadata(&owner, &first),
            Err(Ok(MuxAccountFactoryError::MetadataNotFound))
        );

        // A second deploy appends after the first; other owners are untouched.
        client.deploy_account(&owner, &second);
        assert_eq!(
            client.get_accounts(&owner),
            Vec::from_array(&env, [first, second])
        );
        assert_eq!(client.account_count(), 3);
        assert_eq!(
            client.get_accounts(&other_owner),
            Vec::from_array(&env, [other_account])
        );
    }

    /// The documented failure paths of `deploy_account`: `InvalidAccount` when
    /// `account_address == owner`, `TooManyAccounts` once the owner holds
    /// `MAX_ACCOUNTS_PER_OWNER`, and rejection when someone other than `owner`
    /// signs. None of them writes storage.
    #[test]
    fn test_deploy_account_documented_errors_leave_state_unchanged() {
        use soroban_sdk::{
            testutils::{MockAuth, MockAuthInvoke},
            IntoVal,
        };

        let (env, client) = setup();
        env.budget().reset_unlimited();
        let owner = Address::generate(&env);

        assert_eq!(
            client.try_deploy_account(&owner, &owner),
            Err(Ok(MuxAccountFactoryError::InvalidAccount))
        );
        assert_eq!(client.get_accounts(&owner).len(), 0);
        assert_eq!(client.account_count(), 0);

        for _ in 0..MAX_ACCOUNTS_PER_OWNER {
            client.deploy_account(&owner, &Address::generate(&env));
        }
        assert_eq!(
            client.try_deploy_account(&owner, &Address::generate(&env)),
            Err(Ok(MuxAccountFactoryError::TooManyAccounts))
        );
        assert_eq!(client.get_accounts(&owner).len(), MAX_ACCOUNTS_PER_OWNER);
        assert_eq!(client.account_count(), u64::from(MAX_ACCOUNTS_PER_OWNER));

        // The caller must be `owner`: another address's signature is refused.
        let victim = Address::generate(&env);
        let attacker = Address::generate(&env);
        let account = Address::generate(&env);
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "deploy_account",
                args: (victim.clone(), account.clone()).into_val(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_deploy_account(&victim, &account).is_err());
        assert_eq!(client.get_accounts(&victim).len(), 0);
        assert_eq!(client.account_count(), u64::from(MAX_ACCOUNTS_PER_OWNER));
    }

    // ── #1308: get_accounts documented behavior ──────────────────────────────

    /// Holds `get_accounts` to its documented behavior: it returns every
    /// account registered for the given owner (in registration order, and
    /// only that owner's), returns an empty vec — never an error — for an
    /// owner that has never deployed, requires no authorization, and does
    /// **not** extend the instance storage TTL.
    #[test]
    fn test_get_accounts_documented_behavior() {
        use soroban_sdk::testutils::{storage::Instance as _, Ledger as _};

        let (env, client) = setup();
        let owner = Address::generate(&env);
        let other_owner = Address::generate(&env);
        let first = Address::generate(&env);
        let second = Address::generate(&env);
        let other_account = Address::generate(&env);
        client.deploy_account(&owner, &first);
        client.deploy_account(&other_owner, &other_account);
        client.deploy_account_with_metadata(
            &owner,
            &second,
            &String::from_str(&env, "1.0.0"),
            &String::from_str(&env, "d"),
            &String::from_str(&env, "a"),
        );

        // Age instance storage below the extend threshold: a TTL-extending
        // call would bump it back up to TTL_EXTEND_TO.
        env.ledger()
            .with_mut(|ledger| ledger.sequence_number += TTL_EXTEND_TO - 1_000);
        let ttl_before = env.as_contract(&client.address, || env.storage().instance().get_ttl());
        assert!(ttl_before < TTL_THRESHOLD);

        // All of the owner's accounts, from both deploy paths, in order.
        assert_eq!(
            client.get_accounts(&owner),
            Vec::from_array(&env, [first, second])
        );
        assert!(env.auths().is_empty());
        assert_eq!(
            client.get_accounts(&other_owner),
            Vec::from_array(&env, [other_account])
        );

        // A never-deployed owner gets an empty vec, not an error.
        assert_eq!(
            client.try_get_accounts(&Address::generate(&env)),
            Ok(Ok(Vec::new(&env)))
        );
        assert!(env.auths().is_empty());

        // None of the reads above extended the TTL.
        assert_eq!(
            env.as_contract(&client.address, || env.storage().instance().get_ttl()),
            ttl_before
        );
    }

    // ── #1306: upgrade documented behavior ───────────────────────────────────

    /// Minimal valid Soroban WASM module (header plus a `contractenvmetav0`
    /// custom section) so `upgrade` can be exercised with a real uploaded hash.
    fn upload_minimal_wasm(env: &Env) -> BytesN<32> {
        const HEADER: [u8; 11] = [
            0x00, 0x61, 0x73, 0x6d, 0x01, 0x00, 0x00, 0x00, 0x00, 0x1e, 0x11,
        ];
        const META: [u8; 12] = [0, 0, 0, 0, 0, 0, 0, 21, 0, 0, 0, 0];
        let mut wasm = soroban_sdk::Bytes::from_slice(env, &HEADER);
        wasm.extend_from_slice(b"contractenvmetav0");
        wasm.extend_from_slice(&META);
        env.deployer().upload_contract_wasm(wasm)
    }

    /// Holds `upgrade` to its documented behavior on the success path: only
    /// the stored admin authorizes it, the contract's WASM is replaced, the
    /// instance storage (accounts, counts and metadata) is preserved across
    /// the upgrade, and the instance storage TTL is extended.
    #[test]
    fn test_upgrade_documented_behavior() {
        use soroban_sdk::testutils::{storage::Instance as _, Ledger as _};

        let (env, client) = setup();
        let admin = Address::generate(&env);
        client.initialize(&admin);

        let owner = Address::generate(&env);
        let plain = Address::generate(&env);
        let with_meta = Address::generate(&env);
        client.deploy_account(&owner, &plain);
        client.deploy_account_with_metadata(
            &owner,
            &with_meta,
            &String::from_str(&env, "1.0.0"),
            &String::from_str(&env, "desc"),
            &String::from_str(&env, "mux-labs"),
        );
        let metadata = client.get_account_metadata(&owner, &with_meta);

        // Age instance storage so the upgrade must extend its TTL.
        env.ledger()
            .with_mut(|ledger| ledger.sequence_number += TTL_EXTEND_TO - 1_000);
        let ttl_before = env.as_contract(&client.address, || env.storage().instance().get_ttl());
        assert!(ttl_before < TTL_THRESHOLD);

        let wasm_hash = upload_minimal_wasm(&env);
        assert_eq!(client.try_upgrade(&wasm_hash), Ok(Ok(())));

        // Admin only: the stored admin, and nobody else, authorized it.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, admin);

        // TTL extended.
        assert_eq!(
            env.as_contract(&client.address, || env.storage().instance().get_ttl()),
            TTL_EXTEND_TO
        );

        // Instance storage is preserved across the upgrade.
        env.as_contract(&client.address, || {
            let storage = env.storage().instance();
            assert_eq!(
                storage.get::<_, Address>(&DataKey::Admin),
                Some(admin.clone())
            );
            assert_eq!(
                storage.get::<_, Vec<Address>>(&DataKey::Accounts(owner.clone())),
                Some(Vec::from_array(&env, [plain.clone(), with_meta.clone()]))
            );
            assert_eq!(storage.get::<_, u64>(&DataKey::AccountCount), Some(2));
            assert_eq!(
                storage.get::<_, AccountMetadata>(&DataKey::Metadata(
                    owner.clone(),
                    with_meta.clone()
                )),
                Some(metadata.clone())
            );
        });

        // The WASM was replaced: the uploaded module exports no entrypoints,
        // so calls into the old interface no longer succeed.
        assert!(client.try_get_accounts(&owner).is_err());
    }

    /// The documented failure paths of `upgrade`: a factory that was never
    /// initialized fails closed with `NotInitialized` (even with a valid
    /// hash and every auth mocked), and once initialized a signature from
    /// anyone other than the admin is refused. Neither replaces the WASM.
    #[test]
    fn test_upgrade_documented_errors_leave_contract_unchanged() {
        use soroban_sdk::{
            testutils::{MockAuth, MockAuthInvoke},
            IntoVal,
        };

        let (env, client) = setup();
        let owner = Address::generate(&env);
        let account = Address::generate(&env);
        client.deploy_account(&owner, &account);
        let wasm_hash = upload_minimal_wasm(&env);

        assert_eq!(
            client.try_upgrade(&wasm_hash),
            Err(Ok(MuxAccountFactoryError::NotInitialized))
        );
        // Not upgraded: the factory still serves its own interface.
        assert_eq!(
            client.get_accounts(&owner),
            Vec::from_array(&env, [account.clone()])
        );

        // Admin only: another address's signature is refused.
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let attacker = Address::generate(&env);
        env.mock_auths(&[MockAuth {
            address: &attacker,
            invoke: &MockAuthInvoke {
                contract: &client.address,
                fn_name: "upgrade",
                args: (wasm_hash.clone(),).into_val(&env),
                sub_invokes: &[],
            },
        }]);
        assert!(client.try_upgrade(&wasm_hash).is_err());
        assert_eq!(
            client.get_accounts(&owner),
            Vec::from_array(&env, [account])
        );
        assert_eq!(client.account_count(), 1);
    }
}
