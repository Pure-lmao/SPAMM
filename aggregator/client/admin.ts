import { AGGREGATOR_PROGRAM_ID, BetResult, CONFIG_PDA, decodeAggregatorInstructionData, decodeMmAccountConfig, getBetPda, getBetsData, getCashoutData, getCashoutParlaysData, getCashoutsData, getChangeConfigStatusIx, getConfigPda, getCreateMmAuthIx, getDeregisterMmIx, getForceClosePdaIx, getFreebetFillBetIx, getGradeBetsIx, getGradeParlayIx, getCreatePromoIssuerAtaIx, getInitFreebetIssuerIx, getInitProgramIx, getIssueFreebetIx, getMmAccountConfigDecoder, getMmConfigPda, getMmEncumbranceData, getMmInfoData, getMmInfoPda, getMmListData, getMmListPda, getNettingPda, getParlayBetPda, getParlaysData, getSetMmBlacklistIx, getSettleBetIx, getSettleParlayIx, getWriteArbitraryDataIx, ODDS_SCALE, readAccountDataRaw, type IssueFreebetIxData, getMessageIx, decodeMessageIxData } from "spamm-aggregator-sdk";
import { loadKeypairSignerFromJsonFile } from "./utils.ts";
import { createRpcClients, sendAndConfirmInstructions, simulateTransaction } from "./txSend.ts";
import { address, type Address, type Instruction } from "@solana/kit";
import { USER_SIGNER } from "./user.ts";
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const clients = createRpcClients();

/** Devnet USDC. Used only where an admin call has no market in scope. */
const DEVNET_USDC_MINT = address('Gh9ZwEmdLJ8DscKNTkTqPbNwLNNBjuSzaG9Vp2KGtKJr');

const __dirname = path.dirname(fileURLToPath(import.meta.url));
export const MARKET_OPERATOR_SIGNER = await loadKeypairSignerFromJsonFile(
   path.join(__dirname, 'YLmo_admin_keypair.json'),
);

export const ROUTER_ADMIN_SIGNER = await loadKeypairSignerFromJsonFile(
   path.join(__dirname, 'YRauth_admin_keypair.json'),
);


async function initProgram() {
   // console.log(ROUTER_ADMIN_SIGNER.address);
   const ix = await getInitProgramIx(ROUTER_ADMIN_SIGNER.address);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   console.log(txResult);
}
// initProgram().catch(console.error);

async function changeConfigStatus(status: 0 | 1) {
   const ix = await getChangeConfigStatusIx(ROUTER_ADMIN_SIGNER.address, status);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   console.log(txResult);
}
// changeConfigStatus(1).catch(console.error);

async function gradeBets(bets: Address[], results: Uint8Array) {
   const ix = await getGradeBetsIx(MARKET_OPERATOR_SIGNER.address, results, bets);
   const txResult = await sendAndConfirmInstructions([ix], [MARKET_OPERATOR_SIGNER]);
   console.log(txResult);
}
// gradeBets([
//    (await getBetPda(USER_SIGNER.address, 100006n))[0],
// ], new Uint8Array([BetResult.Lost])).catch(console.error);

async function gradeParlay(parlayPda: Address, legGradeMask: Uint8Array) {
   const ix = await getGradeParlayIx(MARKET_OPERATOR_SIGNER.address, legGradeMask, parlayPda);
   const txResult = await sendAndConfirmInstructions([ix], [MARKET_OPERATOR_SIGNER]);
   console.log(txResult);
}
// gradeParlay(
//    (await getParlayBetPda(USER_SIGNER.address, 100002n))[0],
//    new Uint8Array([255, BetResult.Won]),
// ).catch(console.error);

async function deregisterMm(mm: Address) {
   const allBets = await getBetsData(clients.rpc);
   const openBets = [];
   for (const bet of allBets) {
      if (bet.data.fillers.some((f) => f.mmAddress === mm)) {
         console.log(bet.data.betId, bet.data.result);
         openBets.push(bet);
      }
   }
   const instructions = [];
   for (const bet of openBets) {
      const ix = await getSettleBetIx(MARKET_OPERATOR_SIGNER.address, bet.address, bet.data);
      instructions.push(ix);
   }

   const IXS_PER_TX = 6;
   for (let i = 0; i < instructions.length; i += IXS_PER_TX) {
      const txInstructions = instructions.slice(i, i + IXS_PER_TX);
      // const simResult = await simulateTransaction(clients.rpc, txInstructions, [ADMIN_SIGNER], true);
      // console.log(simResult);
      const txResult = await sendAndConfirmInstructions(txInstructions, [MARKET_OPERATOR_SIGNER]);
      console.log(txResult);
   }

   const allParlays = await getParlaysData(clients.rpc);
   const openParlays = [];
   for (const parlay of allParlays) {
      if (parlay.data.fillerAddress === mm) {
         console.log(parlay.data.betId, parlay.data.result);
         openParlays.push(parlay);
      }
   }
   console.log(openParlays.length);
   const instructions2 = [];
   let liabilityAmount = 0n;
   for (const parlay of openParlays) {
      const ix = await getSettleParlayIx(MARKET_OPERATOR_SIGNER.address, parlay.address, parlay.data);
      instructions2.push(ix);
      liabilityAmount += (parlay.data.payout - parlay.data.amount);
   }
   console.log(liabilityAmount);
   const IXS_PER_TX2 = 6;
   for (let i = 0; i < instructions2.length; i += IXS_PER_TX2) {
      const txInstructions = instructions2.slice(i, i + IXS_PER_TX2);
      // const simResult = await simulateTransaction(clients.rpc, txInstructions, [ADMIN_SIGNER], true);
      // console.log(simResult);
      const txResult = await sendAndConfirmInstructions(txInstructions, [MARKET_OPERATOR_SIGNER]);
      console.log(txResult);
   }


   const [mmConfigPda] = await getMmConfigPda(mm);
   const mmConfigRaw = await readAccountDataRaw(clients.rpc, mmConfigPda);
   if (mmConfigRaw === null) {
      throw new Error('MM config account not found');
   }
   const mmConfig = decodeMmAccountConfig(mmConfigRaw);
   const ix = await getDeregisterMmIx(ROUTER_ADMIN_SIGNER.address, mmConfig.admin, mm);
   // const simResult = await simulateTransaction(clients.rpc, [ix], [ADMIN_SIGNER]);
   // console.log(simResult);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   console.log(txResult);
}
// deregisterMm("DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt" as Address).catch(console.error);

async function createMmAuth(
   mm: Address,
   blacklisted: boolean,
   mints: readonly Address[] = [DEVNET_USDC_MINT],
   hasLegacyRfqRegister: boolean = false,
) {
   const ix = await getCreateMmAuthIx(
      ROUTER_ADMIN_SIGNER.address,
      mm,
      blacklisted,
      mints,
      hasLegacyRfqRegister,
   );
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   const [pda] = await getMmInfoPda(mm);
   console.log('mm_info migrated:', pda, txResult);
}
// createMmAuth("DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt" as Address, false, [DEVNET_USDC_MINT], true).catch(console.error);

async function setMmBlacklist(mm: Address, blacklisted: boolean) {
   const ix = await getSetMmBlacklistIx(ROUTER_ADMIN_SIGNER.address, mm, blacklisted);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   const info = await getMmInfoData(clients.rpc, { mmProgram: mm });
   console.log('mm_info after set_mm_blacklist:', info, txResult);
}
// setMmBlacklist("DUMBu4faqgx9KJWKAp8xRzKMiHEcBUvuH7pMkvMneMTt" as Address, false).catch(console.error);

async function forceClosePda(pda: Address) {
   const ix = await getForceClosePdaIx(ROUTER_ADMIN_SIGNER.address, pda);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   console.log(txResult);
}
// const [pda] = await getConfigPda();
// forceClosePda(pda).catch(console.error);

async function writeArbitraryData(
   account: Address,
   data: Uint8Array,
) {
   const ix = await getWriteArbitraryDataIx(ROUTER_ADMIN_SIGNER.address, account, data);
   const txResult = await sendAndConfirmInstructions([ix], [ROUTER_ADMIN_SIGNER]);
   console.log(txResult);
}
// writeArbitraryData("CpmHPq7wwEpFibQ6LcFmuwhgNayonyDbne8jRwMGumP7" as Address, 
//    new Uint8Array([4, 255, 0, 0, 0, 0, 0, 0, 0, 0])).catch(console.error);

// getMmListData(clients.rpc).then(console.log).catch(console.error);

// getBetsData(clients.rpc).then(async bets => {
//    console.log(bets.length);
//    const settleIxs = [];
//    for (const bet of bets) {
//       console.log(bet.data.owner);
//       console.log(bet.data.result);
//       if (bet.data.result != 0) {
//          const ix = await getSettleBetIx(ADMIN_SIGNER.address, bet.address, bet.data);
//          settleIxs.push(ix);
//       }
//    }
//    // const response = await sendAndConfirmInstructions(settleIxs, [ADMIN_SIGNER]);
//    // console.log(response);
// }).catch(console.error);

// const allParlays = await getParlaysData(clients.rpc);
// allParlays.forEach(parlay => {
//    console.log(parlay.data);
//    console.log(parlay.data.legs[0]);
//    console.log(parlay.data.legs[1]);
// });

// getAllAccounts().catch(console.error);
async function getAllAccounts() {
   const allAccounts = await clients.rpc.getProgramAccounts(AGGREGATOR_PROGRAM_ID, {commitment: 'confirmed', encoding: 'base64'}).send();
   console.log(allAccounts.length);
   const ixs: Instruction[] = [];
   for(const account of allAccounts) {
      const ix = await getForceClosePdaIx(ROUTER_ADMIN_SIGNER.address, account.pubkey);
      ixs.push(ix);
   }
   const ixsPerTx = 20;
   for(let i = 0; i < ixs.length; i += ixsPerTx) {
      const txIxs = ixs.slice(i, i + ixsPerTx);
      const txResult = await sendAndConfirmInstructions(txIxs, [ROUTER_ADMIN_SIGNER]);
      console.log(txResult);
   }
}

async function initFreebetIssuer() {
   const initIx = await getInitFreebetIssuerIx(MARKET_OPERATOR_SIGNER.address);
   const ataIx = await getCreatePromoIssuerAtaIx(MARKET_OPERATOR_SIGNER.address, DEVNET_USDC_MINT);
   const txResult = await sendAndConfirmInstructions([initIx, ataIx], [MARKET_OPERATOR_SIGNER]);
   console.log(txResult);
}
// initFreebetIssuer().catch(console.error);

async function issueFreebet(user: Address, freebet: IssueFreebetIxData) {
   const { freebetId, expiry, amount, minOddsScaled, maxOddsScaled, minLegs, allowedMms, allowedOperators } = freebet;
   const ix = await getIssueFreebetIx(MARKET_OPERATOR_SIGNER.address, user, { freebetId, expiry, amount, minOddsScaled, maxOddsScaled, minLegs, allowedMms, allowedOperators }, DEVNET_USDC_MINT);
   const txResult = await sendAndConfirmInstructions([ix], [MARKET_OPERATOR_SIGNER]);
   console.log(txResult);
}
// issueFreebet("7WPLMihTFitMujMCiintKSnxBL51vQeTZPSvXpejnPCP" as Address, {
//    freebetId: 10003,
//    expiry: Math.floor(Date.now() / 1000) + 60*60*24*5,
//    amount: 5n*10n**6n,
//    minOddsScaled: 20n*ODDS_SCALE/10n,
//    maxOddsScaled: 100n*ODDS_SCALE,
//    minLegs: 2,
//    allowedMms: [],
//    allowedOperators: [],
// }).catch(console.error);

async function getBets() {
   const bets = await getBetsData(clients.rpc);
   console.log(bets.length);
   for(const bet of bets) {
      console.log(bet.data);
   }
}
// getBets().catch(console.error);

async function getParlays() {
   const parlays = await getParlaysData(clients.rpc);
   console.log(parlays.length);
   for(const parlay of parlays) {
      console.log(parlay.data);
   }
}
// getParlays().catch(console.error);

async function getCashoutAccounts() {
   const cashoutAccounts = await getCashoutsData(clients.rpc);
   console.log(cashoutAccounts.length);
   for(const cashoutAccount of cashoutAccounts) {
      console.log(cashoutAccount.data);
   }
}
// getCashoutAccounts().catch(console.error);

async function getCashoutParlays() {
   const cashoutParlays = await getCashoutParlaysData(clients.rpc);
   console.log(cashoutParlays.length);
   for(const cashoutParlay of cashoutParlays) {
      console.log(cashoutParlay.data);
   }
}
// getCashoutParlays().catch(console.error);

async function sendMessage(message: Uint8Array) {
   const ix = await getMessageIx(MARKET_OPERATOR_SIGNER.address, message);
   const txResult = await sendAndConfirmInstructions([ix], [MARKET_OPERATOR_SIGNER]);
   console.log(txResult);
}
// sendMessage(new TextEncoder().encode(JSON.stringify({
//    version: 0,
//    message: {
//       type: "event",
//       event_id: "1234567890",
//       event: "testA vs testB",
//       event_time: Math.floor(Date.now() / 1000),
//    }
// }))).catch(console.error);

import type { Signature } from "@solana/kit";
import { getBase58Encoder } from "@solana/kit";
async function parseMessageTx(tx_sig: string) {
   const tx = await clients.rpc.getTransaction(tx_sig as Signature, { commitment: 'confirmed', encoding: 'jsonParsed', maxSupportedTransactionVersion: 1 }).send();
   const ixs = tx?.transaction.message.instructions ?? [];
   for(const ix of ixs) {
      if("data" in ix) {
         const data = ix.data!;
         const dataBuffer = getBase58Encoder().encode(data);
         const message = decodeMessageIxData(dataBuffer.slice(1));
         const msg = JSON.parse(new TextDecoder().decode(message));
         console.log(msg);
      }
   }
}
// parseMessageTx("4wxvyWDMvc9R4jsvxuGBaozNdpAsDNqwGJ8sTbAZAPKLWeTpiU9Zs2iwJaheEdYoxYgtEzZ4nahgCtKcSuk3rTw2").catch(console.error);