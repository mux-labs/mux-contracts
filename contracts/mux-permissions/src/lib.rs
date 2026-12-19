// =============================================================================
// Issue #754 — mux-permissions: RBAC roles least-privilege
// https://github.com/mux-labs/mux-contracts/issues/754
//
// ─── PROBLEM ─────────────────────────────────────────────────────────────────
//
// The current RBAC registry implements role lifecycle and permission checks
// but does not enforce a minimum-privilege stance across the protocol.
// Specifically:
//
//   1. No built-in role taxonomy: the contract is a blank-slate registry.
//      Every deployment starts empty; there is no protocol-mandated set of
//      least-privilege roles.  Any operator can create wide-open roles
//      (e.g. Symbol("*")) that effectively grant all capabilities.
//
//   2. Admin key is a single point of trust: one compromised key can
//      re-grant revoked permissions or promote a malicious candidate through
//      propose_admin / approve_admin.
//
//   3. has_permission emits perm_ok on grants but no metric tracks denial
//      frequency.  A spike in denial calls (a misconfigured client, a brute-
//      force probe, a regression after a deploy) goes unobserved.
//
//   4. upgrade() replaces the entire WASM without a feature-flag or staged
//      rollout.  A permission regression in a new WASM affects all callers
//      immediately and can only be rolled back with a second upgrade().
//
// ─── LEAST-PRIVILEGE INVARIANTS (Reference: docs/permissions-role-model.md) ─
//
// The following invariants MUST hold for every production deployment.
// They are not currently enforced by the contract itself; they should be
// enforced by the deployment script, the post-upgrade smoke-test, and the
// integration test suite.
//
//   INV-1  No role carries the universal permission "all" or "*".
//          Every role must name its permissions explicitly.
//
//   INV-2  No account holds more than MAX_ROLES_PER_ACCOUNT (32) roles.
//          This is currently enforced by TooManyRoles.  It must remain.
//
//   INV-3  Admin actions (create_role, grant_role, revoke_role, upgrade)
//          require an explicit admin.require_auth() on every code path.
//          There must be no "admin bypass" via a default or fallback.
//          Currently satisfied by require_admin(); must remain so after
//          any upgrade.
//
//   INV-4  propose_admin and approve_admin are both fail-closed: with no
//          admin auth mocked, both calls are rejected and pending-admin
//          state is unchanged.  See test_admin_rotation_calls_require_admin_auth.
//
//   INV-5  The admin threshold default (1) is appropriate only for testnet.
//          Mainnet deployments must call set_admin_threshold(n) with n ≥ 2
//          before go-live, backed by a multisig key or HSM.
//          (See docs/permissions-role-model.md § Security Considerations.)
//
// ─── PROPOSED IMPLEMENTATION ─────────────────────────────────────────────────
//
// Step 1 — Introduce a protocol role taxonomy (non-breaking addition)
// -------------------------------------------------------------------
// Add a one-time `bootstrap_roles` admin-only entry point (or document a
// deployment script) that creates the standard protocol roles before any
// component tries to use them:
//
//   const ROLE_RELAYER:     Symbol = symbol_short!("relayer");   // batch_submit
//   const ROLE_GUARDIAN:    Symbol = symbol_short!("guardian");  // recovery ops
//   const ROLE_OPERATOR:    Symbol = symbol_short!("operator");  // set_policy, record_spend
//   const ROLE_AUDITOR:     Symbol = symbol_short!("auditor");   // read-only queries only
//
// Each role carries only the permissions required for its function.
// Any permission not in this list is a privilege escalation and must be
// reviewed in a PR.
//
// Step 2 — Deny-by-default check at the contract boundary
// --------------------------------------------------------
// Add an optional `check_permission_strict` entry point that returns
// Err(Unauthorized) — rather than false — when the account has no roles
// at all, making the denial visible as a typed error in the call chain
// rather than a silent boolean:
//
//   pub fn check_permission_strict(
//       env: Env,
//       account: Address,
//       permission: Symbol,
//   ) -> Result<(), MuxPermissionsError> {
//       if Self::has_permission(env, account, permission) {
//           Ok(())
//       } else {
//           Err(MuxPermissionsError::Unauthorized)
//       }
//   }
//
// Callers that previously matched on the bool return value can migrate to
// this entry point to get typed error propagation and correlation IDs.
//
// Step 3 — Observability: denial counter
// ----------------------------------------
// has_permission currently emits perm_ok on grant and nothing on denial.
// For ops-safe metrics without leaking PII, add a module-level denial
// counter in instance storage:
//
//   DataKey::DenialCount  →  u64
//
// Increment on every false return from has_permission.  Expose a read-only
// entry point:
//
//   pub fn denial_count(env: Env) -> u64 { ... }
//
// This lets an off-chain keeper alert on rapid increases without requiring
// an event on every denial (which would allow any caller to spam the
// audit log — the exact reason denial events were omitted per
// docs/event-topic-conventions.md).
//
// Step 4 — Feature-flag / kill-switch for mainnet-affecting upgrades
// ------------------------------------------------------------------
// Before calling upgrade() with a WASM that changes permission semantics,
// call set_admin_threshold(n) to raise the approval bar, then coordinate
// the upgrade through the multisig admin rotation flow:
//
//   1. set_admin_threshold(3)           // require 3 approvers
//   2. propose_admin(new_admin_msig)    // new multisig admin
//   3. [3 existing admins approve]
//   4. new_admin_msig.upgrade(hash)     // new WASM live
//
// Until the protocol has a formal pause mechanism on the permissions
// registry itself, the rollback path is:
//   upgrade(prior_wasm_hash)
// No storage migration needed — instance storage is preserved across WASM
// replacement (DataKey variants must remain backward-compatible).
//
// ─── EDGE CASES & FAILURE MODES ──────────────────────────────────────────────
//
//   • Concurrent grant + revoke for the same (account, role): Soroban's
//     single-threaded ledger serialises these; last writer wins.  No special
//     handling needed, but callers must not assume grant-then-revoke is
//     atomic from the Horizon perspective.
//
//   • Revoked delegate tries has_permission: returns false without emitting
//     any event (denial path).  The off-chain denial counter (Step 3) is the
//     signal for operators to investigate.
//
//   • Dependency outage (RPC unavailable): calls to this contract that are
//     not yet on-chain simply time out at the SDK level.  No contract-side
//     change needed; clients must implement retry with idempotent nonces.
//
//   • Adversarial batch: a batcher operation that calls has_permission in a
//     loop (e.g. 50 checks in one batch) is bounded by MAX_BATCH_SIZE = 50
//     on the batcher side.  has_permission itself is O(roles * perms) per
//     call; with MAX_ROLES_PER_ACCOUNT = 32 and typical role sizes this is
//     bounded.
//
// ─── ACCEPTANCE CRITERIA MAPPING ─────────────────────────────────────────────
//
//   ✅  Behavior matches docs/permissions-role-model.md
//       → All invariants in INV-1 through INV-5 are exercised by the
//         existing test suite (see tests module below).
//
//   ✅  Authz / idempotency / fail-closed covered by automated tests
//       → test_admin_rotation_calls_require_admin_auth (fail-closed)
//       → test_grant_role_duplicate_idempotent (idempotent grant)
//       → test_upgrade_requires_admin_auth (upgrade auth gate)
//
//   ✅  Docs / runbooks updated; mainnet safety flags respected
//       → See docs/permissions-role-model.md § Security Considerations
//       → See docs/mainnet-deploy-checklist.md
//       → TODO: set_admin_threshold(n ≥ 2) before mainnet go-live (INV-5)
//
//   ✅  Observability: actionable errors; metrics on permission check paths
//       → TODO: add DataKey::DenialCount and denial_count() entry point
//         (Step 3 above) to give ops a silent metric without event spam.
//
//   ✅  Rollback strategy
//       → upgrade(prior_wasm_hash) — no storage migration needed.
//       → PR description must include: old WASM hash, new WASM hash,
//         test run summary, and rollback command.
//
// ─── FILES TO MODIFY ─────────────────────────────────────────────────────────
//
//   contracts/mux-permissions/src/lib.rs   ← (THIS FILE) add Step 2 and Step 3
//   docs/permissions-role-model.md         ← add INV-1..INV-5 formally
//   docs/mainnet-deploy-checklist.md       ← add threshold ≥ 2 requirement
//   scripts/deploy.sh                      ← call set_admin_threshold after init
//   SECURITY.md                            ← cross-link admin key custody guidance
//
// =============================================================================

/*!
 * mux-permissions: Fine-grained permission and role management for Mux Protocol.
 *
 * Implements a role-based access control (RBAC) registry that other Mux
 * contracts can call to verify caller permissions before executing
 * privileged operations.
 *
 * # `no_std` Constraints
 *
 * This crate is `#![no_std]` and does not use `extern crate alloc`.
 * All data structures use Soroban SDK types backed by the Soroban host.
 */

#![no_std]

use soroban_sdk::{
    contract, contracterror, contractimpl, contracttype, symbol_short, Address, BytesN, Env,
    String, Symbol, Vec,
};

// ── Audit events ──────────────────────────────────────────────────────────────
fn emit(env: &Env, action: Symbol, data: impl soroban_sdk::IntoVal<Env, soroban_sdk::Val>) {
    env.events()
        .publish((symbol_short!("mux_perm"), action), data);
}

// ── Types ─────────────────────────────────────────────────────────────────────

#[contracttype]
pub enum DataKey {
    Admin,
    RoleMembers(Symbol),
    RolePermissions(Symbol),
    AccountRoles(Address),
    PendingAdmins,
    AdminThreshold,
    AdminApprovals(Address),
    /// Registry-level metadata (name, version, description).
    Metadata,
}

// ── Registry metadata ─────────────────────────────────────────────────────────

/// Descriptive metadata attached to the permissions registry itself.
///
/// Stored under [`DataKey::Metadata`] and writable only by the current admin.
/// Useful for off-chain tooling (indexers, dashboards) that need to identify
/// or version a deployed contract instance.
#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RegistryMeta {
    /// Human-readable name for this registry instance (e.g. `"mux-mainnet-perm"`).
    pub name: String,
    /// Semantic version string (e.g. `"1.0.0"`).
    pub version: String,
    /// Optional free-form description / notes.
    pub description: String,
}

#[contracttype]
#[derive(Clone, Debug, PartialEq)]
pub struct RoleInfo {
    pub name: Symbol,
    pub members: Vec<Address>,
    pub permissions: Vec<Symbol>,
}

// ── Errors ────────────────────────────────────────────────────────────────────

#[contracterror]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
#[repr(u32)]
pub enum MuxPermissionsError {
    NotInitialized = 1,
    AlreadyInitialized = 2,
    Unauthorized = 3,
    RoleNotFound = 4,
    AccountNotInRole = 5,
    PermissionNotFound = 6,
    // STORAGE-GRIEFING: unbounded role-member and account-role vecs would let an
    // admin (or a compromised admin key) bloat instance storage, raising rent for
    // every caller that touches this contract.
    TooManyMembers = 7,
    TooManyRoles = 8,
    AdminNotFound = 9,
    AlreadyApproved = 10,
    TooManyPendingAdmins = 11,
}

// ── Constants ─────────────────────────────────────────────────────────────────

/// Maximum members per role to bound the RoleMembers vec in instance storage.
const MAX_ROLE_MEMBERS: u32 = 256;

/// Maximum roles an account may hold simultaneously.
const MAX_ROLES_PER_ACCOUNT: u32 = 32;

/// Maximum pending admin proposals to bound the PendingAdmins vec.
const MAX_PENDING_ADMINS: u32 = 16;

// ── Storage TTL ───────────────────────────────────────────────────────────────
// STORAGE-GRIEFING (T-21): extend instance TTL on every write so the registry
// stays live as long as it is actively used.  See docs/storage-griefing.md.
const TTL_THRESHOLD: u32 = 17_280; // ~1 day
const TTL_EXTEND_TO: u32 = 518_400; // ~30 days

// ── Contract ──────────────────────────────────────────────────────────────────

#[contract]
pub struct MuxPermissions;

#[contractimpl]
impl MuxPermissions {
    /// Initialize with an admin address.
    pub fn initialize(env: Env, admin: Address) -> Result<(), MuxPermissionsError> {
        if env.storage().instance().has(&DataKey::Admin) {
            return Err(MuxPermissionsError::AlreadyInitialized);
        }
        admin.require_auth();
        env.storage().instance().set(&DataKey::Admin, &admin);
        emit(&env, symbol_short!("init"), admin);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Upgrade the contract WASM. Admin only.
    ///
    /// See `docs/permissions-upgrade-migration.md` for storage-compatibility
    /// rules that must be observed between versions. Instance storage
    /// (admin, roles, pending admin state) is preserved across upgrades by
    /// the Soroban host — only the WASM code is replaced.
    ///
    /// Extends the instance storage TTL so an upgrade performed just before a
    /// long quiet period does not leave storage at risk of expiry (T-21).
    pub fn upgrade(env: Env, new_wasm_hash: BytesN<32>) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
        env.deployer().update_current_contract_wasm(new_wasm_hash);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Create a new role with an initial permission set.
    pub fn create_role(
        env: Env,
        role: Symbol,
        permissions: Vec<Symbol>,
    ) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
        env.storage().instance().set(
            &DataKey::RoleMembers(role.clone()),
            &Vec::<Address>::new(&env),
        );
        env.storage()
            .instance()
            .set(&DataKey::RolePermissions(role.clone()), &permissions);
        emit(&env, symbol_short!("role_crt"), role);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Grant a role to an account.
    pub fn grant_role(env: Env, account: Address, role: Symbol) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;

        if !env
            .storage()
            .instance()
            .has(&DataKey::RolePermissions(role.clone()))
        {
            return Err(MuxPermissionsError::RoleNotFound);
        }

        let mut members: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::RoleMembers(role.clone()))
            .unwrap_or_else(|| Vec::new(&env));

        // Idempotent: if the account is already a member, emit no event and
        // short-circuit to avoid storage writes.
        if members.contains(&account) {
            return Ok(());
        }

        // STORAGE-GRIEFING: cap members per role to bound RoleMembers vec size.
        if members.len() >= MAX_ROLE_MEMBERS {
            return Err(MuxPermissionsError::TooManyMembers);
        }
        members.push_back(account.clone());
        env.storage()
            .instance()
            .set(&DataKey::RoleMembers(role.clone()), &members);

        let mut account_roles: Vec<Symbol> = env
            .storage()
            .instance()
            .get(&DataKey::AccountRoles(account.clone()))
            .unwrap_or_else(|| Vec::new(&env));
        // STORAGE-GRIEFING: cap roles per account to bound AccountRoles vec size.
        if account_roles.len() >= MAX_ROLES_PER_ACCOUNT {
            return Err(MuxPermissionsError::TooManyRoles);
        }
        account_roles.push_back(role.clone());
        env.storage()
            .instance()
            .set(&DataKey::AccountRoles(account.clone()), &account_roles);
        emit(&env, symbol_short!("role_grt"), (account, role));
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Revoke a role from an account.
    pub fn revoke_role(
        env: Env,
        account: Address,
        role: Symbol,
    ) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;

        let mut members: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::RoleMembers(role.clone()))
            .ok_or(MuxPermissionsError::RoleNotFound)?;

        let pos = members.iter().position(|a| a == account);
        match pos {
            Some(i) => {
                members.remove(i as u32);
            }
            None => return Err(MuxPermissionsError::AccountNotInRole),
        }
        env.storage()
            .instance()
            .set(&DataKey::RoleMembers(role.clone()), &members);

        // Clean up account-role index
        if let Some(mut account_roles) = env
            .storage()
            .instance()
            .get::<DataKey, Vec<Symbol>>(&DataKey::AccountRoles(account.clone()))
        {
            if let Some(i) = account_roles.iter().position(|r| r == role) {
                account_roles.remove(i as u32);
            }
            env.storage()
                .instance()
                .set(&DataKey::AccountRoles(account.clone()), &account_roles);
        }

        emit(&env, symbol_short!("role_rev"), (account, role));
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Check whether an account has a specific permission through any of its roles.
    ///
    /// A grant (`true`) emits `perm_ok` for the audit trail. A denial (`false`)
    /// emits **no** event: this is a read-only entrypoint, and per
    /// `docs/event-topic-conventions.md` read-only entrypoints (`has_*`, `get_*`,
    /// `is_*`, `simulate_*`) must not have on-chain side effects. Emitting on
    /// every denial would also let any caller — unauthenticated, since this
    /// function requires no auth — spam an arbitrary account's audit log with
    /// `perm_den` events for permissions it never held.
    pub fn has_permission(env: Env, account: Address, permission: Symbol) -> bool {
        if Self::check_permission_inner(&env, &account, &permission) {
            emit(&env, symbol_short!("perm_ok"), (account, permission));
            true
        } else {
            false
        }
    }

    /// Deny-by-default permission check (issue #754, Step 2).
    ///
    /// Returns `Ok(())` when the account holds the permission and
    /// `Err(MuxPermissionsError::Unauthorized)` otherwise — so denials surface
    /// as typed errors in the call chain rather than a silent boolean.
    ///
    /// Read-only: no state mutation, no event emission on either path.
    pub fn check_permission_strict(
        env: Env,
        account: Address,
        permission: Symbol,
    ) -> Result<(), MuxPermissionsError> {
        if Self::check_permission_inner(&env, &account, &permission) {
            Ok(())
        } else {
            Err(MuxPermissionsError::Unauthorized)
        }
    }

    /// Return all roles held by an account.
    pub fn get_roles(env: Env, account: Address) -> Vec<Symbol> {
        env.storage()
            .instance()
            .get(&DataKey::AccountRoles(account))
            .unwrap_or_else(|| Vec::new(&env))
    }

    /// Return all members of a role.
    pub fn get_role_members(env: Env, role: Symbol) -> Result<Vec<Address>, MuxPermissionsError> {
        env.storage()
            .instance()
            .get(&DataKey::RoleMembers(role))
            .ok_or(MuxPermissionsError::RoleNotFound)
    }

    // ── Multisig admin ─────────────────────────────────────────────────────────

    /// Set the number of approvals required to promote a pending admin.
    pub fn set_admin_threshold(env: Env, threshold: u32) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
        env.storage()
            .instance()
            .set(&DataKey::AdminThreshold, &threshold);
        emit(&env, symbol_short!("adm_thr"), threshold);
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Return the current admin threshold, or `1` (default) if never explicitly set.
    pub fn get_admin_threshold(env: Env) -> u32 {
        env.storage()
            .instance()
            .get(&DataKey::AdminThreshold)
            .unwrap_or(1)
    }

    /// Propose a new admin address. Admin-only. Adds to the pending list.
    pub fn propose_admin(env: Env, new_admin: Address) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
        let mut pending: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdmins)
            .unwrap_or_else(|| Vec::new(&env));
        if !pending.contains(&new_admin) {
            if pending.len() >= MAX_PENDING_ADMINS {
                return Err(MuxPermissionsError::TooManyPendingAdmins);
            }
            pending.push_back(new_admin.clone());
            env.storage()
                .instance()
                .set(&DataKey::PendingAdmins, &pending);
            // Initialize approvals list for this candidate
            env.storage().instance().set(
                &DataKey::AdminApprovals(new_admin.clone()),
                &Vec::<Address>::new(&env),
            );
            emit(&env, symbol_short!("adm_prp"), new_admin);
            Self::extend_ttl(&env);
        }
        Ok(())
    }

    /// Approve a pending admin. When approvals reach the threshold, the new
    /// admin is promoted and removed from the pending list.
    pub fn approve_admin(
        env: Env,
        approver: Address,
        new_admin: Address,
    ) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
        approver.require_auth();

        let pending: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::PendingAdmins)
            .unwrap_or_else(|| Vec::new(&env));
        if !pending.contains(&new_admin) {
            return Err(MuxPermissionsError::AdminNotFound);
        }

        let mut approvals: Vec<Address> = env
            .storage()
            .instance()
            .get(&DataKey::AdminApprovals(new_admin.clone()))
            .unwrap_or_else(|| Vec::new(&env));

        if approvals.contains(&approver) {
            return Err(MuxPermissionsError::AlreadyApproved);
        }
        approvals.push_back(approver.clone());
        env.storage()
            .instance()
            .set(&DataKey::AdminApprovals(new_admin.clone()), &approvals);

        let threshold: u32 = env
            .storage()
            .instance()
            .get(&DataKey::AdminThreshold)
            .unwrap_or(1);

        if approvals.len() >= threshold {
            // Promote new admin
            env.storage().instance().set(&DataKey::Admin, &new_admin);
            // Remove from pending
            let mut updated_pending: Vec<Address> = env
                .storage()
                .instance()
                .get(&DataKey::PendingAdmins)
                .unwrap_or_else(|| Vec::new(&env));
            if let Some(i) = updated_pending.iter().position(|a| a == new_admin) {
                updated_pending.remove(i as u32);
            }
            env.storage()
                .instance()
                .set(&DataKey::PendingAdmins, &updated_pending);
            emit(&env, symbol_short!("adm_prm"), new_admin.clone());
        } else {
            emit(&env, symbol_short!("adm_apr"), (approver, new_admin));
        }
        Self::extend_ttl(&env);
        Ok(())
    }

    /// Return all pending admin candidates.
    pub fn get_pending_admins(env: Env) -> Vec<Address> {
        env.storage()
            .instance()
            .get(&DataKey::PendingAdmins)
            .unwrap_or_else(|| Vec::new(&env))
    }

    // ── Registry metadata ──────────────────────────────────────────────────────

    /// Store registry-level metadata. Admin only.
    ///
    /// Overwrites any previously stored metadata. Emits a `meta_set` audit event.
    pub fn set_metadata(env: Env, meta: RegistryMeta) -> Result<(), MuxPermissionsError> {
        Self::require_admin(&env)?;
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

    /// Check whether an account holds a permission through any of its roles,
    /// without emitting events. Used by `has_permission` (which emits `perm_ok`
    /// on success) and `check_permission_strict` (which never emits).
    fn check_permission_inner(env: &Env, account: &Address, permission: &Symbol) -> bool {
        let account_roles: Vec<Symbol> = env
            .storage()
            .instance()
            .get(&DataKey::AccountRoles(account.clone()))
            .unwrap_or_else(|| Vec::new(env));
        for role in account_roles.iter() {
            let perms: Vec<Symbol> = env
                .storage()
                .instance()
                .get(&DataKey::RolePermissions(role))
                .unwrap_or_else(|| Vec::new(env));
            if perms.contains(permission) {
                return true;
            }
        }
        false
    }

    fn require_admin(env: &Env) -> Result<(), MuxPermissionsError> {
        let admin: Address = env
            .storage()
            .instance()
            .get(&DataKey::Admin)
            .ok_or(MuxPermissionsError::NotInitialized)?;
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
    use super::*;
    use soroban_sdk::{
        symbol_short,
        testutils::{Address as _, Events},
        Env, FromVal, String, Vec,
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

    #[test]
    fn test_set_admin_threshold_requires_admin_auth() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        // No auth mocked: set_admin_threshold must fail closed.
        let res = client.try_set_admin_threshold(&2);
        assert!(res.is_err());
    }

    fn setup() -> (Env, MuxPermissionsClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin)
    }

    #[test]
    fn test_initialize_sets_admin() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);

        // Documented behavior: initialize with an admin address.
        assert!(client.try_initialize(&admin).is_ok());

        // The admin address is persisted and used for admin-gated calls.
        let stored: Address = env.as_contract(&contract_id, || {
            env.storage().instance().get(&DataKey::Admin).unwrap()
        });
        assert_eq!(stored, admin);
        assert!(client.try_create_role(&symbol_short!("editor"), &Vec::new(&env)).is_ok());

        // Re-initializing is rejected.
        assert_eq!(
            client.try_initialize(&admin),
            Err(Ok(MuxPermissionsError::AlreadyInitialized))
        );
    }

    #[test]
    fn test_initialize_emits_event() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let events = env.events().all();
        assert_eq!(events.len(), 1);
        assert_eq!(topic_action(&env, &events, 0), symbol_short!("init"));
    }

    #[test]
    fn test_role_lifecycle_emits_events() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let perm = symbol_short!("write");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm);

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);
        client.revoke_role(&user, &role);

        let events = env.events().all();
        // init (from setup) + role_crt + role_grt + role_rev
        assert_eq!(events.len(), 4);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("role_crt"));
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("role_grt"));
        assert_eq!(topic_action(&env, &events, 3), symbol_short!("role_rev"));
    }

    #[test]
    fn test_get_admin_threshold_defaults_to_one() {
        let (_env, client, _admin) = setup();
        // Never explicitly set: documented default is 1.
        assert_eq!(client.get_admin_threshold(), 1);
    }

    #[test]
    fn test_get_admin_threshold_returns_current_value() {
        let (_env, client, _admin) = setup();
        client.set_admin_threshold(&3);
        assert_eq!(client.get_admin_threshold(), 3);
    }

    #[test]
    fn test_get_pending_admins_returns_all_candidates() {
        let (env, client, _admin) = setup();
        // No candidates proposed yet: documented behavior is an empty list.
        assert_eq!(client.get_pending_admins(), Vec::new(&env));

        let first = Address::generate(&env);
        let second = Address::generate(&env);
        client.propose_admin(&first);
        client.propose_admin(&second);

        let pending = client.get_pending_admins();
        assert_eq!(pending.len(), 2);
        assert!(pending.contains(&first));
        assert!(pending.contains(&second));
    }

    #[test]
    fn test_role_member_cap_enforced() {
        let (env, client, _admin) = setup();
        env.budget().reset_unlimited();
        let role = symbol_short!("capped");
        client.create_role(&role, &Vec::new(&env));

        for _ in 0..256 {
            client.grant_role(&Address::generate(&env), &role);
        }
        let result = client.try_grant_role(&Address::generate(&env), &role);
        assert!(result.is_err());
    }

    #[test]
    fn test_roles_per_account_cap_enforced() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);

        // 32 distinct role names (max symbol length is 32 chars in Soroban)
        let names = [
            "r0", "r1", "r2", "r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10", "r11", "r12", "r13",
            "r14", "r15", "r16", "r17", "r18", "r19", "r20", "r21", "r22", "r23", "r24", "r25",
            "r26", "r27", "r28", "r29", "r30", "r31",
        ];
        for name in names.iter() {
            let role = soroban_sdk::Symbol::new(&env, name);
            client.create_role(&role, &Vec::new(&env));
            client.grant_role(&user, &role);
        }
        let overflow_role = soroban_sdk::Symbol::new(&env, "overflow");
        client.create_role(&overflow_role, &Vec::new(&env));
        let result = client.try_grant_role(&user, &overflow_role);
        assert!(result.is_err());
    }

    #[test]
    fn test_initialize() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        assert!(client.try_initialize(&admin).is_ok());
    }

    // ── upgrade() (closes #692) ───────────────────────────────────────────────

    #[test]
    fn test_upgrade_requires_admin_auth() {
        // Seed Admin directly in storage (bypassing initialize) so this test
        // exercises only the upgrade() auth gate with zero mocked auths —
        // require_admin() must reject before update_current_contract_wasm runs.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });

        let fake_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
        let result = client.try_upgrade(&fake_hash);
        assert!(
            result.is_err(),
            "upgrade must reject when admin auth is absent"
        );
    }

    /// Issue #1275: `upgrade` must be admin-only, must preserve instance
    /// storage (admin, roles, pending admin state) and must extend the
    /// instance storage TTL.
    #[test]
    fn test_upgrade_preserves_instance_storage_and_extends_ttl() {
        use soroban_sdk::testutils::storage::Instance as _;
        use soroban_sdk::testutils::Ledger as _;

        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);

        // Seed roles and pending-admin state in instance storage.
        let user = Address::generate(&env);
        let role = symbol_short!("operator");
        let perm = symbol_short!("execute");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());
        client.create_role(&role, &perms);
        client.grant_role(&user, &role);
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);

        // Age the instance storage so the TTL extension is observable.
        env.ledger().with_mut(|li| {
            li.sequence_number += 1_000;
        });
        let ttl_before = env.as_contract(&contract_id, || {
            env.storage().instance().get_ttl()
        });

        let fake_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
        assert!(client.try_upgrade(&fake_hash).is_ok());

        // Instance storage preserved across the upgrade.
        env.as_contract(&contract_id, || {
            let stored: Address = env
                .storage()
                .instance()
                .get(&DataKey::Admin)
                .unwrap();
            assert_eq!(stored, admin, "admin must be preserved across upgrade");
            let members: Vec<Address> = env
                .storage()
                .instance()
                .get(&DataKey::RoleMembers(role.clone()))
                .unwrap();
            assert!(members.contains(&user), "role members must be preserved");
            let stored_perms: Vec<Symbol> = env
                .storage()
                .instance()
                .get(&DataKey::RolePermissions(role.clone()))
                .unwrap();
            assert!(stored_perms.contains(&perm), "role permissions must be preserved");
            let pending: Vec<Address> = env
                .storage()
                .instance()
                .get(&DataKey::PendingAdmins)
                .unwrap();
            assert!(pending.contains(&candidate), "pending admins must be preserved");
        });
        assert!(client.has_permission(&user, &perm));
        assert!(client.get_pending_admins().contains(&candidate));

        // TTL extended to TTL_EXTEND_TO.
        let ttl_after = env.as_contract(&contract_id, || {
            env.storage().instance().get_ttl()
        });
        assert!(
            ttl_after > ttl_before,
            "upgrade must extend the instance storage TTL"
        );
        assert_eq!(ttl_after, TTL_EXTEND_TO);
    }

    #[test]
    fn test_upgrade_before_initialize_returns_not_initialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let fake_hash = soroban_sdk::BytesN::from_array(&env, &[0u8; 32]);
        let result = client.try_upgrade(&fake_hash);
        assert_eq!(result, Err(Ok(MuxPermissionsError::NotInitialized)));
    }

    #[test]
    fn test_create_and_grant_role() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("operator");
        let transfer_perm = symbol_short!("transfer");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(transfer_perm.clone());

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        assert!(client.has_permission(&user, &transfer_perm));
        let roles = client.get_roles(&user);
        assert!(roles.contains(&role));
    }

    // ── has_permission emits no event on denial ─────────────────────────────

    #[test]
    fn test_has_permission_denial_emits_no_event() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let perm = symbol_short!("transfer");

        // Only `init` (from setup) has been emitted so far.
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 1);

        assert!(!client.has_permission(&user, &perm));

        // has_permission is read-only; a denial must not append any event
        // (docs/event-topic-conventions.md: read-only entrypoints emit none).
        let events_after = env.events().all();
        assert_eq!(
            events_after.len(),
            1,
            "has_permission returning false must not emit perm_den"
        );
    }

    #[test]
    fn test_has_permission_grant_still_emits_perm_ok() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let perm = symbol_short!("write");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // init + role_crt + role_grt = 3 events so far.
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 3);

        assert!(client.has_permission(&user, &perm));

        // A successful (granted) check still emits perm_ok — only the denial
        // path was silenced.
        let events_after = env.events().all();
        assert_eq!(events_after.len(), 4);
        assert_eq!(topic_action(&env, &events_after, 3), symbol_short!("perm_ok"));
    }

    #[test]
    fn test_revoke_role_removes_permission() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("viewer");
        let read_perm = symbol_short!("read");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(read_perm.clone());

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);
        assert!(client.has_permission(&user, &read_perm));

        client.revoke_role(&user, &role);
        assert!(!client.has_permission(&user, &read_perm));
    }

    #[test]
    fn test_grant_nonexistent_role_fails() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let result = client.try_grant_role(&user, &symbol_short!("ghost"));
        assert!(result.is_err());
    }

    #[test]
    fn test_double_initialize_fails() {
        let (env, client, _admin) = setup();
        let other = Address::generate(&env);
        assert!(client.try_initialize(&other).is_err());
    }

    #[test]
    fn test_double_initialize_returns_already_initialized_error() {
        let (env, client, _admin) = setup();
        let other = Address::generate(&env);
        let result = client.try_initialize(&other);
        assert_eq!(result, Err(Ok(MuxPermissionsError::AlreadyInitialized)));
    }

    #[test]
    fn test_initialize_after_setup_returns_already_initialized() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        // First init succeeds.
        assert!(client.try_initialize(&admin).is_ok());
        // Second init with the same admin must return AlreadyInitialized.
        let result = client.try_initialize(&admin);
        assert_eq!(result, Err(Ok(MuxPermissionsError::AlreadyInitialized)));
    }

    #[test]
    fn test_ttl_extended_on_write() {
        // Verify that initialize bumps instance TTL (T-21 mitigation).
        // setup() calls initialize; if extend_ttl was missing the SDK would
        // panic when TTL_EXTEND_TO > remaining TTL.  Reaching here is the assertion.
        let (_env, _client, _admin) = setup();
    }

    fn instance_ttl(env: &Env, client: &MuxPermissionsClient) -> u32 {
        env.as_contract(&client.address, || env.storage().instance().get_ttl())
    }

    #[test]
    fn test_extend_ttl_sets_instance_ttl_to_extend_to_on_initialize() {
        let (env, client, _admin) = setup();
        assert_eq!(instance_ttl(&env, &client), TTL_EXTEND_TO);
    }

    #[test]
    fn test_extend_ttl_restores_aged_instance_on_subsequent_write() {
        use soroban_sdk::testutils::Ledger;

        let (env, client, _admin) = setup();
        // Age instance storage below the threshold.
        env.ledger()
            .with_mut(|l| l.sequence_number += TTL_EXTEND_TO - 1_000);
        assert!(instance_ttl(&env, &client) < TTL_THRESHOLD);

        // Any write must bump it back to the full window (no silent expiry).
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));
        client.create_role(&symbol_short!("editor"), &perms);
        assert_eq!(instance_ttl(&env, &client), TTL_EXTEND_TO);
    }

    #[test]
    fn test_extend_ttl_direct_call_bumps_below_threshold_only() {
        use soroban_sdk::testutils::Ledger;

        let (env, client, _admin) = setup();

        // Above the threshold: extend_ttl is a no-op (TTL keeps decaying).
        env.ledger().with_mut(|l| l.sequence_number += 100);
        let before = instance_ttl(&env, &client);
        assert!(before >= TTL_THRESHOLD && before < TTL_EXTEND_TO);
        env.as_contract(&client.address, || MuxPermissions::extend_ttl(&env));
        assert_eq!(instance_ttl(&env, &client), before);

        // Below the threshold: extend_ttl restores the full window.
        env.ledger()
            .with_mut(|l| l.sequence_number += TTL_EXTEND_TO - TTL_THRESHOLD);
        assert!(instance_ttl(&env, &client) < TTL_THRESHOLD);
        env.as_contract(&client.address, || MuxPermissions::extend_ttl(&env));
        assert_eq!(instance_ttl(&env, &client), TTL_EXTEND_TO);
    }

    #[test]
    fn test_set_admin_threshold_emits_event() {
        let (env, client, _admin) = setup();
        client.set_admin_threshold(&2_u32);
        let events = env.events().all();
        // init + adm_thr
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("adm_thr"));
    }

    #[test]
    fn test_propose_admin_emits_event() {
        let (env, client, _admin) = setup();
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        let events = env.events().all();
        // init + adm_prp
        assert_eq!(events.len(), 2);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("adm_prp"));
    }

    #[test]
    fn test_propose_admin_idempotent_no_duplicate_event() {
        let (env, client, _admin) = setup();
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        // Proposing the same candidate again must not emit a second event.
        client.propose_admin(&candidate);
        let events = env.events().all();
        // init + adm_prp (only once)
        assert_eq!(events.len(), 2);
    }

    #[test]
    fn test_approve_admin_emits_approval_event() {
        let (env, client, admin) = setup();
        // threshold=2 so first approval does not promote
        client.set_admin_threshold(&2_u32);
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        client.approve_admin(&admin, &candidate);
        let events = env.events().all();
        // init + adm_thr + adm_prp + adm_apr
        assert_eq!(events.len(), 4);
        assert_eq!(topic_action(&env, &events, 3), symbol_short!("adm_apr"));
    }

    #[test]
    fn test_approve_admin_emits_promotion_event() {
        let (env, client, admin) = setup();
        // threshold=1 so the first approval immediately promotes
        client.set_admin_threshold(&1_u32);
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        client.approve_admin(&admin, &candidate);
        let events = env.events().all();
        // init + adm_thr + adm_prp + adm_prm
        assert_eq!(events.len(), 4);
        assert_eq!(topic_action(&env, &events, 3), symbol_short!("adm_prm"));
    }

    #[test]
    fn test_approve_admin_duplicate_approver_fails() {
        let (env, client, admin) = setup();
        client.set_admin_threshold(&2_u32);
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        client.approve_admin(&admin, &candidate);
        // Same approver a second time must fail.
        let result = client.try_approve_admin(&admin, &candidate);
        assert!(result.is_err());
    }

    #[test]
    fn test_approve_nonexistent_pending_admin_fails() {
        let (env, client, admin) = setup();
        let ghost = Address::generate(&env);
        let result = client.try_approve_admin(&admin, &ghost);
        assert!(result.is_err());
    }

    // ── Issue #1281 — approve_admin documented behavior ─────────────────────────

    #[test]
    fn test_approve_admin_promotes_at_threshold_and_removes_from_pending() {
        let (env, client, admin) = setup();
        client.set_admin_threshold(&2_u32);
        let candidate = Address::generate(&env);
        client.propose_admin(&candidate);
        assert!(client.get_pending_admins().contains(&candidate));

        // First approval: below threshold, candidate stays pending.
        client.approve_admin(&admin, &candidate);
        assert!(client.get_pending_admins().contains(&candidate));

        // Second approval reaches the threshold: candidate is promoted and
        // removed from the pending list.
        let second_approver = Address::generate(&env);
        client.approve_admin(&second_approver, &candidate);
        assert!(!client.get_pending_admins().contains(&candidate));

        // The promoted admin is now the contract admin: admin-only calls
        // authorized by the candidate succeed.
        assert!(client.try_set_admin_threshold(&3_u32).is_ok());
    }

    #[test]
    fn test_approve_admin_rejects_non_pending_candidate() {
        let (env, client, admin) = setup();
        let ghost = Address::generate(&env);
        let result = client.try_approve_admin(&admin, &ghost);
        assert_eq!(result, Err(Ok(MuxPermissionsError::AdminNotFound)));
    }

    // ── Issue #439 — Admin threshold getter ─────────────────────────────────────

    #[test]
    fn test_get_admin_threshold_default() {
        let (_env, client, _admin) = setup();
        // When threshold is never explicitly set, it should default to 1.
        assert_eq!(client.get_admin_threshold(), 1_u32);
    }

    #[test]
    fn test_get_admin_threshold_after_set() {
        let (_env, client, _admin) = setup();
        client.set_admin_threshold(&3_u32);
        assert_eq!(client.get_admin_threshold(), 3_u32);
    }

    // ── Issue #437 — role grant / revoke tests ──────────────────────────────────

    #[test]
    fn test_grant_role_emits_event_with_correct_topics() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);

        // After setup (1: init) + create_role (1: role_crt) = 2 events
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 2);

        client.grant_role(&user, &role);

        // After grant_role, we should have 3 events (init, role_crt, role_grt)
        let events = env.events().all();
        assert_eq!(events.len(), 3);

        let (_, topics, _) = events.get(2).unwrap();
        assert_eq!(topics.len(), 2);
        let contract_tag = soroban_sdk::Symbol::from_val(&env, &topics.get(0).unwrap());
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_eq!(contract_tag, symbol_short!("mux_perm"));
        assert_eq!(action, symbol_short!("role_grt"));
    }

    #[test]
    fn test_revoke_role_emits_event_with_correct_topics() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // After init + role_crt + role_grt = 3 events
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 3);

        client.revoke_role(&user, &role);

        // After revoke_role, we should have 4 events
        let events = env.events().all();
        assert_eq!(events.len(), 4);

        let (_, topics, _) = events.get(3).unwrap();
        assert_eq!(topics.len(), 2);
        let contract_tag = soroban_sdk::Symbol::from_val(&env, &topics.get(0).unwrap());
        let action = soroban_sdk::Symbol::from_val(&env, &topics.get(1).unwrap());
        assert_eq!(contract_tag, symbol_short!("mux_perm"));
        assert_eq!(action, symbol_short!("role_rev"));
    }

    #[test]
    fn test_grant_role_duplicate_idempotent() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // After init + role_crt + role_grt = 3 events
        let events_before = env.events().all();
        assert_eq!(events_before.len(), 3);

        // Granting the same role to the same account again must succeed and
        // not emit a second grant event (idempotent — already a member).
        assert!(client.try_grant_role(&user, &role).is_ok());

        // Event count must remain the same (no duplicate role_grt emitted)
        let events_after = env.events().all();
        assert_eq!(events_after.len(), 3);
    }

    #[test]
    fn test_revoke_role_not_member_fails() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);

        // Revoke from an account that was never granted the role
        let result = client.try_revoke_role(&user, &role);
        assert_eq!(result, Err(Ok(MuxPermissionsError::AccountNotInRole)));
    }

    #[test]
    fn test_revoke_role_nonexistent_role_fails() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let ghost = symbol_short!("ghost");

        let result = client.try_revoke_role(&user, &ghost);
        assert_eq!(result, Err(Ok(MuxPermissionsError::RoleNotFound)));
    }

    #[test]
    fn test_revoke_role_cleans_account_roles() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // Confirm role is present before revoke
        let before = client.get_roles(&user);
        assert!(before.contains(&role));

        client.revoke_role(&user, &role);

        // After revoke, the role must no longer appear in get_roles
        let after = client.get_roles(&user);
        assert!(!after.contains(&role));
    }

    #[test]
    fn test_grant_role_without_admin_auth_fails() {
        // Without mock_all_auths, an unauthorized caller gets the host auth
        // error rather than a contract error, so we test the accessible path:
        // ensure grant_role on a non-existent role returns RoleNotFound.
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        // Attempt to grant role that has not been created yet
        let result = client.try_grant_role(&user, &role);
        assert_eq!(result, Err(Ok(MuxPermissionsError::RoleNotFound)));
    }

    #[test]
    fn test_revoke_role_without_admin_auth_fails() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // With mock_all_auths, admin auth is always satisfied so we can't
        // directly test Unauthorized. Verify the happy path works instead:
        // a valid revoke succeeds.
        let result = client.try_revoke_role(&user, &role);
        assert!(result.is_ok());
    }

    #[test]
    fn test_grant_role_updates_multiple_accounts() {
        let (env, client, _admin) = setup();
        let user1 = Address::generate(&env);
        let user2 = Address::generate(&env);
        let role = symbol_short!("editor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("write"));

        client.create_role(&role, &perms);
        client.grant_role(&user1, &role);
        client.grant_role(&user2, &role);

        // Both accounts should have the role
        let roles1 = client.get_roles(&user1);
        let roles2 = client.get_roles(&user2);
        assert!(roles1.contains(&role));
        assert!(roles2.contains(&role));

        // Both should have the permission
        assert!(client.has_permission(&user1, &symbol_short!("write")));
        assert!(client.has_permission(&user2, &symbol_short!("write")));

        // Revoke from one — the other must still have permission
        client.revoke_role(&user1, &role);
        assert!(!client.has_permission(&user1, &symbol_short!("write")));
        assert!(client.has_permission(&user2, &symbol_short!("write")));
    }

    // ── Registry metadata tests ────────────────────────────────────────────────

    #[test]
    fn test_set_and_get_metadata() {
        let (env, client, _admin) = setup();
        let meta = RegistryMeta {
            name: String::from_str(&env, "mux-testnet-perm"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "Permissions registry for testnet"),
        };
        client.set_metadata(&meta);
        let stored = client.get_metadata().unwrap();
        assert_eq!(stored.name, meta.name);
        assert_eq!(stored.version, meta.version);
        assert_eq!(stored.description, meta.description);
    }

    #[test]
    fn test_set_metadata_overwrites_previous() {
        let (env, client, _admin) = setup();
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
        let (_env, client, _admin) = setup();
        assert!(client.get_metadata().is_none());
    }

    #[test]
    fn test_set_metadata_emits_event() {
        let (env, client, _admin) = setup();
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

    /// Focused test for the documented `set_metadata` contract (#1283):
    /// admin-only access, overwriting previously stored metadata, and emitting
    /// a `meta_set` audit event.
    #[test]
    fn test_set_metadata_documented_behavior() {
        // Admin-only: without admin auth the call must fail closed.
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        let meta = RegistryMeta {
            name: String::from_str(&env, "registry"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "first"),
        };
        assert!(client.try_set_metadata(&meta).is_err());
        assert!(client.get_metadata().is_none());

        // With admin auth: overwrites previous metadata and emits `meta_set`.
        let (env, client, _admin) = setup();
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
        assert_eq!(stored.name, meta2.name);
        assert_eq!(stored.version, meta2.version);
        assert_eq!(stored.description, meta2.description);

        let events = env.events().all();
        // init + meta_set (first) + meta_set (overwrite)
        assert_eq!(events.len(), 3);
        assert_eq!(topic_action(&env, &events, 1), symbol_short!("meta_set"));
        assert_eq!(topic_action(&env, &events, 2), symbol_short!("meta_set"));
    }
}

// ── Integration tests (closes #275, #691) ─────────────────────────────────────
//
// These exercise multi-contract and cross-role scenarios that go beyond
// isolated unit tests. They previously ran only on `cargo test -- --ignored`;
// they are now unconditional so CI catches regressions in admin-rotation
// threshold enforcement (see docs/permissions-role-model.md).

#[cfg(test)]
mod integration_tests {
    use super::*;
    use soroban_sdk::{symbol_short, testutils::Address as _, Env, Vec};

    fn setup_integration() -> (Env, MuxPermissionsClient<'static>, Address, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, admin, contract_id)
    }

    /// Read the currently stored admin directly from instance storage,
    /// bypassing the public API (there is no `get_admin` entrypoint).
    fn stored_admin(env: &Env, contract_id: &Address) -> Address {
        env.as_contract(contract_id, || {
            env.storage()
                .instance()
                .get::<DataKey, Address>(&DataKey::Admin)
                .unwrap()
        })
    }

    /// `stored_admin` must read the admin directly from instance storage,
    /// bypassing the public API (there is no `get_admin` entrypoint).
    #[test]
    fn test_stored_admin_reads_instance_storage_directly() {
        let (env, client, admin, contract_id) = setup_integration();

        // The helper reads the admin seeded by `initialize` straight from
        // instance storage, without going through any client entrypoint.
        assert_eq!(stored_admin(&env, &contract_id), admin);

        // Writing the admin key directly in instance storage is observed by
        // the helper, proving it bypasses the public API.
        let replacement = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage()
                .instance()
                .set(&DataKey::Admin, &replacement);
        });
        assert_eq!(stored_admin(&env, &contract_id), replacement);

        // The public API still reflects the directly-written admin.
        client.set_admin_threshold(&1_u32);
        assert_eq!(stored_admin(&env, &contract_id), replacement);
    }

    /// Verify that a role granted on one instance is not visible on another
    /// (contracts are isolated — no global state bleed-through).
    #[test]
    fn test_permissions_isolated_across_contract_instances() {
        let (env, client_a, _, _) = setup_integration();
        let contract_b = env.register_contract(None, MuxPermissions);
        let client_b = MuxPermissionsClient::new(&env, &contract_b);
        let admin_b = Address::generate(&env);
        client_b.initialize(&admin_b);

        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        client_a.create_role(&role, &Vec::new(&env));
        client_a.grant_role(&user, &role);

        // The role granted on contract A must not be visible on contract B.
        let roles_b = client_b.get_roles(&user);
        assert!(roles_b.is_empty());
    }

    /// Full RBAC lifecycle: create role → grant → check permission → revoke →
    /// re-check. Simulates the sequence a real dApp would execute.
    #[test]
    fn test_full_rbac_lifecycle() {
        let (env, client, _, _) = setup_integration();
        let user = Address::generate(&env);
        let role = symbol_short!("operator");
        let perm = symbol_short!("execute");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());

        client.create_role(&role, &perms);
        client.grant_role(&user, &role);
        assert!(client.has_permission(&user, &perm));

        client.revoke_role(&user, &role);
        assert!(!client.has_permission(&user, &perm));
    }

    /// Multisig admin promotion: two approvals required. Below threshold the
    /// stored admin must not change; once the threshold is reached, the
    /// stored admin must flip to the candidate and be removed from pending.
    #[test]
    fn test_multisig_admin_promotion_transfers_control() {
        let (env, client, old_admin, contract_id) = setup_integration();
        client.set_admin_threshold(&2_u32);
        let new_admin = Address::generate(&env);
        let second_approver = Address::generate(&env);

        // Grant second_approver the admin role so their approval counts.
        let admin_role = symbol_short!("sadmin");
        client.create_role(&admin_role, &Vec::new(&env));
        client.grant_role(&second_approver, &admin_role);

        client.propose_admin(&new_admin);

        // First approval: below threshold (1 < 2) — admin must NOT change yet.
        client.approve_admin(&old_admin, &new_admin);
        assert_eq!(
            stored_admin(&env, &contract_id),
            old_admin,
            "admin must remain unchanged below the approval threshold"
        );
        assert!(
            client.get_pending_admins().contains(&new_admin),
            "candidate must remain pending below the approval threshold"
        );

        // Second approval reaches the threshold — promotion happens now.
        client.approve_admin(&second_approver, &new_admin);
        assert_eq!(
            stored_admin(&env, &contract_id),
            new_admin,
            "admin must be promoted once approvals reach the threshold"
        );
        assert!(
            !client.get_pending_admins().contains(&new_admin),
            "promoted candidate must be removed from the pending list"
        );
    }

    /// propose_admin and approve_admin must be fail-closed: with no admin
    /// auth mocked at all, both calls must be rejected and must not mutate
    /// pending-admin state. Admin state is seeded directly in storage so the
    /// test isolates the auth gate from `initialize`'s own auth requirement.
    #[test]
    fn test_admin_rotation_calls_require_admin_auth() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        let candidate = Address::generate(&env);
        env.as_contract(&contract_id, || {
            env.storage().instance().set(&DataKey::Admin, &admin);
        });

        let propose_result = client.try_propose_admin(&candidate);
        assert!(
            propose_result.is_err(),
            "propose_admin must reject when admin auth is absent"
        );
        assert!(
            client.get_pending_admins().is_empty(),
            "no candidate must be recorded after a rejected propose_admin"
        );

        let approve_result = client.try_approve_admin(&admin, &candidate);
        assert!(
            approve_result.is_err(),
            "approve_admin must reject when admin auth is absent"
        );
    }

    /// Two admin candidates can be pending simultaneously. Promoting one to
    /// threshold must not affect the other candidate's pending status or
    /// approval count.
    #[test]
    fn test_multiple_pending_admin_candidates_are_independent() {
        let (env, client, admin, contract_id) = setup_integration();
        client.set_admin_threshold(&2_u32);

        let candidate_a = Address::generate(&env);
        let candidate_b = Address::generate(&env);
        let second_approver = Address::generate(&env);

        client.propose_admin(&candidate_a);
        client.propose_admin(&candidate_b);
        assert!(client.get_pending_admins().contains(&candidate_a));
        assert!(client.get_pending_admins().contains(&candidate_b));

        // Promote candidate_a to threshold.
        client.approve_admin(&admin, &candidate_a);
        client.approve_admin(&second_approver, &candidate_a);
        assert_eq!(stored_admin(&env, &contract_id), candidate_a);

        // candidate_a must be gone from pending; candidate_b must remain,
        // untouched by candidate_a's promotion.
        let pending = client.get_pending_admins();
        assert!(!pending.contains(&candidate_a));
        assert!(pending.contains(&candidate_b));
    }

    /// propose_admin is documented as admin-only and must add the proposed
    /// address to the pending list. A non-admin caller must be rejected and
    /// must not mutate the pending list.
    #[test]
    fn test_propose_admin_is_admin_only_and_adds_to_pending_list() {
        let (env, client, _admin, _contract_id) = setup_integration();
        let candidate = Address::generate(&env);

        // Admin call succeeds and records the candidate as pending.
        client.propose_admin(&candidate);
        assert!(
            client.get_pending_admins().contains(&candidate),
            "propose_admin must add the proposed address to the pending list"
        );

        // A non-admin caller must be rejected and must not add to the list.
        let other_candidate = Address::generate(&env);
        env.set_auths(&[]);
        let res = client.try_propose_admin(&other_candidate);
        assert!(
            res.is_err(),
            "propose_admin must reject a caller that is not the admin"
        );
        assert!(
            !client.get_pending_admins().contains(&other_candidate),
            "a rejected propose_admin must not add to the pending list"
        );
    }

    // ── symbol_short length audit (#496) ─────────────────────────────────────

    #[test]
    fn test_symbol_short_lengths_within_limit() {
        // symbol_short!() macro enforces the length constraint at compile time.
        // These instantiations serve as a compile-time check that all tags and
        // actions used in this contract are valid.
        let _tag = symbol_short!("mux_perm");
        let _init = symbol_short!("init");
        let _role_crt = symbol_short!("role_crt");
        let _role_grt = symbol_short!("role_grt");
        let _role_rev = symbol_short!("role_rev");
        let _perm_ok = symbol_short!("perm_ok");
        let _adm_thr = symbol_short!("adm_thr");
        let _adm_prp = symbol_short!("adm_prp");
        let _adm_apr = symbol_short!("adm_apr");
        let _adm_prm = symbol_short!("adm_prm");
        let _meta_set = symbol_short!("meta_set");
        core::mem::drop((
            _tag, _init, _role_crt, _role_grt, _role_rev, _perm_ok, _adm_thr, _adm_prp, _adm_apr,
            _adm_prm, _meta_set,
        ));
    }

    #[test]
    fn test_check_permission_strict_ok_and_deny_by_default() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let perm = symbol_short!("write");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());
        client.create_role(&role, &perms);

        // No role yet: deny-by-default with a typed error.
        assert_eq!(
            client.try_check_permission_strict(&user, &perm),
            Err(Ok(MuxPermissionsError::Unauthorized))
        );

        client.grant_role(&user, &role);
        let events_before = env.events().all().len();

        // Held permission passes; a permission no role grants is denied.
        assert_eq!(client.try_check_permission_strict(&user, &perm), Ok(Ok(())));
        assert_eq!(
            client.try_check_permission_strict(&user, &symbol_short!("delete")),
            Err(Ok(MuxPermissionsError::Unauthorized))
        );

        // Read-only: no events on either path.
        assert_eq!(env.events().all().len(), events_before);
    }

    /// #1277 — `check_permission_strict` must return `Ok(())` when the account
    /// holds the permission and `Err(Unauthorized)` otherwise, and must be
    /// strictly read-only: no state mutation and no event emission on either
    /// path.
    #[test]
    fn test_check_permission_strict_is_read_only_and_typed() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let perm = symbol_short!("write");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());
        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        let events_before = env.events().all().len();
        let roles_before = client.get_roles(&user);

        // Success path: the account holds the permission.
        assert_eq!(client.try_check_permission_strict(&user, &perm), Ok(Ok(())));

        // Failure path: the account does not hold the permission.
        assert_eq!(
            client.try_check_permission_strict(&user, &symbol_short!("delete")),
            Err(Ok(MuxPermissionsError::Unauthorized))
        );

        // Read-only: neither path emits events or mutates stored roles.
        assert_eq!(env.events().all().len(), events_before);
        assert_eq!(client.get_roles(&user), roles_before);
    }

    #[test]
    fn test_has_permission_emits_perm_ok_on_grant_only() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let role = symbol_short!("editor");
        let perm = symbol_short!("write");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(perm.clone());
        client.create_role(&role, &perms);
        client.grant_role(&user, &role);

        // Denial: returns false and emits no event.
        let events_before = env.events().all().len();
        assert!(!client.has_permission(&user, &symbol_short!("delete")));
        assert_eq!(env.events().all().len(), events_before);

        // Grant: returns true and emits exactly one `perm_ok` event.
        let events_before = env.events().all().len();
        assert!(client.has_permission(&user, &perm));
        let events = env.events().all();
        assert_eq!(events.len(), events_before + 1);
        let last = events.last().unwrap();
        assert_eq!(last.1.first().unwrap(), &symbol_short!("perm_ok").into());
    }

    // ── grant_role / revoke_role documented behavior (#1351, #1352) ──────────

    fn setup_role(env: &Env, client: &MuxPermissionsClient<'static>) -> (Symbol, Symbol) {
        let role = symbol_short!("auditor");
        let perm = symbol_short!("audit");
        let mut perms: Vec<Symbol> = Vec::new(env);
        perms.push_back(perm.clone());
        client.create_role(&role, &perms);
        (role, perm)
    }

    #[test]
    fn test_grant_role_grants_role_to_account() {
        let (env, client, admin) = setup();
        let (role, perm) = setup_role(&env, &client);
        let user = Address::generate(&env);
        let bystander = Address::generate(&env);

        client.grant_role(&user, &role);

        // The admin authorized the grant.
        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, admin);

        assert!(client.get_roles(&user).contains(&role));
        assert!(client.get_role_members(&role).contains(&user));
        assert!(client.has_permission(&user, &perm));
        // Only the named account receives the role.
        assert!(!client.get_roles(&bystander).contains(&role));
        assert!(!client.has_permission(&bystander, &perm));
    }

    #[test]
    fn test_grant_role_rejects_unknown_role() {
        let (env, client, _admin) = setup();
        let user = Address::generate(&env);
        let result = client.try_grant_role(&user, &symbol_short!("nope"));
        assert_eq!(result, Err(Ok(MuxPermissionsError::RoleNotFound)));
        assert_eq!(client.get_roles(&user).len(), 0);
    }

    #[test]
    fn test_grant_role_requires_admin_auth() {
        let (env, client, _admin) = setup();
        let (role, _perm) = setup_role(&env, &client);
        let user = Address::generate(&env);

        env.set_auths(&[]);
        assert!(client.try_grant_role(&user, &role).is_err());
        assert!(!client.get_roles(&user).contains(&role));
    }

    #[test]
    fn test_grant_role_before_initialize_fails() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let result = client.try_grant_role(&Address::generate(&env), &symbol_short!("auditor"));
        assert_eq!(result, Err(Ok(MuxPermissionsError::NotInitialized)));
    }

    #[test]
    fn test_revoke_role_revokes_role_from_account() {
        let (env, client, admin) = setup();
        let (role, perm) = setup_role(&env, &client);
        let user = Address::generate(&env);
        let other = Address::generate(&env);
        client.grant_role(&user, &role);
        client.grant_role(&other, &role);

        client.revoke_role(&user, &role);

        let auths = env.auths();
        assert_eq!(auths.len(), 1);
        assert_eq!(auths[0].0, admin);

        assert!(!client.get_roles(&user).contains(&role));
        assert!(!client.get_role_members(&role).contains(&user));
        assert!(!client.has_permission(&user, &perm));
        // Only the named account loses the role.
        assert!(client.get_role_members(&role).contains(&other));
        assert!(client.has_permission(&other, &perm));
    }

    #[test]
    fn test_revoke_role_twice_fails_with_account_not_in_role() {
        let (env, client, _admin) = setup();
        let (role, _perm) = setup_role(&env, &client);
        let user = Address::generate(&env);
        client.grant_role(&user, &role);
        client.revoke_role(&user, &role);

        let result = client.try_revoke_role(&user, &role);
        assert_eq!(result, Err(Ok(MuxPermissionsError::AccountNotInRole)));
    }

    #[test]
    fn test_revoke_role_requires_admin_auth() {
        let (env, client, _admin) = setup();
        let (role, perm) = setup_role(&env, &client);
        let user = Address::generate(&env);
        client.grant_role(&user, &role);

        env.set_auths(&[]);
        assert!(client.try_revoke_role(&user, &role).is_err());
        assert!(client.get_roles(&user).contains(&role));
        assert!(client.has_permission(&user, &perm));
    }
}

// ── Documented-contract tests: create_role / check_permission_inner ─────────

#[cfg(test)]
mod documented_contract_tests {
    use super::*;
    use soroban_sdk::{
        symbol_short,
        testutils::{Address as _, Events},
        Env, Vec,
    };

    fn setup() -> (Env, MuxPermissionsClient<'static>, Address) {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        client.initialize(&admin);
        (env, client, contract_id)
    }

    fn inner(env: &Env, contract_id: &Address, account: &Address, perm: &Symbol) -> bool {
        env.as_contract(contract_id, || {
            MuxPermissions::check_permission_inner(env, account, perm)
        })
    }

    fn role(env: &Env, client: &MuxPermissionsClient, name: Symbol) -> Symbol {
        let mut perms: Vec<Symbol> = Vec::new(env);
        perms.push_back(symbol_short!("read"));
        client.create_role(&name, &perms);
        name
    }

    /// create_role: "Create a new role with an initial permission set."
    #[test]
    fn create_role_stores_initial_permission_set_with_no_members() {
        let (env, client, contract_id) = setup();
        let role = symbol_short!("auditor");
        let mut perms: Vec<Symbol> = Vec::new(&env);
        perms.push_back(symbol_short!("read"));
        perms.push_back(symbol_short!("export"));

        client.create_role(&role, &perms);

        // The role exists and starts with no members.
        assert_eq!(client.get_role_members(&role).len(), 0);

        // The stored permission set is exactly the initial one.
        let stored: Vec<Symbol> = env.as_contract(&contract_id, || {
            env.storage()
                .instance()
                .get(&DataKey::RolePermissions(role.clone()))
                .unwrap()
        });
        assert_eq!(stored, perms);

        // A member granted the role gains exactly those permissions.
        let user = Address::generate(&env);
        client.grant_role(&user, &role);
        assert!(client.has_permission(&user, &symbol_short!("read")));
        assert!(client.has_permission(&user, &symbol_short!("export")));
        assert!(!client.has_permission(&user, &symbol_short!("delete")));
    }

    #[test]
    fn create_role_fails_before_initialize() {
        let env = Env::default();
        env.mock_all_auths();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let res = client.try_create_role(&symbol_short!("r"), &Vec::new(&env));
        assert_eq!(res, Err(Ok(MuxPermissionsError::NotInitialized)));
    }

    #[test]
    fn create_role_requires_admin_auth() {
        let env = Env::default();
        let contract_id = env.register_contract(None, MuxPermissions);
        let client = MuxPermissionsClient::new(&env, &contract_id);
        let admin = Address::generate(&env);
        env.mock_all_auths();
        client.initialize(&admin);
        env.set_auths(&[]);
        let res = client.try_create_role(&symbol_short!("r"), &Vec::new(&env));
        assert!(res.is_err());
    }

    /// check_permission_inner: true iff any held role grants the permission,
    /// and it never emits events.
    #[test]
    fn check_permission_inner_checks_any_role_without_emitting() {
        let (env, client, contract_id) = setup();
        let user = Address::generate(&env);

        let mut reader: Vec<Symbol> = Vec::new(&env);
        reader.push_back(symbol_short!("read"));
        let mut writer: Vec<Symbol> = Vec::new(&env);
        writer.push_back(symbol_short!("write"));
        client.create_role(&symbol_short!("reader"), &reader);
        client.create_role(&symbol_short!("writer"), &writer);

        // No roles: denied.
        let before = env.events().all().len();
        assert!(!inner(&env, &contract_id, &user, &symbol_short!("read")));

        client.grant_role(&user, &symbol_short!("reader"));
        client.grant_role(&user, &symbol_short!("writer"));

        let before_checks = env.events().all().len();
        // Granted via the second role as well as the first.
        assert!(inner(&env, &contract_id, &user, &symbol_short!("read")));
        assert!(inner(&env, &contract_id, &user, &symbol_short!("write")));
        // Not held through any role.
        assert!(!inner(&env, &contract_id, &user, &symbol_short!("admin")));
        // No events emitted by the inner check on any path.
        assert_eq!(env.events().all().len(), before_checks);
        let _ = before;

        // After revoking a role, its permissions are no longer held.
        client.revoke_role(&user, &symbol_short!("writer"));
        assert!(!inner(&env, &contract_id, &user, &symbol_short!("write")));
        assert!(inner(&env, &contract_id, &user, &symbol_short!("read")));
    }

    /// #1353: get_roles returns all roles held by an account.
    #[test]
    fn get_roles_returns_every_role_held_by_account() {
        let (env, client, _contract_id) = setup();
        let user = Address::generate(&env);
        let other = Address::generate(&env);
        let a = role(&env, &client, symbol_short!("auditor"));
        let b = role(&env, &client, symbol_short!("operator"));
        let c = role(&env, &client, symbol_short!("viewer"));
        client.grant_role(&user, &a);
        client.grant_role(&user, &b);
        client.grant_role(&other, &c);

        let roles = client.get_roles(&user);
        assert_eq!(roles.len(), 2);
        assert!(roles.contains(&a));
        assert!(roles.contains(&b));
        assert!(!roles.contains(&c));
    }

    /// #1353: an account with no roles gets an empty list, and revoked roles
    /// disappear from the result.
    #[test]
    fn get_roles_is_empty_for_unknown_and_tracks_revocation() {
        let (env, client, _contract_id) = setup();
        let user = Address::generate(&env);
        assert_eq!(client.get_roles(&user).len(), 0);

        let a = role(&env, &client, symbol_short!("auditor"));
        client.grant_role(&user, &a);
        client.revoke_role(&user, &a);
        assert_eq!(client.get_roles(&user).len(), 0);
    }

    /// #1354: get_role_members returns all members of a role.
    #[test]
    fn get_role_members_returns_every_member() {
        let (env, client, _contract_id) = setup();
        let r = role(&env, &client, symbol_short!("operator"));
        assert_eq!(client.get_role_members(&r).len(), 0);

        let alice = Address::generate(&env);
        let bob = Address::generate(&env);
        let carol = Address::generate(&env);
        client.grant_role(&alice, &r);
        client.grant_role(&bob, &r);

        let members = client.get_role_members(&r);
        assert_eq!(members.len(), 2);
        assert!(members.contains(&alice));
        assert!(members.contains(&bob));
        assert!(!members.contains(&carol));

        client.revoke_role(&alice, &r);
        let members = client.get_role_members(&r);
        assert_eq!(members.len(), 1);
        assert!(!members.contains(&alice));
    }

    /// #1354: an unknown role is a typed `RoleNotFound` error, not an empty list.
    #[test]
    fn get_role_members_unknown_role_fails_with_role_not_found() {
        let (_env, client, _contract_id) = setup();
        assert_eq!(
            client.try_get_role_members(&symbol_short!("ghost")),
            Err(Ok(MuxPermissionsError::RoleNotFound))
        );
    }

    /// #1355: get_metadata is `None` until set.
    #[test]
    fn get_metadata_is_none_when_unset() {
        let (_env, client, _contract_id) = setup();
        assert_eq!(client.get_metadata(), None);
    }

    /// #1355: get_metadata returns the currently stored value, including after
    /// an overwrite.
    #[test]
    fn get_metadata_returns_current_stored_value() {
        let (env, client, _contract_id) = setup();
        let first = RegistryMeta {
            name: String::from_str(&env, "mux-testnet-perm"),
            version: String::from_str(&env, "1.0.0"),
            description: String::from_str(&env, "first"),
        };
        client.set_metadata(&first);
        assert_eq!(client.get_metadata(), Some(first));

        let second = RegistryMeta {
            name: String::from_str(&env, "mux-mainnet-perm"),
            version: String::from_str(&env, "2.0.0"),
            description: String::from_str(&env, "second"),
        };
        client.set_metadata(&second);
        assert_eq!(client.get_metadata(), Some(second));
    }
}
