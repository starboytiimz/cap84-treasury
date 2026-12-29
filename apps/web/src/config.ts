export interface AppConfig {
  readonly treasury: string;
  readonly indexerUrl: string;
  readonly rpcUrl: string;
}

const env = import.meta.env as Record<string, string | undefined>;

export const defaultConfig: AppConfig = {
  treasury: env.VITE_TREASURY_CONTRACT ?? "",
  indexerUrl: env.VITE_INDEXER_URL ?? "http://localhost:8080",
  rpcUrl: env.VITE_SOROBAN_RPC_URL ?? "https://soroban-testnet.stellar.org",
};
