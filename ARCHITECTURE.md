# cap84-treasury architecture

A treasury that gives every depositor their own `W...` address while holding
one on-chain balance, built on Stellar Protocol 30 (CAP-0084 `MuxedContract`)
and `soroban-sdk 30.0.0`.

## 1. The primitive: `W...` = contract + `u64`

CAP-0084 adds a muxed *contract* address next to the muxed *account* address
(`M...`). A `W...` strkey is 69 characters, payload = `contract_id (32) || id (u64, big endian)`,
version byte `22 << 3`, CRC-16/XMODEM checksum (see `packages/sdk/src/strkey.ts`,
pinned against the host in `contracts/treasury/src/test/strkey_vectors.rs`).

In Soroban the type is `MuxedAddress`:

* `.address()` is the plain `Address` and is what auth and storage use;
* `.id()` is `Option<u64>` and is meant only for events and off-chain routing;
* it can never be a storage key (the SDK forbids it), so we key by the `u64`.

SEP-41 `transfer(from, to: MuxedAddress, amount)` copies the id into the
`to_muxed_id` field of the token's `transfer` event. A transfer to
`W(treasury, 42)` therefore moves tokens to the treasury address and tells
indexers "this was for sub-account 42". `Address`-typed callers keep working
unchanged because `MuxedAddress` is ABI-compatible with `Address`.

## 2. Components

```
contracts/treasury   Soroban contract (Rust, wasm32v1-none)       <- T1 / T2
packages/sdk         @cap84-treasury/sdk: strkey, ABI & routing   <- T1 / T4
services/indexer     Soroban RPC event poller + SQLite/Postgres   (planned)
apps/web             React/Vite dashboard, Freighter tx building  (planned)
docs/                Testnet receipts, runbooks                   (planned)
```

Dependencies only point downward: `apps/web` and `services/indexer` use the
SDK; the SDK uses nothing but `node:` built-ins in its core codec/ABI layer;
the contract has no knowledge of any off-chain package. Cross-language parity
between Rust error/event/constant definitions and TypeScript exports is
enforced automatically in `packages/sdk/test/contract_parity.test.ts`.

## 3. Treasury contract

### Storage

| Key | Storage | Meaning |
| --- | --- | --- |
| `Admin`, `PendingAdmin`, `Paused`, `AllowlistEnabled`, `NextAccountId` | instance | control plane, token admission mode and id counter |
| `Account(id)` | persistent | `{ owner, operator, label, status, active_token_count, opened_at_ledger }` |
| `OwnerAccounts(owner)` | persistent | `Vec<u64>` of sub-accounts owned by `owner` (bounded to `MAX_ACCOUNTS_PER_OWNER = 256`) |
| `Balance(id, token)` | persistent | what sub-account `id` is owed in `token` |
| `Liability(token)` | persistent | sum of all `Balance(_, token)` |
| `TokenConfig(token)` | persistent | `{ allowed, min_deposit, max_deposit }` admission policy |

Persistent entries are TTL-extended on every read and write (150 day threshold,
180 day target); the instance is extended on every state-changing call (30 day
threshold, 60 day target).

### Sub-account lifecycle & delegation

Every registered sub-account starts `Active` with `active_token_count = 0`:

* **Labels**: optional `1..=64` byte printable-ASCII string without leading or
  trailing spaces (`open_account_labeled`, `set_account_label`).
* **Delegated operator**: an `owner` may appoint one operational hot key via
  `set_operator(id, Some(operator))`. An operator may spend funds through
  `withdraw_as`, `withdraw_batch` and `transfer_internal`, but cannot transfer
  ownership, change the operator, edit labels or close the sub-account.
  Ownership handover (`transfer_account`) and closure (`close_account`)
  automatically clear `operator` so a previous owner's hot key can never linger.
* **Lifecycle states (`AccountStatus`)**:
  * `Active (0)`: accepts deposits, attributions, internal transfers,
    withdrawals and owner metadata mutations.
  * `Frozen (1)`: admin quarantine (`freeze_account` / `unfreeze_account`,
    callable even while globally paused). Blocks `deposit`, `withdraw`,
    `withdraw_as`, `withdraw_batch`, `transfer_internal`, `transfer_account`,
    `set_operator`, `set_account_label` and `close_account`. Admin `attribute`
    and `attribute_batch` remain permitted so already-landed direct SEP-41
    `W...` transfers can still be reconciled onto the frozen ledger.
  * `Closed (2)`: terminal owner-initiated retirement (`close_account`),
    permitted only when `active_token_count == 0` across every token. Once
    closed, deposits, attributions, withdrawals and status changes all reject
    with `AccountClosed`.

### Invariants

1. **Solvency.** `token.balance(treasury) >= Liability(token)` for every token,
   unless the token itself removed funds (clawback). `unattributed(token)` exposes
   the difference and goes negative in that case. `sweep_unattributed` is
   bounded by `unattributed(token)` and re-checks post-transfer balance so it
   can never touch a single stroop of `Liability(token)`.
2. **Conservation.** `Liability(token) == sum over ids of Balance(id, token)`.
   External inflows/outflows go through `storage::credit` / `storage::debit`;
   internal settlements go through `storage::transfer_book`, which moves balance
   between two distinct sub-accounts without changing `Liability(token)` or
   calling the external token contract.
3. **Exact active-token count.** `account.active_token_count` equals the exact
   number of tokens for which `Balance(id, token) > 0`, maintained on `0 <-> >0`
   transitions in `credit`, `debit` and `transfer_book`. `close_account` checks
   this counter in $O(1)$ and can never strand funds.
4. **Tokens are isolated.** Balances and policies are keyed by token address, so
   a hostile or non-conforming token can only ever affect its own ledger.
   Delisting a token (`allowed: false`) blocks new `deposit` calls while never
   trapping existing holders from withdrawing or transferring internally.
5. **Credit equals receipt.** `deposit` measures the treasury's token balance
   before and after the transfer and credits only if the delta equals the
   requested amount (`TransferMismatch` otherwise). Fee-on-transfer tokens are
   rejected rather than over-credited.
6. **Effects before interactions.** `withdraw` and `withdraw_batch` debit the
   full ledger amount before making any external token calls.
7. **Ids are not squattable.** Ids are handed out sequentially from 1 by
   `open_account` / `open_account_labeled`; `0` is never assigned and is
   therefore always `UnknownAccount`.

### Entry points

| Function | Auth | Behaviour |
| --- | --- | --- |
| `open_account(owner) -> id` | owner | register an unlabeled sub-account |
| `open_account_labeled(owner, label) -> id` | owner | register a sub-account with validated ASCII label |
| `transfer_account(id, new_owner)` | current owner | hand over ownership, update owner index, clear operator |
| `set_account_label(id, label)` | owner | set or clear sub-account label |
| `set_operator(id, operator)` | owner | set or revoke delegated spending operator |
| `freeze_account(id)` / `unfreeze_account(id)` | admin | quarantine or restore a sub-account (works while paused) |
| `close_account(id)` | owner | permanently retire an empty (`active_token_count == 0`) sub-account |
| `deposit(from, token, to: W..., amount) -> balance` | `from` | enforce routing & token policy, pull funds, credit `to.id()` |
| `withdraw(id, token, to: MuxedAddress, amount) -> balance` | owner of `id` | pay out; muxed `to` keeps its memo |
| `withdraw_as(caller, id, token, to, amount) -> balance` | owner or operator | delegated single payout |
| `withdraw_batch(caller, id, token, payouts) -> balance` | owner or operator | atomic multi-leg payout (`<= 32` legs) |
| `transfer_internal(caller, from_id, token, to: W..., amount)` | owner or operator | zero-token-call settlement between two sub-accounts |
| `attribute(token, id, amount) -> balance` | admin | credit funds that arrived by plain `W...` transfer |
| `attribute_batch(token, items) -> total` | admin | atomic batch attribution (`<= 32` items, single balance read) |
| `sweep_unattributed(token, to: MuxedAddress, amount) -> rem` | admin | refund/sweep misrouted unattributed holdings |
| `set_allowlist_enabled(enabled)` | admin | toggle strict token allowlist mode for `deposit` |
| `configure_token(token, cfg)` / `remove_token_config(token)` | admin | manage per-token allow/deny & min/max deposit bounds |
| `account`, `account_count`, `owner_accounts`, `accounts_page` | none | registry & directory views |
| `balance_of`, `balances_of`, `liability`, `unattributed` | none | ledger & solvency views |
| `is_allowlist_enabled`, `token_config`, `admin`, `pending_admin`, `is_paused` | none | control-plane views |
| `pause` / `unpause` | admin | halt/resume state-changing user & settlement paths |
| `propose_admin(new)` / `accept_admin()` | admin / proposed | two-step admin handover |

### Deposit & internal-transfer routing rules

`deposit` and `transfer_internal` reject, before moving any balance:

| Destination | Error |
| --- | --- |
| plain `G...` or `C...` (no id) | `NotMuxed (1)` |
| `M...`, or a `W...` of another contract | `WrongTreasury (2)` |
| `W...` of this treasury, id `0` or not registered | `UnknownAccount (3)` |
| `W...` of a frozen sub-account | `AccountFrozen (12)` |
| `W...` of a closed sub-account | `AccountClosed (13)` |
| `transfer_internal` where `from_id == to.id()` | `SelfTransfer (20)` |
| `deposit` where token is denied or unlisted in allowlist mode | `TokenNotAllowed (24)` |
| `deposit` outside `[min_deposit, max_deposit]` | `DepositBelowMinimum (25)` / `DepositAboveMaximum (26)` |

The same destination rules are executable off-chain via
`preflightDepositDestination(treasuryContract, destination)` in
`@cap84-treasury/sdk`.

### Two ways money arrives

1. **Through `deposit`** (atomic): the treasury checks routing and token policy,
   forwards the `W...` to the token so the token's own `transfer` event carries
   `to_muxed_id`, verifies exact balance receipt, and credits the internal ledger
   in the same transaction.
2. **Plain SEP-41 transfer to a `W...`** (exchanges, external contracts): the
   recipient contract is not invoked, so funds initially sit in
   `unattributed(token)`. The indexer reads `to_muxed_id` from the token event
   and the admin calls `attribute` or `attribute_batch` to credit registered
   sub-accounts—or `sweep_unattributed` to refund transfers sent to unregistered
   or closed `W...` ids.

### Error codes (`1..=27`)

`errors.rs` is the public ABI and is mirrored in `packages/sdk/src/abi.ts`:
`1 NotMuxed`, `2 WrongTreasury`, `3 UnknownAccount`, `4 InvalidAmount`,
`5 InsufficientBalance`, `6 Paused`, `7 NotPendingAdmin`, `8 TransferMismatch`,
`9 InsufficientUnattributed`, `10 IdSpaceExhausted`, `11 SameOwner`,
`12 AccountFrozen`, `13 AccountClosed`, `14 NonZeroBalance`, `15 InvalidLabel`,
`16 NotAuthorized`, `17 InvalidOperator`, `18 OwnerAccountLimit`,
`19 InvalidPageLimit`, `20 SelfTransfer`, `21 EmptyBatch`, `22 BatchTooLarge`,
`23 ArithmeticOverflow`, `24 TokenNotAllowed`, `25 DepositBelowMinimum`,
`26 DepositAboveMaximum`, `27 InvalidTokenConfig`. Never renumber.

### Events

`account_opened`, `account_transferred`, `account_label_updated`,
`operator_updated`, `account_status_changed`, `deposited`, `withdrawn`,
`internal_transferred`, `attributed`, `unattributed_swept`,
`allowlist_mode_changed`, `token_configured`, `token_config_removed`,
`pause_changed`, `admin_proposed`, `admin_changed`; all via `#[contractevent]`
with up to three indexed topic fields (within Soroban's 4-topic `ContractEventV0`
limit) so indexers can filter by sub-account id and token.

## 4. Workspace layout and toolchain

* Rust: root `Cargo.toml` workspace, `members = ["contracts/treasury"]`,
  `soroban-sdk = "=30.0.0"` pinned in `[workspace.dependencies]`; release profile
  tuned for wasm size with overflow checks on. The wasm artifact (`wasm32v1-none`)
  is built with `stellar contract build` (`stellar-cli >= 30`).
* TypeScript: root `package.json` npm workspaces (`packages/*`, `services/*`,
  `apps/*`), `tsconfig.base.json` with `strict`, `noUncheckedIndexedAccess`,
  `exactOptionalPropertyTypes` and `NodeNext`. Tests use `node:test`.
* `npm run verify` builds and tests everything; CI runs the same steps.

## 5. Roadmap

| Milestone | Scope |
| --- | --- |
| T1 | workspace + architecture + strkey codec + ABI/routing catalog |
| T2 | treasury contract: registry, lifecycle, delegation, CAP-0084 deposits, batch/internal settlements, token policy & conservation invariants |
| T4 | TypeScript SDK Soroban simulation & transaction builders (`@stellar/stellar-sdk`) |
| T3 | programmable split rules, sweep/fee math & proptest fuzzing |
| T5 | Soroban RPC event indexer & REST API with persisted cursor |
| T6 | React/Vite dashboard with Freighter wallet & live sub-account ledger |
| T7–T8 | Testnet e2e verification receipts, CI security audit & documentation |
