import path from 'node:path';
import { fileURLToPath } from 'node:url';
import {
   address,
   addSignersToTransactionMessage,
   appendTransactionMessageInstructions,
   assertIsTransactionWithBlockhashLifetime,
   createKeyPairSignerFromBytes,
   createSolanaRpc,
   createSolanaRpcSubscriptions,
   createTransactionMessage,
   getBase64EncodedWireTransaction,
   getSignatureFromTransaction,
   pipe,
   sendAndConfirmTransactionFactory,
   setTransactionMessageFeePayerSigner,
   setTransactionMessageLifetimeUsingBlockhash,
   signTransactionMessageWithSigners,
   type Address,
   type Base64EncodedDataResponse,
   type Commitment,
   type Instruction,
   type KeyPairSigner,
   type Rpc,
   type RpcSubscriptions,
   type Signature,
   type SolanaRpcApi,
   type SolanaRpcSubscriptionsApi,
   type TransactionSigner,
} from '../../aggregator/sdk/ts/node_modules/@solana/kit/dist/index.node.mjs';
import {
   getEventGameState,
   type EventId,
   type MarketId,
   type Sport,
} from '../../aggregator/sdk/ts/src/index.ts';
import { MARKET_MAKER_PROGRAM_ID } from '../../market_maker/sdk/ts/src/index.ts';

export const REPO_ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '../..');
export const DEVNET_USDC_MINT: Address = address('Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr');
export const MM_PROGRAM_ID: Address = MARKET_MAKER_PROGRAM_ID;

export const TEST_SPORT = 1 as Sport;
export const TEST_LEAGUE = 999;
export const TEST_EVENT_1: EventId = { sport: TEST_SPORT, league: TEST_LEAGUE, event: 900011n };
export const TEST_EVENT_2: EventId = { sport: TEST_SPORT, league: TEST_LEAGUE, event: 900012n };
export const PREGAME_STATE = getEventGameState('PG', 0, 0, 0, 0);
export const LIVE_STATE = getEventGameState('1H', 1, 0, 0, 0);

export function makeTestMarketId(eventId: EventId, operator: Address, isPregame = true): MarketId {
   return {
      eventId,
      mkt: 1,
      period: 1,
      isPregame,
      player: 0n,
      operator,
      mint: DEVNET_USDC_MINT,
   };
}

export async function loadDotEnv(filePath: string): Promise<Record<string, string>> {
   const file = Bun.file(filePath);
   if (!(await file.exists())) {
      return {};
   }
   const text = await file.text();
   const out: Record<string, string> = {};
   for (const rawLine of text.split(/\r?\n/)) {
      const line = rawLine.trim();
      if (!line || line.startsWith('#')) {
         continue;
      }
      const eq = line.indexOf('=');
      if (eq === -1) {
         continue;
      }
      const key = line.slice(0, eq).trim();
      const val = line.slice(eq + 1).trim();
      out[key] = val;
   }
   return out;
}

export async function loadKeypair(relFromRepoRoot: string): Promise<KeyPairSigner> {
   const fullPath = path.join(REPO_ROOT, relFromRepoRoot);
   const raw = JSON.parse(await Bun.file(fullPath).text()) as number[];
   const bytes = Uint8Array.from(raw);
   if (bytes.length !== 64) {
      throw new Error(`Expected 64-byte keypair at ${fullPath}`);
   }
   return createKeyPairSignerFromBytes(bytes);
}

export async function loadSigners() {
   const [routerAdmin, marketOperator, user, mmAdmin, rfqSignerFile] = await Promise.all([
      loadKeypair('aggregator/client/YRauth_admin_keypair.json'),
      loadKeypair('aggregator/client/YLmo_admin_keypair.json'),
      loadKeypair('aggregator/client/user_devnet_keypair.json'),
      loadKeypair('market_maker/client/admin_keypair.json'),
      loadKeypair('aggregator/client/rfq_signer_keypair.json'),
   ]);
   return { routerAdmin, marketOperator, user, mmAdmin, rfqSignerFile };
}

export type RpcClients = Readonly<{
   rpc: Rpc<SolanaRpcApi>;
   gpaRpc: Rpc<SolanaRpcApi>;
   rpcSubscriptions: RpcSubscriptions<SolanaRpcSubscriptionsApi>;
   httpUrl: string;
   wsUrl: string;
}>;

export async function createDevnetClients(): Promise<RpcClients> {
   const mmEnv = await loadDotEnv(path.join(REPO_ROOT, 'market_maker/backend/.env'));
   const aggEnv = await loadDotEnv(path.join(REPO_ROOT, 'aggregator/client/.env'));
   const httpUrl = process.env.SOLANA_RPC_URL
      ?? mmEnv.SOLANA_RPC_URL
      ?? aggEnv.SOLANA_RPC_URL
      ?? 'https://api.devnet.solana.com';
   const wsUrl = process.env.SOLANA_WS_URL
      ?? httpUrl.replace(/^https:/, 'wss:').replace(/^http:/, 'ws:');
   return {
      rpc: createSolanaRpc(httpUrl) as Rpc<SolanaRpcApi>,
      gpaRpc: createSolanaRpc('https://api.devnet.solana.com') as Rpc<SolanaRpcApi>,
      rpcSubscriptions: createSolanaRpcSubscriptions(wsUrl) as RpcSubscriptions<SolanaRpcSubscriptionsApi>,
      httpUrl,
      wsUrl,
   };
}

export async function withRpcRetry<T>(fn: () => Promise<T>, maxAttempts = 6): Promise<T> {
   let lastErr: unknown;
   for (let i = 0; i < maxAttempts; i++) {
      try {
         return await fn();
      } catch (err) {
         lastErr = err;
         const msg = err instanceof Error ? err.message : String(err);
         const status = (err as { context?: { statusCode?: number } })?.context?.statusCode;
         if ((status === 429 || msg.includes('429')) && i < maxAttempts - 1) {
            await Bun.sleep(500 * 2 ** i);
            continue;
         }
         throw err;
      }
   }
   throw lastErr;
}

export function logSolanaError(prefix: string, error: unknown): void {
   const seen = new Set<unknown>();
   let current: unknown = error;
   let depth = 0;
   while (current != null && typeof current === 'object' && !seen.has(current) && depth < 10) {
      seen.add(current);
      const obj = current as {
         message?: unknown;
         context?: { logs?: unknown; err?: unknown; code?: unknown };
         cause?: unknown;
      };
      if (typeof obj.message === 'string') {
         console.error(`${prefix} message[${depth}]:`, obj.message);
      }
      if (obj.context != null) {
         console.error(`${prefix} context[${depth}]:`, obj.context);
         if (Array.isArray(obj.context.logs)) {
            console.error(`${prefix} logs[${depth}]:\n${obj.context.logs.join('\n')}`);
         }
      }
      current = obj.cause;
      depth++;
   }
}

export async function buildSignV0Transaction(
   rpc: Rpc<SolanaRpcApi>,
   feePayer: KeyPairSigner,
   instructions: readonly Instruction[],
   signers: readonly TransactionSigner[],
) {
   const { value: latestBlockhash } = await rpc.getLatestBlockhash({ commitment: 'confirmed' }).send();
   const txMessage = pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(feePayer, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions([...instructions], m),
   );
   const txWithSigners = addSignersToTransactionMessage([...signers], txMessage);
   const signed = await signTransactionMessageWithSigners(txWithSigners);
   assertIsTransactionWithBlockhashLifetime(signed);
   return signed;
}

export async function sendAndConfirm(
   clients: RpcClients,
   instructions: readonly Instruction[],
   signers: readonly KeyPairSigner[],
   commitment: Commitment = 'confirmed',
): Promise<Signature> {
   const signed = await buildSignV0Transaction(clients.rpc, signers[0]!, instructions, signers);
   const wire = getBase64EncodedWireTransaction(signed);
   const sig = getSignatureFromTransaction(signed);
   try {
      await clients.rpc.sendTransaction(wire, {
         encoding: 'base64',
         preflightCommitment: commitment,
      }).send();
   } catch (error) {
      logSolanaError('[sendAndConfirm]', error);
      throw error;
   }

   const deadline = Date.now() + 60_000;
   while (Date.now() < deadline) {
      const { value } = await clients.rpc.getSignatureStatuses([sig], { searchTransactionHistory: true }).send();
      const st = value[0];
      if (st) {
         if (st.err) {
            throw new Error(`Transaction ${sig} failed on-chain: ${JSON.stringify(st.err)}`);
         }
         const cs = st.confirmationStatus;
         if (
            (commitment === 'processed' && (cs === 'processed' || cs === 'confirmed' || cs === 'finalized'))
            || (commitment === 'confirmed' && (cs === 'confirmed' || cs === 'finalized'))
            || (commitment === 'finalized' && cs === 'finalized')
         ) {
            return sig;
         }
      }
      await Bun.sleep(600);
   }
   throw new Error(`Transaction ${sig} confirmation timeout`);
}

export async function simulateTx(
   rpc: Rpc<SolanaRpcApi>,
   instructions: readonly Instruction[],
   signers: readonly KeyPairSigner[],
): Promise<{ err: unknown; logs: readonly string[] | null; returnData: Base64EncodedDataResponse | undefined }> {
   const signed = await buildSignV0Transaction(rpc, signers[0]!, instructions, signers);
   const wire = getBase64EncodedWireTransaction(signed);
   const sim = await rpc.simulateTransaction(wire, { encoding: 'base64', sigVerify: false }).send();
   return {
      err: sim.value.err,
      logs: sim.value.logs,
      returnData: sim.value.returnData?.data,
   };
}

export function decodeBase64(b64: string): Uint8Array {
   return Uint8Array.from(Buffer.from(b64, 'base64'));
}

export function fmtUsdc(raw: bigint): string {
   const whole = raw / 1_000_000n;
   const frac = (raw < 0n ? -raw : raw) % 1_000_000n;
   return `${whole}.${frac.toString().padStart(6, '0')} USDC`;
}

export function fmtSol(lamports: bigint): string {
   const whole = lamports / 1_000_000_000n;
   const frac = (lamports % 1_000_000_000n).toString().padStart(9, '0').slice(0, 4);
   return `${whole}.${frac} SOL`;
}
