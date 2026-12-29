# Treasury indexer

The service reads Soroban RPC contract events, stores a durable checkpoint in
SQLite, and exposes an HTTP API for account activity and balances. It requires
Node.js 22.13 or later and a Protocol 30 RPC endpoint.

From the repository root, install dependencies and compile the service:

```sh
npm ci
npm run build -w @cap84-treasury/indexer
```

Supply the deployment's actual contract addresses and starting ledger:

```sh
export RPC_URL=https://soroban-testnet.stellar.org
export NETWORK_PASSPHRASE='Test SDF Network ; September 2015'
export TREASURY_CONTRACT='<treasury C address>'
export TOKEN_CONTRACTS='<comma-separated token C addresses>'
export START_LEDGER='<deployment ledger>'
export DB_PATH="$PWD/treasury.sqlite"
npm start -w @cap84-treasury/indexer
```

`TOKEN_CONTRACTS` is optional when only treasury contract events are needed.
Monitor up to 20 tokens in one stream, grouped into the four remaining RPC
contract filters. Set `HOST`, `PORT`, `PAGE_LIMIT` and `POLL_INTERVAL_MS` to
configure the listener and poller (defaults: `127.0.0.1`, `3001`, `1000`,
`5000`). The RPC network passphrase must match the configured network.

## API

| GET route | Result |
| --- | --- |
| `/health` | Scope, persisted cursor, last processed event ledger, RPC ledger bounds and latest polling error |
| `/v1/accounts` | Account summaries and known token balances |
| `/v1/accounts/:id` | Account summary, W address and balances |
| `/v1/accounts/:id/events` | Events involving that routing ID, including both sides of an internal transfer |
| `/v1/events` | Treasury events and observed inbound token transfers |
| `/v1/inbound` | Observed inbound token transfers, including unmuxed and reserved-ID transfers |

Collection routes accept `limit` (1–200, default 100) and `after` (the final
account or event ID from the preceding response). Account IDs and amounts use
exact decimal strings. Event responses include the original RPC envelope and
decoded fields. Account properties may be absent when their preceding events
are outside the indexed history.

The treasury's emitted post-operation balances drive the balance projection.
Each split leg appears as an `internal_transferred` event. Inbound token
transfers are observations, including token transfers within an interactive
deposit. An account's recorded balance changes when a treasury credit event
arrives. Inbound observations alone provide insufficient evidence for
submitting attribution transactions. Use complete transaction event evidence
and the SDK reconciliation planner for attribution.

The cursor and all changes from each page commit in the same SQLite transaction.
Duplicate events with identical payloads are safe to replay. A conflicting
payload, malformed event or stale cursor response rolls back the entire page.
Restart with the same database to resume; the scope is bound to the network,
treasury, monitored tokens and starting ledger. A changed scope requires a new
index. Start at the deployment ledger for complete history and use an RPC
provider retaining that ledger. If an RPC cursor has expired, recover from a
provider with the required history. The service reports polling errors and
retries the same checkpoint. The latest RPC ledger is a network observation;
the checkpoint cursor records indexing progress.

Run the integration tests with `npm test -w @cap84-treasury/indexer`. They use
actual encoded XDR, a local HTTP RPC server, a SQLite database reopened between
pages, and Fastify HTTP injection. The production endpoint and deployed contract
are supplied at runtime.
