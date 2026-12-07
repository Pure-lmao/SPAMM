import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const target = (process.argv[2] ?? "").trim().toLowerCase();
if (target !== "devnet" && target !== "mainnet") {
   console.error(`copy-spa-404: expected "devnet" or "mainnet" argument (got ${JSON.stringify(process.argv[2])})`);
   process.exit(1);
}

const distDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../dist", target);
const indexPath = path.join(distDir, "index.html");
const notFoundPath = path.join(distDir, "404.html");

if (!fs.existsSync(indexPath)) {
   console.error(`copy-spa-404: dist/${target}/index.html not found — run vite build first`);
   process.exit(1);
}

fs.copyFileSync(indexPath, notFoundPath);
console.log(`copy-spa-404: wrote dist/${target}/404.html for Cloudflare Pages client routes`);
