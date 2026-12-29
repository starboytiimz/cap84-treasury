import { useState } from "react";
import { AddressTool } from "./components/AddressTool.js";
import { DepositGenerator } from "./components/DepositGenerator.js";
import { DepositPanel } from "./components/DepositPanel.js";
import { LedgerView } from "./components/LedgerView.js";
import { defaultConfig } from "./config.js";

export function App({ initial = defaultConfig }: { initial?: typeof defaultConfig }) {
  const [treasury, setTreasury] = useState(initial.treasury);
  const [indexerUrl, setIndexerUrl] = useState(initial.indexerUrl);

  return (
    <main>
      <h1>CAP-0084 Treasury</h1>
      <div className="row">
        <label>Treasury contract<input value={treasury} onChange={(e) => setTreasury(e.target.value.trim())} placeholder="C..." /></label>
        <label>Indexer URL<input value={indexerUrl} onChange={(e) => setIndexerUrl(e.target.value)} /></label>
      </div>
      <AddressTool treasury={treasury} />
      <DepositGenerator treasury={treasury} />
      <DepositPanel treasury={treasury} rpcUrl={initial.rpcUrl} />
      <LedgerView indexerUrl={indexerUrl} />
    </main>
  );
}
