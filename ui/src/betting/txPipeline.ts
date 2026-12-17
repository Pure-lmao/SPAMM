import {
   addSignersToTransactionMessage,
   appendTransactionMessageInstructions,
   assertIsTransactionWithBlockhashLifetime,
   compileTransaction,
   createNoopSigner,
   createTransactionMessage,
   estimateAndSetResourceLimitsFactory,
   estimateResourceLimitsFactory,
   fillTransactionMessageProvisoryResourceLimits,
   getBase64EncodedWireTransaction,
   getCompiledTransactionMessageDecoder,
   getSignatureFromTransaction,
   partiallySignTransactionMessageWithSigners,
   pipe,
   sendAndConfirmTransactionFactory,
   setTransactionMessageConfig,
   setTransactionMessageFeePayer,
   setTransactionMessageFeePayerSigner,
   setTransactionMessageLifetimeUsingBlockhash,
   signature,
   signTransactionMessageWithSigners,
   type Address,
   type Instruction,
   type Rpc,
   type Signature,
   type SolanaRpcApi,
   type Transaction,
   type TransactionSigner,
   type TransactionWithBlockhashLifetime,
} from "@solana/kit";
import { PUBLIC_SOLANA_RPC, SOLANA_RPC_URL } from "../network";
import { ensureSolFreeAddress, sendSolFreeTransaction, solBalanceNeedsSponsor } from "../wallet/solFreeSponsor";

const PUBLIC_HTTP_RPC: Record<string, string> = {
   devnet: "https://api.devnet.solana.com",
   testnet: "https://api.testnet.solana.com",
   mainnet: "https://api.mainnet-beta.solana.com",
   "mainnet-beta": "https://api.mainnet-beta.solana.com",
   localnet: "http://127.0.0.1:8899",
};

const LOADED_ACCOUNTS_DATA_SIZE_PAGE_BYTES = 32 * 1024;
const MAX_COMPUTE_UNIT_LIMIT = 1_400_000;
const MAX_LOADED_ACCOUNTS_DATA_SIZE_LIMIT = 64 * 1024 * 1024;
const RPC_MIN_GAP_MS = 300;
const RPC_MAX_ATTEMPTS = 6;
const RPC_BASE_DELAY_MS = 1000;

let rpcQueue: Promise<void> = Promise.resolve();
let rpcLastStartedAtMs = 0;
let rpcRateLimitCooldownUntilMs = 0;
let rpcRateLimitStreak = 0;

function sleepMs(ms: number): Promise<void> {
   return new Promise((resolve) => setTimeout(resolve, ms));
}

function stringifyUnknown(value: unknown): string {
   try {
      return JSON.stringify(value, (_key, v) => (typeof v === "bigint" ? v.toString() : v));
   } catch {
      return String(value);
   }
}

function isRpcRateLimited(error: unknown): boolean {
   let current: unknown = error;
   const seen = new Set<unknown>();
   while (current != null && !seen.has(current)) {
      seen.add(current);
      if (typeof current === "object") {
         const e = current as {
            statusCode?: number;
            message?: string;
            context?: { statusCode?: number; message?: string };
            cause?: unknown;
         };
         if (e.statusCode === 429 || e.context?.statusCode === 429) {
            return true;
         }
         const msg = `${e.message ?? ""} ${e.context?.message ?? ""}`;
         if (msg.includes("429") || /rate.?limit/i.test(msg)) {
            return true;
         }
         current = e.cause;
         continue;
      }
      break;
   }
   return false;
}

function rateLimitDelayMs(): number {
   const exponent = Math.min(Math.max(rpcRateLimitStreak - 1, 0), RPC_MAX_ATTEMPTS - 2);
   return RPC_BASE_DELAY_MS * 2 ** exponent;
}

/** One RPC at a time, min gap between calls, shared 429 backoff. */
export async function runPacedRpc<T>(fn: () => Promise<T>): Promise<T> {
   const run = async (): Promise<T> => {
      let lastError: unknown;
      for (let attempt = 0; attempt < RPC_MAX_ATTEMPTS; attempt++) {
         const waitMs = Math.max(rpcRateLimitCooldownUntilMs - Date.now(), RPC_MIN_GAP_MS - (Date.now() - rpcLastStartedAtMs), 0);
         if (waitMs > 0) {
            await sleepMs(waitMs);
         }
         rpcLastStartedAtMs = Date.now();
         try {
            const result = await fn();
            if (rpcRateLimitStreak > 0) {
               rpcRateLimitCooldownUntilMs = Math.max(rpcRateLimitCooldownUntilMs, Date.now() + RPC_MIN_GAP_MS);
               rpcRateLimitStreak = Math.max(0, rpcRateLimitStreak - 1);
            }
            return result;
         } catch (error) {
            lastError = error;
            if (!isRpcRateLimited(error) || attempt === RPC_MAX_ATTEMPTS - 1) {
               throw error;
            }
            rpcRateLimitStreak++;
            const delayMs = rateLimitDelayMs();
            rpcRateLimitCooldownUntilMs = Math.max(rpcRateLimitCooldownUntilMs, Date.now() + delayMs);
            console.warn(`RPC rate limited, retrying in ${delayMs}ms (${attempt + 1}/${RPC_MAX_ATTEMPTS})`);
         }
      }
      throw lastError;
   };
   const previous = rpcQueue;
   let release!: () => void;
   rpcQueue = new Promise<void>((resolve) => {
      release = resolve;
   });
   await previous;
   try {
      return await run();
   } finally {
      release();
   }
}

/**
 * Connector / wallet-ui may expose `cluster.url` as a full HTTP(S) URL or a short moniker (`devnet`, etc.).
 * WebSocket clients require a real URL — normalize here.
 */
export function resolveHttpRpcUrl(raw: string | undefined | null): string {
   const u = (raw ?? "").trim();
   if (u === "") {
      return PUBLIC_SOLANA_RPC;
   }
   if (u.startsWith("https://") || u.startsWith("http://")) {
      return u;
   }
   const key = u.replace(/^solana:/i, "").toLowerCase();
   if (key in PUBLIC_HTTP_RPC) {
      return PUBLIC_HTTP_RPC[key]!;
   }
   return PUBLIC_SOLANA_RPC;
}

/** Prefer the NETWORK-selected RPC, then the connector cluster URL, then the public cluster RPC. */
export function resolveAppHttpRpcUrl(clusterUrl?: string | null): string {
   if (SOLANA_RPC_URL !== "") {
      return resolveHttpRpcUrl(SOLANA_RPC_URL);
   }
   const fromCluster = clusterUrl?.trim() ?? "";
   return resolveHttpRpcUrl(fromCluster !== "" ? fromCluster : null);
}

export function httpToWsRpcUrl(httpUrl: string): string {
   const base = resolveHttpRpcUrl(httpUrl);
   if (base.startsWith("https://")) {
      return `wss://${base.slice("https://".length)}`;
   }
   if (base.startsWith("http://")) {
      return `ws://${base.slice("http://".length)}`;
   }
   return base;
}

function roundUpLoadedAccountsDataSize(bytes: number): number {
   const rounded =
      Math.ceil((bytes + 1) / LOADED_ACCOUNTS_DATA_SIZE_PAGE_BYTES) * LOADED_ACCOUNTS_DATA_SIZE_PAGE_BYTES;
   return Math.min(rounded, MAX_LOADED_ACCOUNTS_DATA_SIZE_LIMIT);
}

function base64ReturnDataToBytes(data: readonly [string, string]): Uint8Array {
   const [b64] = data;
   const bin = atob(b64);
   const out = new Uint8Array(bin.length);
   for (let i = 0; i < bin.length; i++) {
      out[i] = bin.charCodeAt(i);
   }
   return out;
}

export async function buildSignV1Transaction(
   rpc: Rpc<SolanaRpcApi>,
   params: Readonly<{
      feePayer: TransactionSigner;
      instructions: readonly Instruction[];
      signers: readonly TransactionSigner[];
      partialSign?: boolean;
   }>,
): Promise<Transaction & TransactionWithBlockhashLifetime> {
   const { value: latestBlockhash } = await runPacedRpc(() =>
      rpc.getLatestBlockhash({ commitment: "confirmed" }).send(),
   );

   const txMessageBase = pipe(
      createTransactionMessage({ version: 1 }),
      (m) => setTransactionMessageFeePayerSigner(params.feePayer, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions([...params.instructions], m),
      (m) => fillTransactionMessageProvisoryResourceLimits(m),
   );

   const estimateResourceLimits = estimateResourceLimitsFactory({ rpc });
   const estimateAndSet = estimateAndSetResourceLimitsFactory(async (message, estimateConfig) => {
      const estimate = await estimateResourceLimits(message, estimateConfig);
      const computeUnitLimit = Math.min(MAX_COMPUTE_UNIT_LIMIT, Math.ceil(estimate.computeUnitLimit * 1.1));
      if (!("loadedAccountsDataSizeLimit" in estimate) || estimate.loadedAccountsDataSizeLimit == null) {
         throw new Error("v1 resource estimate missing loadedAccountsDataSizeLimit");
      }
      return {
         computeUnitLimit,
         loadedAccountsDataSizeLimit: roundUpLoadedAccountsDataSize(estimate.loadedAccountsDataSizeLimit),
      };
   });

   const txMessage = await estimateAndSet(txMessageBase, { commitment: "confirmed" });
   const txMessageWithSigners = addSignersToTransactionMessage([...params.signers], txMessage);
   const signedTransaction = params.partialSign
      ? await partiallySignTransactionMessageWithSigners(txMessageWithSigners)
      : await signTransactionMessageWithSigners(txMessageWithSigners);
   assertIsTransactionWithBlockhashLifetime(signedTransaction);
   return signedTransaction;
}

/** Wallet pays fees at or above `SOL_FREE_MIN_LAMPORTS`. Below that, the stored sol-free signer pays. */
export async function resolveUserTxFeePayer(rpc: Rpc<SolanaRpcApi>, wallet: Address): Promise<Address> {
   const { value: lamports } = await runPacedRpc(() => rpc.getBalance(wallet).send());
   if (!solBalanceNeedsSponsor(lamports)) {
      return wallet;
   }
   return ensureSolFreeAddress();
}

const SOLFREE_CONFIRM_TIMEOUT_MS = 60_000;
const SOLFREE_CONFIRM_POLL_MS = 1_500;

function hasRealSignature(sig: Uint8Array | null | undefined): boolean {
   if (sig == null || sig.length === 0) {
      return false;
   }
   for (let i = 0; i < sig.length; i++) {
      if (sig[i] !== 0) {
         return true;
      }
   }
   return false;
}

async function confirmSolFreeSignature(
   rpc: Rpc<SolanaRpcApi>,
   sig: Signature,
): Promise<Signature> {
   const deadline = Date.now() + SOLFREE_CONFIRM_TIMEOUT_MS;
   while (Date.now() < deadline) {
      const { value } = await runPacedRpc(() =>
         rpc.getSignatureStatuses([sig], { searchTransactionHistory: true }).send(),
      );
      const status = value[0];
      if (status != null) {
         if (status.err != null) {
            throw new Error(`Transaction failed: ${stringifyUnknown(status.err)}`);
         }
         if (
            status.confirmationStatus === "confirmed" ||
            status.confirmationStatus === "finalized"
         ) {
            return sig;
         }
      }
      await sleepMs(SOLFREE_CONFIRM_POLL_MS);
   }
   throw new Error(`Transaction confirmation timed out: ${sig}`);
}

/**
 * Send a signed transaction and wait for confirmation.
 * When the fee payer signature is missing (sol-free sponsored tx), POSTs the user-signed
 * wire transaction to `/api/solfree/send` so the sponsor signs and submits it.
 */
export async function broadcastUserTransaction(
   rpc: Rpc<SolanaRpcApi>,
   rpcSubscriptions: unknown,
   transaction: Transaction & TransactionWithBlockhashLifetime,
): Promise<Signature> {
   const compiled = getCompiledTransactionMessageDecoder().decode(transaction.messageBytes);
   const feePayer = compiled.staticAccounts[0];
   if (feePayer != null && !hasRealSignature(transaction.signatures[feePayer])) {
      const wireB64 = getBase64EncodedWireTransaction(transaction);
      const sig = signature(await sendSolFreeTransaction(wireB64));
      return confirmSolFreeSignature(rpc, sig);
   }
   const sendAndConfirm = sendAndConfirmTransactionFactory({
      rpc,
      rpcSubscriptions,
   } as never);
   await sendAndConfirm(transaction as never, { commitment: "confirmed" });
   return getSignatureFromTransaction(transaction);
}

/**
 * Sign aggregator user instructions.
 * The wallet only signs; `broadcastUserTransaction` sends the result.
 * When `feePayer` is the sol-free signer, the tx is built with the sponsor as fee payer
 * and signed by the user first; `broadcastUserTransaction` then sends it to `/api/solfree/send`.
 */
export async function signUserInstructions(
   rpc: Rpc<SolanaRpcApi>,
   params: Readonly<{
      walletSigner: TransactionSigner;
      feePayer: Address;
      instructions: readonly Instruction[];
   }>,
): Promise<Awaited<ReturnType<typeof buildSignV1Transaction>>> {
   if (params.feePayer === params.walletSigner.address) {
      return buildSignV1Transaction(rpc, {
         feePayer: params.walletSigner,
         instructions: params.instructions,
         signers: [params.walletSigner],
      });
   }
   const signed = await buildSignV1Transaction(rpc, {
      feePayer: createNoopSigner(params.feePayer),
      instructions: params.instructions,
      signers: [params.walletSigner],
      partialSign: true,
   });
   const userSig = signed.signatures[params.walletSigner.address];
   if (userSig !== undefined && !hasRealSignature(userSig)) {
      throw new Error("Wallet did not sign the transaction");
   }
   return signed;
}

export async function simulateInstructionReturnData(
   rpc: Rpc<SolanaRpcApi>,
   instruction: Instruction,
   feePayerAddress: Address,
   lifetime?: Parameters<typeof setTransactionMessageLifetimeUsingBlockhash>[0],
): Promise<Uint8Array | undefined> {
   const feePayerNoop = createNoopSigner(feePayerAddress);
   const latestBlockhash =
      lifetime ??
      (
         await runPacedRpc(() => rpc.getLatestBlockhash({ commitment: "confirmed" }).send())
      ).value;

   const txMessage = pipe(
      createTransactionMessage({ version: 1 }),
      (m) => setTransactionMessageFeePayer(feePayerNoop.address, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions([instruction], m),
      (m) =>
         setTransactionMessageConfig(
            {
               computeUnitLimit: MAX_COMPUTE_UNIT_LIMIT,
               loadedAccountsDataSizeLimit: MAX_LOADED_ACCOUNTS_DATA_SIZE_LIMIT,
            },
            m,
         ),
   );

   const unsignedTransaction = compileTransaction(txMessage);
   const encodedTransaction = getBase64EncodedWireTransaction(unsignedTransaction);
   const simulation = await runPacedRpc(() =>
      rpc
         .simulateTransaction(encodedTransaction, {
            encoding: "base64",
            replaceRecentBlockhash: true,
            sigVerify: false,
         })
         .send(),
   );
   if (simulation.value.err != null) {
      throw new Error(`simulateTransaction failed: ${stringifyUnknown(simulation.value.err)}`);
   }
   const data = simulation.value.returnData?.data;
   return data === undefined ? undefined : base64ReturnDataToBytes(data);
}
