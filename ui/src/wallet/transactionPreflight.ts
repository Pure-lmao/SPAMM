import {
   createSolanaRpc,
   getBase64Decoder,
   type Base64EncodedWireTransaction,
   type Rpc,
   type SolanaRpcApi,
} from "@solana/kit";
import { PUBLIC_SOLANA_RPC, SOLANA_RPC_URL } from "../network";

type TransactionPreflightReport = Readonly<{
   wallet: string;
   rpcUrl: string;
   simulatedAt: string;
   encodedTransaction: string;
   config: Readonly<{
      encoding: "base64";
      sigVerify: false;
      replaceRecentBlockhash: false;
   }>;
   err: unknown;
   logs: readonly string[] | null;
   unitsConsumed: string | null;
   replacementBlockhash: unknown;
   rpcError: string | null;
}>;

function appRpcUrl(): string {
   return SOLANA_RPC_URL !== "" ? SOLANA_RPC_URL : PUBLIC_SOLANA_RPC;
}

function errorText(error: unknown): string {
   return error instanceof Error ? error.message : String(error);
}

function logReport(report: TransactionPreflightReport): void {
   const json = JSON.stringify(report, (_key, value) => (typeof value === "bigint" ? value.toString() : value), 2);
   console.info(`[transaction preflight]\n${json}`);
}

export function isPhantomWallet(walletName: string): boolean {
   return walletName.toLowerCase().includes("phantom");
}

export function phantomRequestIdFrom(value: unknown, depth = 0): string | null {
   if (depth > 5 || value == null) {
      return null;
   }
   if (typeof value === "string") {
      const match = value.match(/request(?:\s*id)?[:\s]+([0-9a-f-]{8,})/i);
      return match?.[1] ?? null;
   }
   if (typeof value !== "object") {
      return null;
   }
   const rec = value as Record<string, unknown>;
   for (const key of ["requestId", "requestID", "phantomRequestId"]) {
      const id = rec[key];
      if (typeof id === "string" && id.trim() !== "") {
         return id.trim();
      }
   }
   for (const key of ["cause", "error", "data", "context"]) {
      if (key in rec) {
         const found = phantomRequestIdFrom(rec[key], depth + 1);
         if (found != null) {
            return found;
         }
      }
   }
   return null;
}

export function logPhantomRequestId(value: unknown): void {
   const requestId = phantomRequestIdFrom(value);
   if (requestId == null) {
      return;
   }
   console.info(`[transaction preflight] phantomRequestId ${requestId}`);
}

/**
 * Simulate the exact unsigned wire bytes about to be handed to Phantom.
 * Blockhash, instructions, accounts, and resource limits are left unchanged.
 * A failed simulation does not block the wallet request.
 */
export async function simulateUnsignedWireForPhantom(wire: Uint8Array, walletName: string): Promise<void> {
   const rpcUrl = appRpcUrl();
   const config = {
      encoding: "base64" as const,
      sigVerify: false as const,
      replaceRecentBlockhash: false as const,
   };
   const base = {
      wallet: walletName,
      rpcUrl,
      simulatedAt: new Date().toISOString(),
      config,
   };
   const encoded = getBase64Decoder().decode(wire) as Base64EncodedWireTransaction;
   try {
      const rpc = createSolanaRpc(rpcUrl) as Rpc<SolanaRpcApi>;
      const simulation = await rpc
         .simulateTransaction(encoded, {
            encoding: "base64",
            sigVerify: false,
            replaceRecentBlockhash: false,
         })
         .send();
      logReport({
         ...base,
         encodedTransaction: encoded,
         err: simulation.value.err,
         logs: simulation.value.logs,
         unitsConsumed: simulation.value.unitsConsumed == null ? null : simulation.value.unitsConsumed.toString(),
         replacementBlockhash: simulation.value.replacementBlockhash,
         rpcError: null,
      });
   } catch (error) {
      logReport({
         ...base,
         encodedTransaction: encoded,
         err: null,
         logs: null,
         unitsConsumed: null,
         replacementBlockhash: null,
         rpcError: errorText(error),
      });
   }
}
