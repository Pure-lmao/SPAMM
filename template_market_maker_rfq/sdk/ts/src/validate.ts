const U64_MAX = 0xffff_ffff_ffff_ffffn;

export function assertU64(amount: bigint, label: string): void {
   if (amount < 0n || amount > U64_MAX) {
      throw new RangeError(`${label} must fit in a u64`);
   }
}

export function assertPositiveU64(amount: bigint, label: string): void {
   assertU64(amount, label);
   if (amount === 0n) {
      throw new RangeError(`${label} must be > 0`);
   }
}
