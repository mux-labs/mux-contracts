# Changelog

## Unreleased

### Added

- **mux-permissions**: Focused test pinning `check_permission_strict` documented behavior (`Ok(())` on held permission, `Unauthorized` otherwise, no state mutation or events).
- **mux-permissions**: Focused `initialize` test pinning documented behavior (admin persisted, admin-gated calls work, re-init rejected).
- **bindings**: Focused `getOwner` test pinning simulation-only reads (no fee, no signing, throwaway source) and loud failure on empty/malformed owner values.
- **mux-registry**: `TooManyContracts` error and 128-contract cap enforced in `register()`.
- **mux-registry**: `check_version(name, expected)` read-only query that returns `bool` without mutating storage.
- **mux-registry**: `register_with_metadata(name, version, description, author)` and `get_metadata(name)` for contract metadata.
- **mux-registry**: Audit events tagged `mux_reg` (`init`, `reg`, `regmeta`).
- **mux-registry**: Rust tests for non-admin rejection, 128-cap, `check_version` no-mutation, and `register_with_metadata`.
- **mux-registry**: Rust test pinning `upgrade` behavior: admin auth, instance TTL extension, no audit event, and `NotInitialized` when uninitialized.
- **mux-registry**: Focused test pinning `require_admin` documented behavior (`NotInitialized` when uninitialized, `Unauthorized` when the stored admin has not authorized, stored admin returned otherwise).
- **mux-recovery**: New contract with timelocked recovery lifecycle, guardian management, and quorum threshold.
- **mux-recovery**: Rust tests for `cancel_recovery`, guardian add/remove, and `set_quorum_threshold` rejection above guardian count.
- **mux-batcher**: Admin-configurable `FEE_PER_OP` via `set_fee_per_op(fee: u32)` and public `fee_per_op()` query.
- **mux-batcher**: `estimate_fees(op_count)` entrypoint reading the stored fee with fallback to the compile-time default (100 stroops).
- **mux-batcher**: Rust tests for default fee fallback, admin update, and non-admin rejection.
- **bindings**: Type-level test asserting `MuxContractIds` and `DEFAULT_ADDRESSES` share the same key set.
- **mux-batcher**: Focused test pinning `set_registry_metadata` documented behavior (`NotInitialized`, single write, `MetadataAlreadySet`).
- **mux-policy**: Focused `require_admin` test asserting `NotInitialized` when no admin is stored and rejection when the stored admin has not authorized the call.
- **mux-account**: Focused `execute` test asserting checks-effects-interactions ordering (up-front spend check with no storage write, target invoked before the debit is persisted, debit written after the call returns).
- **mux-delegation**: Focused `link_contract_id` tests pinning write-once self-registration, inline `admin.require_auth()` independent of `DataKey::Admin`, no stored authorizer, and `ContractIdAlreadySet` on repeat.
- **mux-batcher**: Focused test pinning `initialize` documented behavior (`upgrade` returns `NotInitialized` when uninitialized, batching works without an admin).
- **mux-spending-policy**: Focused `get_policy` test pinning documented behavior (returns the spend limit for an account/asset pair, `PolicyNotFound` for other pairs).
- **mux-permissions**: Focused `propose_admin` test pinning admin-only auth and pending-list addition.
- **mux-permissions**: Focused test pinning `set_metadata` documented behavior (admin-only, overwrite, `meta_set` event).
- **mux-permissions**: Focused `get_pending_admins` test asserting it returns all pending admin candidates (empty when none, all proposed candidates otherwise).
- **mux-account**: Rust tests pinning `compute_spend_update` to its documented behavior (limit validation, no storage writes, period rollover, overflow path).
- **mux-account**: Rust tests pinning `set_spend_limit` documented behavior (per-asset limit recorded, zero period rejected with `InvalidPeriod`).
- **examples**: `examples/authorize-flow.test.ts` exercises the documented end-to-end authorization flow, including the fail-closed path after session-key revocation (#1254).
- **examples**: `examples/session-key-usage.test.ts` holds `executeSponsored` to its documented behavior: the relayer pays the fee while the session key still authorizes, sponsorship never widens scope, and a rejected sponsored call fails closed (#1255).
- **examples**: `examples/session-key-usage.test.ts` holds `readNonce` to its documented behavior: it returns the account's current transaction nonce (the value execution entrypoints require and advance by one) and fails closed when the simulation returns no value (#1273).
- **bindings**: Tests pinning `initializeAccount` to its documented behavior (owner keypair is the caller and owner, guardians forwarded).
- **mux-permissions**: Test pinning `stored_admin` to read the admin directly from instance storage.
- **mux-wallet-registry**: Rust tests pinning `get_wallet` to return the registered address and `WalletNotFound` for unknown names.
- **mux-wallet-registry**: Rust test pinning `initialize` to record the owner, require owner auth, and return `AlreadyInitialized` on a second call.
- **mux-wallet-registry**: Rust tests pinning `require_owner` to its documented behavior (stored owner auth, `NotInitialized` when uninitialized).
- **mux-wallet-registry**: Rust tests pinning `get_metadata` behavior (metadata returned for `register_wallet_with_metadata`, `WalletNotFound` for `register_wallet`-only and unregistered names).
- **mux-wallet-registry**: Rust tests pinning `list_wallets` behavior (empty `Vec` when uninitialised or when no wallets are registered, no authorisation required).
- **mux-spending-policy**: Rust test pinning `initialize` behavior (stores the admin address that may manage policies).
- **mux-account-factory**: Rust test covering `initialize` (records admin, optional for deploys, `AlreadyInitialized` on second call).
- **mux-policy**: Rust tests pinning `set_daily_limit` documented behavior (`day_ledgers`, optional `registry_id`, `lmt_set` event, `TooManyWallets` cap).
- **mux-policy**: Rust tests pinning `reset_daily_counter` documented behavior (admin-only, clears `spent`, fresh window, `LimitNotFound`).
All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/),
and this project adheres to [Semantic Versioning](https://semver.org/).

## [Unreleased]

### ⚠️ BREAKING CHANGES
- BREAKING CHANGE: ABI changes now require the [ABI breaking-change checklist](docs/abi-breaking-change-checklist.md), explicit migration/rollback notes, generated binding review, and `BREAKING_CHANGE_ACK=1` before release or deployment.

### Fixed
- Aligned vulnerability disclosure SLA in `SECURITY.md` and `.well-known/security.txt`, adding explicit response timeline targets, severity classification matrix, and correcting the RFC 9116 Policy URI to `SECURITY.md` (#861)
- The delegate expiry field was spelled `expiry_ledger` in the shared JSON test vectors and `expiryLedger` in the TypeScript bindings, while the contract takes `expires_at: u64` — a Unix timestamp, not a ledger sequence. `MuxAccountClient.setDelegate` also encoded it as a `u32`. Renamed to `expires_at` / `expiresAt: bigint` and corrected the encoding to `u64`, with `tests/expiry_naming.rs` guarding every surface (#586)

- `mux-account` initialized `DataKey::Nonce` to 0 and never read or incremented it, leaving the account with no replay or ordering semantics of its own; `execute`, `execute_with_session`, and `execute_with_session_sponsored` now take an explicit `nonce: u64` that must equal the stored counter (`InvalidNonce` otherwise) and advance it by one, and the new `nonce()` read entrypoint exposes the expected value. The counter advances only after every other check passes, so a rejected call does not burn a nonce (#585)
- `docs/authorize-flow-example.md` labelled session-key auth as `TODO: not yet enforced` and `docs/entrypoint-matrix.md` carried a stale duplicate `execute_with_session` row contradicting the row above it; both now document the enforced `session_key.require_auth()` + scope check, and the sponsored relayer path (#584)
- `mux-spending-policy::set_policy` accepted `period_ledgers == 0`, which would create a policy with a non-advancing period window and made the `InvalidPeriod` error variant unreachable; it now rejects zero periods with `InvalidPeriod` after the admin auth gate (fail-closed: auth before validation), matching `mux-account::set_spend_limit` and `mux-policy::set_daily_limit`
- `docs/threat-model.md` only covered `mux-account`, `mux-batcher`, and `mux-permissions`; expanded to all 10 production contracts with per-contract threats, controls, trust boundaries, and residual risks
- `mux-account` `execute_with_session` stored session-key `scopes` but never enforced them; empty-scope session keys were accepted fail-open and are now rejected with `EmptyScopes` (fail-closed)
- Negative auth-rejection tests in `mux-policy`, `mux-registry`, and `mux-wallet-registry` used `mock_all_auths()` as a restorable guard, but in soroban-sdk 21 it is a permanent switch — the tests could never reject; rewrote them to seed state via `env.as_contract` so `require_auth` actually rejects
- `mux-recovery` integration test `admin_approve` and unit test `test_initialize_emits_init_event` were not updated for the quorum-threshold `initialize` signature
- `mux-recovery` unit tests still called `initialize` with the pre-quorum 2-arg signature; fixed to pass `quorum_threshold`
- `CONTRIBUTING.md` example called a nonexistent `is_session_key_valid` entrypoint; replaced with a real `register_session_key` + `execute_with_session` example (#700)
- `.github/workflows/deploy.yml` set the `DEPLOYER_SECRET_KEY` env var but `scripts/deploy.sh` reads `DEPLOYER_PRIVATE_KEY`, so the deploy workflow always ran with an unset key; renamed for consistency across the workflow and all deployer-key docs (#702)
- `docs/architecture-overview.md` was missing `mux-policy` and `mux-spending-policy` from the contract list and diagram; added both and marked `Somzilla.md` as a non-canonical scratch note (#701)
- `parseBatcherEvent` rejected account (`G…`) callers, rejected the bare-scalar `init` / `bat_abort` payloads the contract actually emits, and accepted any string as a `u32`; it now shares the strict decoder's validation and still returns `null` on failure (#793)

### Added
- Fail-closed release profile verification in CI (#780): `scripts/check-release-profile.sh` asserts every `[profile.release]` invariant from `docs/release-profile-verification.md`, rejects per-package release overrides, and checks release WASMs carry no `.debug_*` sections. `ci.yml` and `deploy.yml` run it before and after a `RUSTFLAGS="-D warnings"` release build, and CI uploads WASM artifacts only when every gate passes. Self-tests in `scripts/test-check-release-profile.sh`; `make check-release-profile` runs it locally
- Strict batcher event bindings (#793): `decodeBatcherEvent` / `decodeBatcherEvents` throw typed `BatcherEventDecodeError`s (`NotBatcherEvent`, `MalformedTopics`, `UnknownAction`, `MalformedPayload`, `InvalidAddress`, `InvalidU32`, `MissingTxHash`, `InvalidTxHash`) for malformed event logs and attach `txHash`, `correlationId`, `eventId`, `ledger`, and `contractId`; `correlateBatcherEvents` groups a stream by batch invocation
- `docs/sdk-bump-playbook.md` — Soroban SDK bump playbook establishing mandatory upgrade procedures, version compatibility matrix, release WASM verification, and rollback strategy (#852)
- `ops/README.md` — Comprehensive operations runbook index linking all deployment checklists, key rotations, upgrade patterns, rollbacks, and incident response procedures (#851)
- `docs/pause-freeze-decision.md` — Architectural Decision Record (ADR) on per-account self-custodial circuit breaker (`pause`/`unpause`) and deliberate rejection of global freeze backdoors (#845)
- Documented §4.14 Emergency Pause and Freeze threats (T-50…T-52) and security controls in `docs/threat-model.md` (#845)
- `tests/expiry_naming.rs` — regression test asserting the contract, docs, JSON fixtures, and TypeScript bindings all name the delegate expiry field `expires_at` and encode it as a `u64` timestamp (#586)
- `tests/session_auth_doc_coverage.rs` — regression test asserting `docs/entrypoint-matrix.md` and `docs/authorize-flow-example.md` carry no unresolved TODO, describe the real session-key auth rule, list no duplicate `mux-account` rows, and document every public `mux-account` entrypoint (#584)
- `mux-account` `execute_with_session` now executes: it takes `(session_key, target, function, args)`, matches `function` against the session key's granted `scopes` fail-closed (`ScopeNotGranted`), dispatches to `target` while the reentrancy guard is held, and forwards the return value — closing the AA Phase 2 milestone (#583)
- `mux-account` relayer sponsorship — `set_sponsor` / `is_sponsor` owner-managed allowlist and `execute_with_session_sponsored`, which requires both sponsor and session-key authorization and rejects un-allowlisted relayers with `SponsorNotAuthorized` (#583)
- `docs/relayer-integration.md` and `examples/session-key-usage.ts` — relayer network documentation and a frontend session-key integration example (#583)
- `tests/threat_model_coverage.rs` — regression test verifying every production contract crate (all 10 WASM-shipping `contracts/mux-*` crates) is covered in `docs/threat-model.md`, wired into CI via `scripts/check-threat-model-coverage.sh`
- `scripts/check-doc-examples.sh` — CI guard verifying `CONTRIBUTING.md` example code only calls entrypoints that exist (#700)
- `scripts/check-architecture-docs.sh` — CI guard verifying every contract crate is listed in `docs/architecture-overview.md` (#701)
- `scripts/check-deploy-secret-name.sh` — CI guard verifying the deploy workflow's secret env var name matches what `scripts/deploy.sh` reads (#702)
- `scripts/check-changelog-release-artifacts.sh` — CI guard verifying every tagged release lists WASM hashes and the bindings package version (#699)
- `### Release Artifacts` requirement added to `.github/CHANGELOG_TEMPLATE.md`: tagged releases must list contract WASM SHA-256 hashes and the bindings package version together (#699)
- CI/CD key-handling guidance (GitHub Environments scoping, mandatory post-deploy rotation) added to `docs/deployer-key-requirements.md` (#702)
- Contract PR guidelines section in `CONTRIBUTING.md` covering `no_std` safety, error enum conventions, storage bounds, TTL management, unit tests, and a pre-review checklist (#489, #490, #503, #504)
- `SECURITY.md` with vulnerability disclosure policy, scope, safe-harbor guidelines, and response timeline (#490)
- Complete contract index in `contracts/README.md` covering all 10 contract crates (#503)
- `docs/bindings-error-mapping.md` documenting how Rust error enums map to TS unions and HTTP status codes (#504)
- All 10 contract error enums documented in `docs/error_codes.md` (previously only 5 were listed; added mux-delegation, mux-policy, mux-recovery, mux-spending-policy, mux-wallet-registry) (#504)
- `scripts/check-changelog.sh` — CI automation script validating Keep a Changelog structure and section hygiene (#818)
- Factory → Account → Policy integration flow documentation and roadmap criteria (#817)
- Deployer key rotation log template entry and checklist validation (#819)
- TypeScript bindings npm scripts for `typecheck` and test linting coverage in CI (#820)

### Changed
- Upgraded migration notes for `mux-account` in `docs/account-upgrade-migration.md` and inline module docs
- `RegistryMeta` struct (`name`, `version`, `description`) and `DataKey::Metadata` storage key for `mux-account`
- `set_metadata()` and `get_metadata()` contract functions on `mux-account` (owner-only write, public read)
- Negative-path unit tests for `mux-account-factory`: exact error assertions for `InvalidAccount` and `TooManyAccounts`, `MetadataNotFound` after deploy without metadata, wrong-owner metadata lookup, and unauthorized deploy without auth
- `WalletMetadata` struct (`label`, `description`) for `mux-wallet-registry` contract (#318)
- `register_wallet_with_metadata()` and `get_metadata()` contract functions in `mux-wallet-registry` (#318)
- `registerWalletWithMetadata()` and `getMetadata()` methods on `MuxWalletRegistryClient` TS binding (#318)
- `WalletMetadata` and `MuxWalletRegistryError` TypeScript types exported from the binding (#318, #319)
- `WalletNotFound` mapped to HTTP 404 in `ERROR_HTTP_MAP`; `MuxWalletRegistryError` added to the `ContractError` union (#319)
- Wallet registry error codes documented in `docs/error_codes.md` (#319)
- Integration test stub for `mux-wallet-registry` in `bindings/__tests__/wallet-registry.test.ts` (#320)
- All five `MuxBatcherError` variants (`EmptyBatch`, `BatchTooLarge`, `RequiredOperationFailed`, `Unauthorized`, `ReentrancyDetected`) documented with numeric codes and HTTP mappings in `docs/error_codes.md` (#244)
- Integration test stubs for batcher error cases (`BatchTooLarge`, `RequiredOperationFailed`, `Unauthorized`) added to `bindings/__tests__/batch-integration.test.ts` (#245)
- `mux-account-factory` deploy / simulate paths share `load_accounts_under_cap` so the per-owner Accounts vec stays bounded at 64
- Documented factory Accounts cap in `docs/storage-griefing.md` and `docs/abi_reference.md`
