import {
   address,
   createSolanaRpcSubscriptions,
   type Rpc,
   type SolanaRpcApi,
   type TransactionSigner,
} from '@solana/kit';
import { getCreatePredictionIx } from 'spamm-score-predict-sdk';

import { broadcastUserTransaction, buildSignV1Transaction, httpToWsRpcUrl, resolveAppHttpRpcUrl } from '../betting/txPipeline';
import { requestWalletBalanceRefresh } from '../wallet/walletBalanceRefresh';

export async function submitCreatePrediction(params: {
   rpc: Rpc<SolanaRpcApi>;
   walletSigner: TransactionSigner;
   ownerAddress: string;
   predictionId: bigint;
   contestId: number;
   prediction: readonly [number, number];
   openBetAddress: string;
   tweetLink: string;
}): Promise<string> {
   const owner = address(params.ownerAddress);
   const ix = await getCreatePredictionIx({
      owner,
      predictionId: params.predictionId,
      contestId: params.contestId,
      prediction: params.prediction,
      openBet: address(params.openBetAddress),
      tweetLink: params.tweetLink,
   });
   const signed = await buildSignV1Transaction(params.rpc, {
      feePayer: params.walletSigner,
      instructions: [ix],
      signers: [params.walletSigner],
   });
   const httpUrl = resolveAppHttpRpcUrl();
   const subs = createSolanaRpcSubscriptions(httpToWsRpcUrl(httpUrl));
   const signature = await broadcastUserTransaction(params.rpc, subs, signed);
   requestWalletBalanceRefresh();
   return signature;
}
