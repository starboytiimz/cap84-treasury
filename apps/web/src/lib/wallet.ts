import { getNetworkDetails, requestAccess, signTransaction } from "@stellar/freighter-api";

export interface WalletSession {
  readonly address: string;
  readonly networkPassphrase: string;
}

export interface Wallet {
  connect(): Promise<WalletSession>;
  sign(xdr: string, session: WalletSession): Promise<string>;
}

/** Freighter-backed wallet; every call surfaces the extension's own error text. */
export const freighterWallet: Wallet = {
  async connect() {
    const access = await requestAccess();
    if (access.error) throw new Error(access.error.message ?? "Freighter access was denied");
    const network = await getNetworkDetails();
    if (network.error) throw new Error(network.error.message ?? "Freighter network lookup failed");
    return { address: access.address, networkPassphrase: network.networkPassphrase };
  },
  async sign(xdr, session) {
    const signed = await signTransaction(xdr, {
      networkPassphrase: session.networkPassphrase,
      address: session.address,
    });
    if (signed.error) throw new Error(signed.error.message ?? "Freighter refused to sign");
    return signed.signedTxXdr;
  },
};
