This example market maker is here as an example, only because it took AI 5 minutes to replicate the Pinocchio version into Anchor. I have never written Anchor code before so I have no idea if this is actually good. Because the aggregator requires some non-Anchor account structs/seeds/discriminators/etc, things are a bit hacky. Tbh, I have no idea why you would be writing with Anchor if you are building a market maker - the market updates would have thousands of CUs, instead of 10s like you can get writing slightly lower level code.

**Aggregator wiring:** local wrappers live in `sdk/ts/src/aggregator.ts` (re-exporting from the main aggregator SDK in `aggregator/sdk/ts/src/`). After `init_program` / `create_token_account`, call aggregator `register_mm`, then `init_mm_mint_vault` per mint. For RFQ, set `rfq_signer` on `MmAccountConfig`. Quote / RFQ CPIs pass `frontend` at index 1 without the signer bit (`system_program` if omitted or tracking-only) — keep it as `UncheckedAccount`, never `Signer`.

See also: [MM CPI Spec](../docs/reference/mm-cpi-spec.md) and [Deploy your first market maker](../docs/tutorials/mm-deploy-first-maker.md).

## License

This template may be used commercially by market makers building and quoting on the SPAMM platform. See [`LICENSE`](../LICENSE).
