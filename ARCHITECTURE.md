# cap84-treasury architecture

A multi-tenant sub-account treasury that gives every depositor their own `W...`
address while holding one on-chain token balance per asset, built on Stellar
Protocol 30 (CAP-0084 `MuxedContract`) and `soroban-sdk 30.0.0`.

## 1. The primitive: `W...` = contract + `u64`

CAP-0084 adds a muxed *contract* address alongside the SEP-23 muxed *account*
address (`M...`):

* **Strkey encoding (`W...`, 69 characters)**: version byte `22 << 3` (`0xb0`),
  40-byte payload `contract_id (32 bytes) || id (8-byte big-endian u64)`, and
  2-byte little-endian CRC-16/XMODEM checksum (`packages/sdk/src/strkey.ts`,
  cross-pinned against the Soroban host in
  `contracts/treasury/src/test/strkey_vectors.rs`).
* **Soroban XDR wire encoding (`ScVal::Address`)**: `ScValType::Address (18)`
  followed by `ScAddressType::MuxedContract (5)` and `MuxedContract { id: u64,
  contract_id: Hash }` — note that XDR places the big-endian `u64` routing id
  *before* the 32-byte `contract_id`, the reverse of strkey payload order
  (`packages/sdk/src/xdr.ts`, cross-pinned byte-for-byte against
  `soroban-sdk 30.0.0` in `contracts/treasury/src/test/xdr_vectors.rs`).

In Soroban contract code the type is `MuxedAddress`:

* `.address()` returns the underlying `C...` or `G...` `Address` used for
  authorisation and persistent storage keys;
* `.id()` returns `Option<u64>` for event attribution and routing;
* `MuxedAddress` itself cannot be used directly as a storage key, so on-chain
  records key sub-accounts by `u64` and normalize outbound allowlist targets
  into `PayoutTarget { address: Address, muxed_id: Option<u64> }`.

SEP-41 `transfer(from, to: MuxedAddress, amount)` copies `to.id()` into the
`to_muxed_id` entry of the token's `transfer` event data map. A transfer to
`W(treasury, 42)` therefore moves tokens to the treasury contract address and
records that the inflow belongs to sub-account `42`.

## 2. Components

```
contracts/treasury   Soroban contract (Rust, #![no_std], wasm32v1-none)
packages/sdk         @cap84-treasury/sdk: strkey, Protocol 30 XDR, ABI, events, reconciliation & transactions
services/indexer     Soroban RPC event poller & relational ledger store (workspace target)
apps/web             React/Vite dashboard & wallet transaction builder (workspace target)
```

Dependencies point strictly downward: `apps/web` and `services/indexer` consume
`@cap84-treasury/sdk`; the SDK's codec, XDR, event, and reconciliation modules
depend only on standard TypeScript and `node:` built-ins; the contract has zero
off-chain coupling. Cross-language parity between Rust error codes, event
schemas, storage capacity constants, strkey vectors, and XDR wire bytes is
enforced automatically in `packages/sdk/test/contract_parity.test.ts` and
`packages/sdk/test/xdr.test.ts`.

The transaction module uses `@stellar/stellar-sdk` 17.5.0 for unsigned Soroban envelopes
and RPC simulation assembly. `TreasuryClient` constructs typed operations for interactive
and direct deposits, withdrawals, internal transfers, receipt attribution and splits.
`buildTreasuryTransaction` takes the current account sequence and explicit network
passphrase. `simulateTreasuryTransaction` returns `ready`, `rejected` or `restore_required`
with the RPC result. A ready transaction includes simulated resource fees, footprint and
authorization entries, and can be passed to an external signer. Signing and submission
are the caller’s responsibility. The SDK tests round-trip transaction XDR and exercise
all three simulation outcomes with deterministic RPC responses.

## 3. Treasury contract

### Storage layout

| Key | Tier | Value & purpose |
| --- | --- | --- |
| `Admin`, `PendingAdmin`, `Paused`, `AllowlistEnabled`, `NextAccountId` | instance | control plane, global token allowlist flag, sequential id allocator |
| `Account(id)` | persistent | `{ owner, operator, label, status, payout_allowlist_enabled, active_token_count, opened_at_ledger }` |
| `OwnerAccounts(owner)` | persistent | `Vec<u64>` of sub-accounts owned by `owner` (`<= MAX_ACCOUNTS_PER_OWNER = 256`) |
| `PayoutDestinations(id)` | persistent | `Vec<PayoutTarget>` of owner-approved `(address, muxed_id)` beneficiaries (`<= MAX_PAYOUT_DESTINATIONS = 32`) |
| `OperatorSpendLimit(id, token)` | persistent | optional per-operation spend ceiling for delegated `operator` calls in `token` |
| `Balance(id, token)` | persistent | internal ledger balance owed to sub-account `id` in `token` |
| `Liability(token)` | persistent | exact sum of `Balance(_, token)` across all sub-accounts |
| `TokenConfig(token)` | persistent | `{ allowed, min_deposit, max_deposit }` admission policy |
| `TrackedTokens` | persistent | `Vec<Address>` of configured or credited SEP-41 tokens (`<= MAX_TRACKED_TOKENS = 64`) |
| `AttributionReceipt(ref)` | persistent | `{ account_id, token, amount, attributed_at_ledger }` keyed by `BytesN<32>` external transfer digest |
| `SplitRule(id)` | persistent | owner-defined recipient weights and optional fee for internal settlement |
| `SweepLimit(token)` | persistent | additional admin-configured per-operation recovery ceiling (`0` means uncapped) |

Persistent entries extend TTL on every read and write (150-day threshold,
180-day target); instance storage extends on every state-changing call (30-day
threshold, 60-day target).

### Sub-account lifecycle, delegation & outbound custody controls

Every registered sub-account starts `Active` with `active_token_count = 0` and
`payout_allowlist_enabled = false`:

* **Labels**: optional `1..=64` byte printable-ASCII string without leading or
  trailing spaces (`open_account_labeled`, `set_account_label`).
* **Delegated operator & per-token spend limits**: an `owner` may appoint one
  operational hot key via `set_operator(id, Some(operator))` and cap its
  per-operation spend in any token via `set_operator_spend_limit(id, token,
  max_per_op)` (`0` disables the ceiling). The cap applies to `withdraw_as`,
  the cumulative total of `withdraw_batch`, `transfer_internal`, and gross `execute_split` whenever
  invoked by the operator; cold `owner` calls are uncapped.
* **Rolling outflow budgets**: `set_outflow_budget(id, token, window_ledgers,
  max_amount)` caps how much of a token can leave the treasury from one
  sub-account per fixed window (up to 30 days of ledgers; `max_amount = 0`
  clears it). Unlike the operator cap it binds the owner too, and covers
  `withdraw`, `withdraw_as` and the total of `withdraw_batch`; internal `W...`
  settlements and splits never leave the contract and are exempt. The window
  opens at the first payout after the previous one lapsed. Inspect with
  `outflow_budget` and `outflow_remaining`.
* **Memo-pinned outbound payout allowlist**: enabling
  `set_payout_allowlist_enabled(id, true)` restricts `withdraw`, `withdraw_as`,
  `withdraw_batch`, `transfer_internal`, and `execute_split` to exact `(address, muxed_id)`
  pairs registered via `add_payout_destination`. Pinning `muxed_id` prevents a
  compromised hot operator from substituting an attacker's customer memo on a
  shared custodial `M...` exchange or external `W...` treasury address.
* **Ownership handover & closure hygiene**: `transfer_account` and
  `close_account` automatically revoke any delegated `operator`, disable
  `payout_allowlist_enabled`, and clear payout destinations and split rules so a previous
  owner's hot key or beneficiary list can never carry over.
* **Lifecycle states (`AccountStatus`)**:
  * `Active (0)`: accepts deposits, attributions, internal transfers,
    withdrawals, and owner metadata/custody mutations.
  * `Frozen (1)`: admin quarantine (`freeze_account` / `unfreeze_account`,
    callable even while globally paused). Blocks `deposit`, `deposit_batch`,
    all withdrawal paths, `transfer_internal`, and all owner mutations, while
    still permitting admin attribution so already-landed direct SEP-41 `W...`
    transfers reconcile onto the frozen sub-account's ledger.
  * `Closed (2)`: terminal owner retirement (`close_account`), permitted only
    when `active_token_count == 0` across every token.

### Programmable splits and recovery limits

An active account owner may configure a split using `set_split_rule`. Each
recipient is a distinct active sub-account within this treasury. The ordinary
shares and optional fee must total 10,000 basis points, with at most 32 total
legs and a fee ceiling of 1,000 basis points (10%). `quote_split` previews the
allocations for a positive gross amount. The fee and all ordinary shares except
the final one round down in smallest token units; the final ordinary recipient
receives the remainder. Zero allocations are returned but cause no ledger writes.
`execute_split` authenticates the owner or delegated operator, enforces pause,
recipient lifecycle, the gross operator cap and the memo-pinned allowlist before
moving any balances. Each funded leg emits `internal_transferred`; total token
holdings and liabilities remain unchanged. The rule is explicitly executed by
the caller and is cleared when source ownership changes or the account closes.

The admin can configure an additional per-token `set_sweep_limit` (zero disables
the cap), including during incident pause. A sweep still requires an unpaused
treasury and cannot exceed unattributed funds.

### System invariants

1. **Solvency.** `token.balance(treasury) >= Liability(token)` for every token
   unless the token contract itself removed funds (clawback). `unattributed`
   and `token_snapshot` expose `held - liability`; `sweep_unattributed` is
   bounded by `unattributed(token)` and re-verifies post-transfer remaining
   balance so sub-account liabilities can never be swept.
2. **Conservation.** `Liability(token) == sum over ids of Balance(id, token)`.
   External inflows/outflows use `storage::credit` / `storage::debit`; internal
   `W...` settlements use `storage::transfer_book`, conserving `Liability` with
   zero external token calls.
3. **Exact active-token counter.** `account.active_token_count` equals the exact
   count of tokens with `Balance(id, token) > 0`, maintained on `0 <-> >0`
   crossings in `credit`, `debit`, and `transfer_book`.
4. **Token isolation.** Balances, liabilities, operator caps, and admission
   policies are keyed per token address; delisting a token blocks new
   interactive deposits without trapping existing balances.
5. **Credit equals receipt.** `deposit` and `deposit_batch` verify exact
   treasury balance deltas around every SEP-41 transfer (`TransferMismatch` on
   fee-on-transfer discrepancies).
6. **Effects before interactions.** `withdraw` and `withdraw_batch` validate all
   payout allowlist rules and debit the full ledger balance before invoking any
   external token contract.
7. **At-most-once reference attribution.** `attribute_with_ref` and
   `attribute_batch_with_ref` reject all-zero digests (`ZeroAttributionRef`) and
   record a persistent `AttributionReceipt(BytesN<32>)`, rejecting replays both
   within a batch and across ledgers (`DuplicateAttributionRef`).

### Entry points

| Category | Entry points |
| --- | --- |
| Registry & lifecycle | `open_account`, `open_account_labeled`, `transfer_account`, `set_account_label`, `set_operator`, `freeze_account`, `unfreeze_account`, `close_account`, `account`, `account_count`, `owner_accounts`, `accounts_page` |
| Outbound custody controls | `set_payout_allowlist_enabled`, `add_payout_destination`, `remove_payout_destination`, `clear_payout_destinations`, `is_payout_allowlist_enabled`, `payout_destinations`, `is_payout_destination_allowed`, `set_operator_spend_limit`, `operator_spend_limit`, `set_outflow_budget`, `outflow_budget`, `outflow_remaining` |
| Deposits & settlements | `deposit`, `deposit_batch`, `withdraw`, `withdraw_as`, `withdraw_batch`, `transfer_internal` |
| Programmable split | `set_split_rule`, `split_rule`, `quote_split`, `execute_split` |
| Direct-transfer reconciliation | `attribute`, `attribute_batch`, `attribute_with_ref`, `attribute_batch_with_ref`, `is_ref_attributed`, `attribution_receipt`, `sweep_unattributed`, `set_sweep_limit`, `sweep_limit` |
| Solvency & token policy | `balance_of`, `balances_of`, `liability`, `unattributed`, `tracked_tokens`, `token_snapshot`, `token_snapshots`, `is_allowlist_enabled`, `set_allowlist_enabled`, `token_config`, `configure_token`, `remove_token_config` |
| Control plane | `admin`, `pending_admin`, `is_paused`, `pause`, `unpause`, `propose_admin`, `accept_admin` |

### Two ways funds arrive & how reconciliation avoids double-crediting

1. **Interactive `deposit` / `deposit_batch`** (atomic): the treasury validates
   the `W...` routing id and token policy, pulls funds with the `W...`
   destination intact (so the SEP-41 token also emits `transfer` with
   `to_muxed_id`), verifies exact balance receipt, credits the sub-account, and
   emits `Deposited` in the same transaction.
2. **Direct SEP-41 transfer to a `W...`** (exchanges, wallets, external
   contracts): no treasury code executes during the transfer, so the funds sit
   in `unattributed(token)`. Off-chain, `planTransactionReconciliation` in
   `@cap84-treasury/sdk` pairs any in-transaction `Deposited` events 1-to-1
   with their SEP-41 `transfer` events, derives a domain-separated SHA-256
   `BytesN<32>` `external_ref` (`cap84-treasury:sep41-attribution:v1`) for
   remaining direct `W...` transfers, and batches them via
   `chunkAttributionBatches` into `attribute_batch_with_ref` calls—while
   diverting unmuxed, `id = 0`, closed, or unknown-account transfers for
   `sweep_unattributed` recovery.

### Error codes (`1..=39`)

`contracts/treasury/src/errors.rs` defines the immutable numeric ABI mirrored
in `packages/sdk/src/abi.ts`:
`1 NotMuxed`, `2 WrongTreasury`, `3 UnknownAccount`, `4 InvalidAmount`,
`5 InsufficientBalance`, `6 Paused`, `7 NotPendingAdmin`, `8 TransferMismatch`,
`9 InsufficientUnattributed`, `10 IdSpaceExhausted`, `11 SameOwner`,
`12 AccountFrozen`, `13 AccountClosed`, `14 NonZeroBalance`, `15 InvalidLabel`,
`16 NotAuthorized`, `17 InvalidOperator`, `18 OwnerAccountLimit`,
`19 InvalidPageLimit`, `20 SelfTransfer`, `21 EmptyBatch`, `22 BatchTooLarge`,
`23 ArithmeticOverflow`, `24 TokenNotAllowed`, `25 DepositBelowMinimum`,
`26 DepositAboveMaximum`, `27 InvalidTokenConfig`,
`28 PayoutDestinationNotAllowed`, `29 DuplicatePayoutDestination`,
`30 PayoutDestinationNotFound`, `31 PayoutDestinationLimit`,
`32 OperatorSpendLimitExceeded`, `33 InvalidSpendLimit`,
`34 DuplicateAttributionRef`, `35 ZeroAttributionRef`, `36 TrackedTokenLimit`,
`37 InvalidSplitRule`, `38 SplitRuleMissing`, `39 SweepLimitExceeded`.

### Contract events (24 schemas)

All events use `#[contractevent]` sparse `ScMap` encoding with `<= 4` topics
(`topic[0]` snake_case symbol + up to 3 indexed topics) and are decoded by
`decodeTreasuryEvent` in `packages/sdk/src/events.ts`:
`account_opened`, `account_transferred`, `account_label_updated`,
`operator_updated`, `account_status_changed`, `payout_allowlist_mode_changed`,
`payout_destination_added`, `payout_destination_removed`,
`payout_destinations_cleared`, `operator_spend_limit_updated`, `deposited`,
`withdrawn`, `internal_transferred`, `attributed`, `attributed_with_ref`,
`unattributed_swept`, `allowlist_mode_changed`, `token_configured`,
`token_config_removed`, `pause_changed`, `admin_proposed`, `admin_changed`,
`split_rule_updated`, `sweep_limit_updated`, `outflow_budget_updated`.

## 4. Workspace & verification

* **Rust**: root `Cargo.toml` workspace (`members = ["contracts/treasury"]`),
  `soroban-sdk = "=30.0.0"`, `wasm32v1-none` release profile with `opt-level = "z"`,
  `lto = true`, and `overflow-checks = true`.
* **TypeScript**: root `package.json` npm workspaces (`packages/*`, `services/*`,
  `apps/*`), `tsconfig.base.json` with `strict`, `noUncheckedIndexedAccess`,
  `exactOptionalPropertyTypes`, and `NodeNext`.
* **Verification**: `cargo fmt --all --check`,
  `cargo clippy --workspace --all-targets -- -D warnings`,
  `cargo test --workspace`, `npm run typecheck`, `npm run build`, and `npm test`.
