# Aggregator instruction coverage matrix

Mollusk suite beside this file. `H` = happy path with post-state / token deltas. `E` = exact `SpammError` or `ProgramError`. `B` = both sides of a numeric/time boundary. `L` = multi-ix lifecycle on one `Env`. Compute samples live in `cu_ledger.md`. Covers all 87 aggregator router discriminators.

| Instruction | H | E | B | L | Notes |
|---|---|---|---|---|---|
| `init_program` (`0`) | x | x | | | Wrong authority / already-init in `ix_init_program` |
| `change_config_status` (`1`) | x | x | | x | Pause matrix in `ix_business_rules` |
| `register_mm` (`2`) / `deregister_mm` (`3`) | x | x | | x | Extra program-id copies in `ix_account_budget` |
| `init_mm_mint_vault` (`4`) / `close_mm_mint_vault` (`5`) | x | x | | x | Stored payer checks on `ProofSessionPda`/`DeltaStagePda` |
| `set_mm_blacklist` (`6`) | x | x | | x | Blacklist gating on fills |
| `set_live_cashout_delay` (`7`) / `set_live_rollback_bucket_secs` (`8`) | x | x | x | x | Admin delay/bucket updates |
| `transfer_authority` (`9`) | x | x | | x | Authority transfer + negative/post-transfer checks |
| `fill_bet` (`10`) | x | x | x | x | `MIN_BET_AMOUNT`; 2-MM fill; adversarial skip/fallthrough |
| `fill_parlay` (`11`) | x | x | x | | 2-leg + 20-leg safe odds; sub-1.0x rejection; adversarial slippage |
| `fill_rfq_bet` (`12`) | x | x | x | | Expiry; `MmNotRegistered`; `allow_rfq_without_pdas`; `[0u8; 32]` key reject |
| `fill_rfq_parlay` (`13`) | x | x | x | | 40-leg product; sub-1.0x rejection |
| `freebet_fill_bet` (`14`) / `freebet_fill_parlay` (`15`) | x | x | x | x | Allowlist, odds, legs, used, expire |
| `freebet_fill_rfq_bet` (`16`) / `freebet_fill_rfq_parlay` (`17`) | x | x | x | x | Allowlist, odds, legs, used, expire |
| `boosted_fill_bet` (`18`) / `boosted_fill_parlay` (`19`) | x | x | x | x | Boost lifecycle in `ix_mint_and_boost` |
| `boosted_fill_rfq_bet` (`20`) / `boosted_fill_rfq_parlay` (`21`) | x | x | x | x | RFQ boost lifecycle in `ix_mint_and_boost` |
| `fill_cashout` (`40`) / `fill_parlay_cashout` (`41`) | x | x | x | x | Amount 0 / over remaining; live delay; odds drift |
| `fill_rfq_cashout` (`42`) / `fill_rfq_parlay_cashout` (`43`) | x | x | x | | Cashout RFQ expiry −1 / expiry; `allow_rfq_without_pdas` |
| `claim_cashout_escrow` (`44`) / `revert_cashout` (`45`) | x | x | x | | `created_at + LIVE_CASHOUT_DELAY`; deficit-tolerant late revert |
| `post_event_result` (`102`) / `post_market_result` (`103`) | x | x | x | x | Deterministic grading, `HalfWin`/`Push` validation |
| `rollback_bet` (`104`) | x | x | x | x | On-time & late rollbacks (Mode 0/1 deficit recording) |
| `apply_results_to_parlay` (`105`) | x | x | x | x | Normal & negated parlays |
| `close_old_result` (`106`) | x | x | x | x | `EventResultPda` & `MarketResultPda` closure |
| `post_event_seq` (`107`) | x | x | x | x | Append-only seq windows; `lo == count` tail rejection |
| `settle_bet` (`110`) / `settle_parlay` (`111`) | x | x | | x | `InvalidCashout` on cashed-out tickets; closed `user_ata` on 0-payout |
| `settle_freebet` (`112`) / `settle_freebet_parlay` (`113`) | x | x | | x | Closed `user_ata` on 0-payout; freebet settle map |
| `settle_boosted_bet` (`114`) / `settle_boosted_parlay` (`115`) | x | x | | x | Boost top-up & reinstate |
| `create_netting_account` (`128`) / `close_netting_account` (`129`) | x | x | x | x | Grids/staircases/fight grid lifecycle |
| `set_netting_operator_approved` (`130`) | x | x | | x | Approved operator allowlist |
| `crank_live_netting` (`131`) | x | x | x | x | Live crank; rejects `has_live_escrow == true` |
| `set_netting_route_freeze` (`132`) | x | x | | x | Mode 2 route freeze |
| `set_vault_portfolio_mode` (`133`) | x | x | | x | Mode 0/1/2 switching |
| `grow_active_book` (`134`) / `compact_active_book` (`135`) / `close_active_book` (`136`) | x | x | x | x | Chunked growth/compaction |
| `snapshot_portfolio` (`137`) / `apply_log_delta` (`138`) | x | x | x | x | Rolling SHA-256 log sync |
| `grow_mode1_log_buf` (`139`) | x | x | | x | `NRB1` ring buffer growth |
| `start_proof_session` (`140`) / `start_island` (`141`) / `step_verify_tree` (`142`) | x | x | x | x | CU-bounded DFS + `LeafGridChunk` |
| `finalize_proof_session` (`143`) / `abort_proof_session` (`144`) | x | x | x | x | `#2A` catch-up & abort |
| `stage_log_delta` (`145`) / `commit_staged_deltas` (`146`) / `abort_delta_stage` (`147`) | x | x | x | x | Multi-tx delta staging |
| `grow_proof_session` (`148`) / `close_proof_session` (`149`) | x | x | x | x | Stored payer refund on close |
| `emit_mode1_log` (`153`) | x | | | x | Self-CPI compact log event |
| `carry_clean_islands` (`154`) / `cache_last_island` (`155`) | x | x | x | x | Incremental island caching |
| `migrate_bet_mode0_to_mode1` (`156`) / `migrate_bet_mode1_to_mode0` (`157`) | x | x | x | x | Bidirectional Mode 2 single migration |
| `migrate_parlay_mode0_to_mode1` (`158`) / `migrate_parlay_mode1_to_0` (`159`) | x | x | x | x | Bidirectional Mode 2 parlay migration |
| `withdraw_from_liability_account` (`160`) | x | x | | x | Blocked while paused / open liability |
| `init_promo_issuer` (`170`) / `remove_promo_issuer` (`171`) | x | x | | x | Issuer lifecycle |
| `withdraw_freebet_funds` (`172`) | x | x | | x | Issuer withdrawal |
| `create_promo_issuer_ata` (`173`) / `close_promo_issuer_ata` (`174`) | x | x | | x | Issuer ATA lifecycle |
| `issue_freebet` (`175`) / `revoke_freebet` (`176`) | x | x | x | x | Freebet voucher lifecycle |
| `issue_boost` (`177`) / `revoke_boost` (`178`) | x | x | x | x | Boost voucher lifecycle |
| `get_quote_proxy` (`200`) / `get_parlay_quote_proxy` (`201`) | x | | | | Account budget packing |
| `get_market_quotes_proxy` (`202`) | x | | | | Account budget packing |
| `get_cashout_quote_proxy` (`203`) / `get_parlay_cashout_quote_proxy` (`204`) | x | | | | Account budget packing |
| `message` (`253`) / `write_arbitrary_data` (`254`) / `force_close_pda` (`255`) | x | x | | | Utility & debug instructions |

Host `#[cfg(test)]` math (odds, parlay product, `split_fillers`, liability shortfall, freebet settle map) lives next to the helpers under `aggregator/program/src/helpers/`.
