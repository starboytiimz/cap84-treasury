# @cap84-treasury/web

React/Vite dashboard for the treasury: `W...` address encode/decode, bulk deposit
address generation (CSV export), Freighter-signed deposits with destination
pre-flight and simulation, and a live sub-account ledger read from the indexer API.

Copy `.env.example` to `.env.local`, then:

    npm run dev -w @cap84-treasury/web
    npm run build -w @cap84-treasury/web
    npm test -w @cap84-treasury/web

`vercel.json` builds from the monorepo root install.
