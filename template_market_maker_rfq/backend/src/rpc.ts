import {
   addSignersToTransactionMessage,
   appendTransactionMessageInstructions,
   assertIsTransactionWithBlockhashLifetime,
   createKeyPairSignerFromBytes,
   createSolanaRpc,
   createSolanaRpcSubscriptions,
   createTransactionMessage,
   getBase58Encoder,
   getSignatureFromTransaction,
   pipe,
   sendAndConfirmTransactionFactory,
   setTransactionMessageFeePayerSigner,
   setTransactionMessageLifetimeUsingBlockhash,
   signTransactionMessageWithSigners,
   type Commitment,
   type Instruction,
   type KeyPairSigner,
   type Rpc,
   type RpcSubscriptions,
   type Signature,
   type SolanaRpcApi,
   type SolanaRpcSubscriptionsApi,
   type TransactionSigner,
} from '@solana/kit';

import { RPC_MAX_RETRY_ATTEMPTS, RPC_RETRY_BASE_DELAY_MS } from './constants';

export type RpcClients = Readonly<{
   rpc: Rpc<SolanaRpcApi>;
   rpcSubscriptions: RpcSubscriptions<SolanaRpcSubscriptionsApi>;
   httpUrl: string;
   wsUrl: string;
}>;

export function createRpcClients(httpUrl: string, wsUrl: string): RpcClients {
   return {
      rpc: createSolanaRpc(httpUrl) as Rpc<SolanaRpcApi>,
      rpcSubscriptions: createSolanaRpcSubscriptions(wsUrl) as RpcSubscriptions<SolanaRpcSubscriptionsApi>,
      httpUrl,
      wsUrl,
   };
}

export async function loadKeypairSignerFromJsonFile(filePath: string): Promise<KeyPairSigner> {
   const file = Bun.file(filePath);
   if (!(await file.exists())) {
      throw new Error(`Keypair file not found: ${filePath}`);
   }
   const raw: number[] = JSON.parse(await file.text());
   const secretKeyBytes = Uint8Array.from(raw);
   if (secretKeyBytes.length !== 64) {
      throw new Error(`Expected 64-byte Solana keypair JSON at ${filePath}`);
   }
   return createKeyPairSignerFromBytes(secretKeyBytes);
}

export async function loadKeypairSignerFromBase58(base58Secret: string): Promise<KeyPairSigner> {
   const bytes = new Uint8Array(getBase58Encoder().encode(base58Secret));
   if (bytes.length !== 64) {
      throw new Error(`Expected 64-byte base58 secret key, got ${bytes.length} bytes`);
   }
   return createKeyPairSignerFromBytes(bytes);
}

function isRpcRateLimited(error: object | string | number | boolean | null | undefined): boolean {
   if (error !== null && typeof error === 'object') {
      const status = 'statusCode' in error ? error.statusCode : undefined;
      if (status === 429) {
         return true;
      }
      const context = 'context' in error ? error.context : undefined;
      if (context !== null && typeof context === 'object' && 'statusCode' in context && context.statusCode === 429) {
         return true;
      }
      const msg = 'message' in error && typeof error.message === 'string' ? error.message : '';
      if (msg.includes('429') || /rate.?limit/i.test(msg)) {
         return true;
      }
   }
   return false;
}

export async function withRpcRetry<T>(
   fn: () => Promise<T>,
   maxAttempts: number = RPC_MAX_RETRY_ATTEMPTS,
   baseDelayMs: number = RPC_RETRY_BASE_DELAY_MS,
): Promise<T> {
   let lastError: Error | string = new Error('RPC call failed');
   for (let attempt = 0; attempt < maxAttempts; attempt++) {
      try {
         return await fn();
      } catch (error) {
         const errVal = error instanceof Error ? error : String(error);
         lastError = errVal;
         const rateLimited = error instanceof Error ? isRpcRateLimited(error) : false;
         if (!rateLimited || attempt === maxAttempts - 1) {
            throw error;
         }
         const delayMs = baseDelayMs * 2 ** attempt;
         console.warn(`RPC rate limited, retrying in ${delayMs}ms (${attempt + 1}/${maxAttempts})`);
         await Bun.sleep(delayMs);
      }
   }
   throw lastError;
}

export async function sendAndConfirmInstructions(
   clients: RpcClients,
   instructions: readonly Instruction[],
   feePayer: KeyPairSigner,
   extraSigners: readonly TransactionSigner[] = [],
   commitment: Commitment = 'confirmed',
): Promise<Signature> {
   const { value: latestBlockhash } = await withRpcRetry(() =>
      clients.rpc.getLatestBlockhash({ commitment }).send(),
   );
   const allSigners: TransactionSigner[] = [feePayer, ...extraSigners];
   const txMessage = pipe(
      createTransactionMessage({ version: 0 }),
      (m) => setTransactionMessageFeePayerSigner(feePayer, m),
      (m) => setTransactionMessageLifetimeUsingBlockhash(latestBlockhash, m),
      (m) => appendTransactionMessageInstructions([...instructions], m),
      (m) => addSignersToTransactionMessage(allSigners, m),
   );
   const signedTransaction = await signTransactionMessageWithSigners(txMessage);
   assertIsTransactionWithBlockhashLifetime(signedTransaction);

   const sendAndConfirm = sendAndConfirmTransactionFactory({
      rpc: clients.rpc,
      rpcSubscriptions: clients.rpcSubscriptions,
   });
   await withRpcRetry(() => sendAndConfirm(signedTransaction, { commitment }));
   return getSignatureFromTransaction(signedTransaction);
}
