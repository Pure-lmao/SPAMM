import { address, type Address } from '@solana/kit';
import {
   collateralAta,
   configPda,
   encumbranceAddress,
   getCreateTokenAccountIx,
   getInitMintVaultIx,
   getInitProgramIx,
   getRegisterIx,
   getSetAllowRfqWithoutPdasIx,
   getSetRfqSignerIx,
   getSetVaultPortfolioModeIx,
   getWithdrawIx,
   getWithdrawLiabilityIx,
   liabilityAta,
   readCollateralBalance,
   readConfig,
   readEncumbrance,
   readLiabilityBalance,
   readMmInfo,
} from 'spamm-template-market-maker-rfq-sdk';

import { resolveBackendConfig, type BackendConfig } from './constants';
import {
   createRpcClients,
   loadKeypairSignerFromJsonFile,
   sendAndConfirmInstructions,
   type RpcClients,
} from './rpc';

function parseFlagValue(args: readonly string[], flag: string): string | undefined {
   const idx = args.indexOf(flag);
   if (idx === -1 || idx + 1 >= args.length) {
      return undefined;
   }
   return args[idx + 1];
}

function parsePositionalArgs(args: readonly string[]): string[] {
   const out: string[] = [];
   for (let i = 0; i < args.length; i++) {
      const arg = args[i]!;
      if (arg.startsWith('--')) {
         i++;
         continue;
      }
      out.push(arg);
   }
   return out;
}

function resolveMint(args: readonly string[], config: BackendConfig): Address {
   const raw = parseFlagValue(args, '--mint');
   return raw ? address(raw) : config.defaultMint;
}

async function printStatus(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
): Promise<void> {
   const mm = config.mmProgramId;
   const [cfgAddr, colAta, liabAta, encAddr] = await Promise.all([
      configPda(mm),
      collateralAta(mm, mint),
      liabilityAta(mm, mint),
      encumbranceAddress(mm, mint),
   ]);
   console.log('Network:', config.network);
   console.log('MM Program:', mm);
   console.log('Config PDA:', cfgAddr);
   console.log('Mint:', mint);
   console.log('Collateral ATA:', colAta);
   console.log('Encumbrance PDA:', encAddr);
   console.log('Liability ATA:', liabAta);

   try {
      const onChainConfig = await readConfig(clients.rpc, mm);
      console.log('Config:', {
         admin: onChainConfig.admin,
         rfqSigner: onChainConfig.rfqSigner,
         allowRfqWithoutPdas: onChainConfig.allowRfqWithoutPdas,
      });
   } catch (error) {
      console.log('Config: not initialized', error instanceof Error ? `(${error.message})` : '');
   }

   try {
      const info = await readMmInfo(clients.rpc, mm);
      const activeSalts = info.lines.filter((l) => l.makerSalt !== 0n || l.expiry !== 0n).length;
      console.log('MM Info:', {
         blacklisted: info.blacklisted,
         openVaults: info.openVaults,
         activeRfqSalts: `${activeSalts}/${info.lines.length}`,
      });
   } catch {
      console.log('MM Info: not registered on aggregator');
   }

   try {
      const enc = await readEncumbrance(clients.rpc, mm, mint);
      const [colBal, liabBal] = await Promise.all([
         readCollateralBalance(clients.rpc, mm, mint),
         readLiabilityBalance(clients.rpc, mm, mint),
      ]);
      const totalEnc = enc.encumbranceMode0 + enc.encumbranceMode1;
      const freeLiability = liabBal > totalEnc ? liabBal - totalEnc : 0n;
      console.log('Vault:', {
         portfolioMode: enc.portfolioMode,
         collateralBalance: colBal.toString(),
         liabilityBalance: liabBal.toString(),
         encumbranceMode0: enc.encumbranceMode0.toString(),
         encumbranceMode1: enc.encumbranceMode1.toString(),
         freeLiability: freeLiability.toString(),
         openCashoutTickets: enc.openCashoutTickets,
      });
   } catch {
      console.log('Vault: not initialized for this mint');
   }
}

async function runInit(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const rfqSigner = await loadKeypairSignerFromJsonFile(config.rfqSignerKeypairPath);
   const initIx = await getInitProgramIx(config.mmProgramId, admin.address, rfqSigner.address);
   const ataIx = await getCreateTokenAccountIx(config.mmProgramId, admin.address, mint);
   const sig = await sendAndConfirmInstructions(clients, [initIx, ataIx], admin);
   console.log('Initialized config + collateral ATA:', sig);
   console.log('Collateral ATA (fund this with collateral):', await collateralAta(config.mmProgramId, mint));
}

async function runRegister(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const registerIx = await getRegisterIx(config.mmProgramId, admin.address);
   const vaultIx = await getInitMintVaultIx(config.mmProgramId, admin.address, mint);
   const sig = await sendAndConfirmInstructions(clients, [registerIx, vaultIx], admin);
   console.log('Registered MM + initialized mint vault:', sig);
   console.log('Note: MM starts blacklisted until the aggregator authority activates it.');
}

async function runInitVault(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const ataIx = await getCreateTokenAccountIx(config.mmProgramId, admin.address, mint);
   const vaultIx = await getInitMintVaultIx(config.mmProgramId, admin.address, mint);
   const sig = await sendAndConfirmInstructions(clients, [ataIx, vaultIx], admin);
   console.log('Initialized collateral ATA + mint vault:', sig);
}

async function runSetRfqSigner(
   clients: RpcClients,
   config: BackendConfig,
   newSignerRaw: string,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const ix = await getSetRfqSignerIx(config.mmProgramId, admin.address, address(newSignerRaw));
   const sig = await sendAndConfirmInstructions(clients, [ix], admin);
   console.log('Updated rfq_signer:', sig);
}

async function runSetAllowRfqWithoutPdas(
   clients: RpcClients,
   config: BackendConfig,
   flagRaw: string,
): Promise<void> {
   if (flagRaw !== 'true' && flagRaw !== 'false') {
      throw new Error('Expected `true` or `false`');
   }
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const ix = await getSetAllowRfqWithoutPdasIx(config.mmProgramId, admin.address, flagRaw === 'true');
   const sig = await sendAndConfirmInstructions(clients, [ix], admin);
   console.log(`Updated allow_rfq_without_pdas=${flagRaw}:`, sig);
}

async function runSetPortfolioMode(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
   modeRaw: string,
): Promise<void> {
   const mode = Number(modeRaw);
   if (mode !== 0 && mode !== 1 && mode !== 2) {
      throw new Error('Portfolio mode must be 0 (grids), 1 (streaming), or 2 (hybrid)');
   }
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const ix = await getSetVaultPortfolioModeIx(
      config.mmProgramId,
      admin.address,
      mint,
      mode,
   );
   const sig = await sendAndConfirmInstructions(clients, [ix], admin);
   console.log(`Updated portfolio_mode=${mode}:`, sig);
}

async function runWithdrawCollateral(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
   destinationRaw: string,
   amountRaw?: string,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   const amount = amountRaw !== undefined ? BigInt(amountRaw) : undefined;
   const ix = await getWithdrawIx(
      config.mmProgramId,
      admin.address,
      address(destinationRaw),
      mint,
      amount,
   );
   const sig = await sendAndConfirmInstructions(clients, [ix], admin);
   console.log('Withdrew collateral:', sig);
}

async function runWithdrawLiability(
   clients: RpcClients,
   config: BackendConfig,
   mint: Address,
   amountRaw?: string,
): Promise<void> {
   const admin = await loadKeypairSignerFromJsonFile(config.adminKeypairPath);
   let amount: bigint;
   if (amountRaw !== undefined) {
      amount = BigInt(amountRaw);
   } else {
      const [enc, liabBal] = await Promise.all([
         readEncumbrance(clients.rpc, config.mmProgramId, mint),
         readLiabilityBalance(clients.rpc, config.mmProgramId, mint),
      ]);
      const totalEnc = enc.encumbranceMode0 + enc.encumbranceMode1;
      amount = liabBal > totalEnc ? liabBal - totalEnc : 0n;
      if (amount === 0n) {
         console.log('No free liability balance to withdraw');
         return;
      }
   }
   const ix = await getWithdrawLiabilityIx(
      config.mmProgramId,
      amount,
      admin.address,
      mint,
   );
   const sig = await sendAndConfirmInstructions(clients, [ix], admin);
   console.log(`Withdrew ${amount} from liability ATA to collateral ATA:`, sig);
}

function printUsage(): void {
   console.log(`Usage: bun run setup <command> [args] [--mint <MINT>]

Commands:
   status                                        Show config, registration, and vault balances
   init                                          Initialize MM config PDA + collateral ATA
   register                                      Register MM on aggregator + init mint vault
   init-vault                                    Create collateral ATA + init mint vault for a mint
   set-rfq-signer <ADDRESS>                      Update on-chain rfq_signer pubkey
   set-allow-rfq-without-pdas <true|false>       Toggle PDA-less single RFQ fills
   set-portfolio-mode <0|1|2>                    Set vault netting mode (0=grids, 1=mode1, 2=hybrid)
   withdraw-collateral <DEST_ATA> [AMOUNT]       Withdraw from MM collateral ATA (default: full balance)
   withdraw-liability [AMOUNT]                   Withdraw free liability back to MM collateral ATA`);
}

async function main(): Promise<void> {
   const rawArgs = process.argv.slice(2);
   const positional = parsePositionalArgs(rawArgs);
   const command = positional[0];
   if (!command || command === 'help' || command === '--help') {
      printUsage();
      return;
   }

   const config = resolveBackendConfig();
   const clients = createRpcClients(config.rpcHttpUrl, config.rpcWsUrl);
   const mint = resolveMint(rawArgs, config);

   switch (command) {
      case 'status':
         await printStatus(clients, config, mint);
         return;
      case 'init':
         await runInit(clients, config, mint);
         return;
      case 'register':
         await runRegister(clients, config, mint);
         return;
      case 'init-vault':
         await runInitVault(clients, config, mint);
         return;
      case 'set-rfq-signer':
         if (!positional[1]) {
            throw new Error('Missing <ADDRESS> argument');
         }
         await runSetRfqSigner(clients, config, positional[1]);
         return;
      case 'set-allow-rfq-without-pdas':
         if (!positional[1]) {
            throw new Error('Missing <true|false> argument');
         }
         await runSetAllowRfqWithoutPdas(clients, config, positional[1]);
         return;
      case 'set-portfolio-mode':
         if (!positional[1]) {
            throw new Error('Missing <0|1|2> argument');
         }
         await runSetPortfolioMode(clients, config, mint, positional[1]);
         return;
      case 'withdraw-collateral':
         if (!positional[1]) {
            throw new Error('Missing <DEST_ATA> argument');
         }
         await runWithdrawCollateral(
            clients,
            config,
            mint,
            positional[1],
            positional[2],
         );
         return;
      case 'withdraw-liability':
         await runWithdrawLiability(
            clients,
            config,
            mint,
            positional[1],
         );
         return;
      default:
         printUsage();
         throw new Error(`Unknown command: ${command}`);
   }
}

if (import.meta.main) {
   await main();
}
