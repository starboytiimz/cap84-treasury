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
contracts/treasury   Soroban contract (Rust, wasm32v1-none)       <- T2, this change
packages/sdk         @cap84-treasury/sdk: strkey / W... codec      <- T1, this change
services/indexer     Soroban RPC event poller + SQLite/Postgres    (planned)
apps/web             React/Vite dashboard, Freighter tx building   (planned)
docs/                Testnet receipts, runbooks                    (planned)
```

Dependencies only point downward: `apps/web` and `services/indexer` use the
SDK; the SDK uses nothing but `node:` built-ins and has no runtime
dependencies; the contract has no knowledge of any of them.

## 3. Treasury contract

### Storage

| Key | Storage | Meaning |
| --- | --- | --- |
| `Admin`, `PendingAdmin`, `Paused`, `NextAccountId` | instance | control plane and id counter |
| `Account(id)` | persistent | `{ owner, opened_at_ledger }` |
| `Balance(id, token)` | persistent | what sub-account `id` is owed in `token` |
| `Liability(token)` | persistent | sum of all `Balance(_, token)` |

Persistent entries are TTL-extended on every read and write (30 day threshold,
180 day target); the instance is extended on every state-changing call.

### Invariants

1. **Solvency.** `token.balance(treasury) >= Liability(token)` for every token,
   unless the token itself removed funds (clawback). `unattributed(token)` exposes
   the difference and goes negative in that case.
2. **Conservation.** `Liability(token) == sum over ids of Balance(id, token)`.
   Every mutation goes through `storage::credit` / `storage::debit`, which
   update both in one place.
3. **Tokens are isolated.** Balances are keyed by token address, so a hostile or
   non-conforming token can only ever corrupt its own ledger.
4. **Credit equals receipt.** `deposit` measures the treasury's token balance
   before and after the transfer and credits only if the delta equals the
   requested amount (`TransferMismatch` otherwise). Fee-on-transfer tokens are
   rejected rather than over-credited.
5. **Effects before interactions.** `withdraw` debits the ledger before it calls
   the token.
6. **Ids are not squattable.** Ids are handed out sequentially from 1 by
   `open_account`; `0` is never assigned and is therefore always `UnknownAccount`.

### Entry points

| Function | Auth | Behaviour |
| --- | --- | --- |
| `open_account(owner) -> id` | owner | register a sub-account |
| `transfer_account(id, new_owner)` | current owner | hand over ownership |
| `deposit(from, token, to: W..., amount) -> balance` | `from` | pull funds, credit `to.id()` |
| `withdraw(id, token, to: MuxedAddress, amount) -> balance` | owner of `id` | pay out; a muxed `to` keeps its memo |
| `attribute(token, id, amount) -> balance` | admin | credit funds that arrived by plain transfer |
| `balance_of`, `liability`, `unattributed`, `account`, `account_count` | none | views |
| `pause` / `unpause` | admin | halt every state-changing user path |
| `propose_admin(new)` / `accept_admin()` | admin / proposed | two-step handover |

### Deposit routing rules

`deposit` rejects, before moving any token:

| Destination | Error |
| --- | --- |
| plain `G...` or `C...` (no id) | `NotMuxed` |
| `M...`, or a `W...` of another contract | `WrongTreasury` |
| `W...` of this treasury, id not registered | `UnknownAccount` |
| any destination, `amount <= 0` | `InvalidAmount` |

### Two ways money arrives

1. **Through `deposit`** (atomic): the treasury forwards the `W...` to the token,
   so the token's own `transfer` event carries `to_muxed_id` *and* the ledger is
   credited in the same transaction. This is the path wallets and the dashboard
   use.
2. **Plain SEP-41 transfer to a `W...`** (exchanges, other contracts, anything
   that does not know about the treasury): the recipient contract is not called,
   so nothing is credited yet. The funds appear in `unattributed(token)`; the
   indexer reads `to_muxed_id` from the token event and the admin calls
   `attribute` to credit them. Owners cannot withdraw unattributed funds.

### Trust model

* The **admin** can pause, and can credit unattributed funds to any registered
  sub-account. It cannot touch credited balances. Treat the admin key as a
  multisig / smart account in production.
* **Pause** blocks withdrawals too: it is an incident brake, not a soft landing.
  Views stay available.
* The contract is **not upgradeable** in this milestone.
* Any token can be deposited. That is safe by invariant 3 but means a balance is
  only as good as its token.

### Error codes

`errors.rs` is the ABI: `1 NotMuxed`, `2 WrongTreasury`, `3 UnknownAccount`,
`4 InvalidAmount`, `5 InsufficientBalance`, `6 Paused`, `7 NotPendingAdmin`,
`8 TransferMismatch`, `9 InsufficientUnattributed`, `10 IdSpaceExhausted`,
`11 SameOwner`. Never renumber.

### Events

`account_opened`, `account_transferred`, `deposited`, `withdrawn`, `attributed`,
`pause_changed`, `admin_proposed`, `admin_changed`; all via `#[contractevent]`
with the sub-account id (and token) as topics so an indexer can filter by them.

## 4. Workspace layout and toolchain

* Rust: root `Cargo.toml` workspace, `members = ["contracts/treasury"]`,
  `soroban-sdk = "=30.0.0"` pinned in `[workspace.dependencies]`; release profile
  tuned for wasm size with overflow checks on. The wasm artifact (`wasm32v1-none`)
  is built with `stellar contract build`; soroban-sdk 30's build script rejects a
  plain `cargo build` unless stellar-cli >= 30 drives it (spec shaking).
* TypeScript: root `package.json` npm workspaces (`packages/*`, `services/*`,
  `apps/*`), `tsconfig.base.json` with `strict`, `noUncheckedIndexedAccess` and
  `NodeNext`. Tests use `node:test` with no extra runtime dependencies.
* `npm run verify` builds and tests everything; CI runs the same steps.

## 5. Testing strategy

* **Host tests** (`cargo test`): fixture wires the treasury to a real Stellar Asset
  Contract so the CAP-0084 path is exercised end to end, plus a deliberately
  non-conforming token (`nonconforming_token.rs`) for the fee-on-transfer and
  clawback cases.
* **Authorisation** tests use `mock_auths` with the exact invocation tree to
  prove who can call what, instead of `mock_all_auths` plus a hope.
* **Cross-implementation vectors**: the same `W...` strings are asserted in Rust
  against the host and in TypeScript against the SDK codec.
* No generated fixtures are committed; `test_snapshots/` is git-ignored.

## 6. Roadmap

| Milestone | Scope |
| --- | --- |
| T1 | workspace + architecture + strkey codec (this change) |
| T2 | treasury contract: registry, deposit attribution, auth invariants (this change) |
| next | split rules and sweep math in the contract; TS contract client |
| next | indexer: poll Soroban RPC for `to_muxed_id` events into SQL |
| next | dashboard: Freighter, W... encode/decode, live ledger |
| next | Testnet deployment and receipts in `docs/TESTNET_RECEIPTS.md` |
