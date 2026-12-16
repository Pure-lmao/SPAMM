import path from 'node:path';

const REPO_ROOT = path.resolve(import.meta.dir, '..');
const MANIFEST_PATH = path.join(REPO_ROOT, 'aggregator/program/Cargo.toml');
const SO_PATH = path.join(REPO_ROOT, 'aggregator/program/target/deploy/spamm_aggregator.so');
const DEFAULT_KEYPAIR = path.join(REPO_ROOT, 'YL_dep_keypair.json');

const PROGRAM_ID_STAGING = 'yanoStmikzCUsSNt5womtptWKsGTu2Cf6H1tugkzXo3';
const PROGRAM_ID_CANONICAL = 'yanoV1SiWVpRFErBBGZiYp6LeRPM1X4CrfFKQZ1DU7k';

type ParsedArgs = {
   features: string[];
   url?: string;
   keypair: string;
   programId?: string;
   dryRun: boolean;
};

function printUsage() {
   console.error(
      `Usage: bun scripts/deploy-aggregator.ts --features <features> [options]

Options:
  --features <list>   Comma-separated Cargo features (e.g. staging, devnet, mainnet, staging,log)
  --url <url>         Solana cluster or RPC URL (default: mainnet-beta if mainnet, else devnet)
  --keypair <path>    Deployer keypair JSON (default: aggregator/client/YLmo_admin_keypair.json)
  --program-id <id>   Override target program ID
  --dry-run           Print commands without executing`,
   );
}

function parseArgs(argv: string[]): ParsedArgs {
   let featuresRaw: string | undefined;
   let url: string | undefined;
   let keypair = DEFAULT_KEYPAIR;
   let programId: string | undefined;
   let dryRun = false;

   for (let i = 0; i < argv.length; i += 1) {
      const arg = argv[i];
      if (arg === '--features' && i + 1 < argv.length) {
         featuresRaw = argv[++i];
      } else if (arg === '--url' && i + 1 < argv.length) {
         url = argv[++i];
      } else if (arg === '--keypair' && i + 1 < argv.length) {
         keypair = path.resolve(argv[++i]);
      } else if (arg === '--program-id' && i + 1 < argv.length) {
         programId = argv[++i];
      } else if (arg === '--dry-run') {
         dryRun = true;
      } else if (arg === '-h' || arg === '--help') {
         printUsage();
         process.exit(0);
      } else {
         throw new Error(`Unknown or incomplete argument: ${arg}`);
      }
   }

   if (!featuresRaw) {
      printUsage();
      throw new Error('--features is required (e.g. --features staging)');
   }

   const features = featuresRaw
      .split(',')
      .map((f) => f.trim())
      .filter(Boolean);
   if (features.length === 0) {
      throw new Error('--features must not be empty');
   }

   return { features, url, keypair, programId, dryRun };
}

function resolveTarget(parsed: ParsedArgs) {
   const hasMainnet = parsed.features.includes('mainnet');
   const hasStaging = parsed.features.includes('staging');
   const hasDevnet = parsed.features.includes('devnet');

   if (hasMainnet && (hasStaging || hasDevnet)) {
      throw new Error('Cannot combine mainnet with staging or devnet features');
   }

   const programId = parsed.programId ?? (hasStaging ? PROGRAM_ID_STAGING : PROGRAM_ID_CANONICAL);
   const url = parsed.url ?? (hasMainnet ? 'mainnet-beta' : 'devnet');

   const cargoFeatures = parsed.features.includes('bpf-entrypoint')
      ? parsed.features
      : ['bpf-entrypoint', ...parsed.features];

   const buildArgs = [
      'build-sbf',
      '--arch',
      'v3',
      '--manifest-path',
      MANIFEST_PATH,
      ...(hasMainnet ? ['--no-default-features'] : []),
      '--features',
      cargoFeatures.join(','),
   ];

   const deployArgs = [
      'program',
      'deploy',
      SO_PATH,
      '--program-id',
      programId,
      '--keypair',
      parsed.keypair,
      '--url',
      url,
   ];

   return { buildArgs, deployArgs, programId, url };
}

function runStep(
   cmd: string,
   args: string[],
   env: Record<string, string | undefined>,
   dryRun: boolean,
) {
   console.log(`> ${cmd} ${args.join(' ')}`);
   if (dryRun) {
      return;
   }
   const proc = Bun.spawnSync([cmd, ...args], {
      cwd: REPO_ROOT,
      env,
      stdout: 'inherit',
      stderr: 'inherit',
   });
   if (proc.exitCode !== 0) {
      throw new Error(`${cmd} exited with code ${proc.exitCode}`);
   }
}

function main() {
   const parsed = parseArgs(process.argv.slice(2));
   const { buildArgs, deployArgs, programId, url } = resolveTarget(parsed);

   console.log('=== Aggregator Build & Deploy ===');
   console.log('Features  :', parsed.features.join(','));
   console.log('Program ID:', programId);
   console.log('Cluster   :', url);
   console.log('Keypair   :', parsed.keypair);

   const cleanEnv: Record<string, string | undefined> = { ...process.env };
   delete cleanEnv.CARGO_TARGET_DIR;

   runStep(
      'cargo',
      buildArgs,
      cleanEnv,
      parsed.dryRun,
   );
   runStep(
      'solana',
      deployArgs,
      cleanEnv,
      parsed.dryRun,
   );
}

main();
