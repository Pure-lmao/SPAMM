import { getAddressEncoder, type Address } from '@solana/kit';

import {
   CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
   INIT_PROGRAM_IX_DISCRIMINATOR,
   PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR,
   SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR,
   SET_RFQ_SIGNER_IX_DISCRIMINATOR,
   WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR,
} from './constants';

const addressEncoder = getAddressEncoder();

function concat(parts: Uint8Array[]): Uint8Array {
   const len = parts.reduce((n, p) => n + p.length, 0);
   const out = new Uint8Array(len);
   let offset = 0;
   for (const part of parts) {
      out.set(part, offset);
      offset += part.length;
   }
   return out;
}

function encodeU64Le(value: bigint): Uint8Array {
   const out = new Uint8Array(8);
   let n = value;
   for (let i = 0; i < 8; i++) {
      out[i] = Number(n & 0xffn);
      n >>= 8n;
   }
   return out;
}

function withDisc(disc: number, body: Uint8Array): Uint8Array {
   return concat([Uint8Array.of(disc), body]);
}

export function encodeInitProgramIxData(admin: Address, rfqSigner: Address): Uint8Array {
   return withDisc(
      INIT_PROGRAM_IX_DISCRIMINATOR,
      concat([
         new Uint8Array(addressEncoder.encode(admin)),
         new Uint8Array(addressEncoder.encode(rfqSigner)),
      ]),
   );
}

export function encodeSetRfqSignerIxData(): Uint8Array {
   return Uint8Array.of(SET_RFQ_SIGNER_IX_DISCRIMINATOR);
}

export function encodeCreateTokenAccountIxData(): Uint8Array {
   return Uint8Array.of(CREATE_TOKEN_ACCOUNT_IX_DISCRIMINATOR);
}

export function encodeSetAllowRfqWithoutPdasIxData(allowRfqWithoutPdas: boolean): Uint8Array {
   return Uint8Array.of(SET_ALLOW_RFQ_WITHOUT_PDAS_IX_DISCRIMINATOR, allowRfqWithoutPdas ? 1 : 0);
}

export function encodeWithdrawIxData(amount?: bigint): Uint8Array {
   if (amount === undefined) {
      return Uint8Array.of(WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR);
   }
   return withDisc(WITHDRAW_FROM_TOKEN_ACCOUNT_IX_DISCRIMINATOR, encodeU64Le(amount));
}

export function encodeFillRfqIxData(discriminator: number, amountToSend: bigint): Uint8Array {
   return withDisc(discriminator, encodeU64Le(amountToSend));
}

/** `pull_liability_shortfall`: discriminator 132 + `amount` u64 LE. */
export function encodePullLiabilityShortfallIxData(amount: bigint): Uint8Array {
   return withDisc(PULL_LIABILITY_SHORTFALL_IX_DISCRIMINATOR, encodeU64Le(amount));
}
