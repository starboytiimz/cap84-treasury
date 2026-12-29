import { encodeContract, toMuxedContract } from "@cap84-treasury/sdk";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { App } from "../src/App.js";

const treasury = encodeContract(new Uint8Array(32).fill(7));
const config = { treasury, indexerUrl: "http://localhost:8080", rpcUrl: "http://rpc" };

describe("App", () => {
  it("renders the generated deposit addresses for the configured treasury", () => {
    const html = renderToStaticMarkup(<App initial={config} />);
    expect(html).toContain(toMuxedContract(treasury, 1n));
    expect(html).toContain(toMuxedContract(treasury, 10n));
    expect(html).not.toContain(toMuxedContract(treasury, 11n));
    expect(html).toContain("Connect Freighter");
  });

  it("prompts for a treasury when none is configured", () => {
    const html = renderToStaticMarkup(<App initial={{ ...config, treasury: "" }} />);
    expect(html).toContain("Set a treasury contract");
    expect(html).not.toContain("<td class=\"mono\">W");
  });
});
