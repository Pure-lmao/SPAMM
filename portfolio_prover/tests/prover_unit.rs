use std::collections::HashSet;

use pinocchio::Address;
use portfolio_prover::{
   BookMirror, DeltaEvent, FinderConfig, InnerInstructionEvent, MirrorLegInput, Mode1LogEvent,
   RunCycleConfig, build_proof_plan_from_state, decode_NV1L_bytes,
   decode_emit_mode1_log_ix_data, derive_vault_pdas, encode_NV1L_event, find_portfolio_proof,
   find_portfolio_proof_with_config, order_and_verify_log_gap,
   parse_NV1L_from_inner_instructions,
};
use spamm_aggregator::{
   ID as PROGRAM_ID,
   constants::MAX_RFQ_PARLAY_LEGS,
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
      ACTIVE_BOOK_ROWS_DISCRIMINATOR, ActiveBookHeader, ActiveBookLegsHeader, BOOK_LEG_LEN,
      BOOK_ROW_LEN, BookLeg, BookRow, EventId, LOG_OP_ADD, LOG_OP_REMOVE, LOG_OP_ROLLBACK,
      MM_ENCUMBRANCE_PDA_LEN, MODE1_LOG_ADD_PREFIX_LEN, MODE1_LOG_HEADER_LEN,
      MODE1_LOG_ROLLBACK_PREFIX_LEN, MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING,
      TICKET_KIND_PARLAY, TICKET_KIND_SINGLE, compute_book_row_ticket_type_hash, fold_log_hash,
      fold_rollback_log_hash, get_or_add_book_operator, write_book_leg, write_book_row,
   },
};
use zeropod::Layout;

fn addr(seed: u8) -> Address {
   Address::new_from_array([seed; 32])
}

fn soccer_event(event: u64, league: u16) -> EventId {
   EventId {
      event,
      league,
      sport: 1,
   }
}

fn make_leg(
   event_id: EventId,
   mkt: u16,
   side: u8,
   operator: Address,
   rollback_deadline: u64,
   odds_scaled: u32,
) -> MirrorLegInput {
   MirrorLegInput {
      event_id,
      player: 0,
      mkt,
      period: 1,
      operator,
      side,
      rollback_deadline,
      odds_scaled,
   }
}

fn hash_legs(kind: u8, legs: &[MirrorLegInput]) -> [u8; 32] {
   let mut ops: Vec<Address> = Vec::new();
   let mut blegs = Vec::with_capacity(legs.len());
   for l in legs {
      let op_idx = if let Some(p) = ops.iter().position(|x| *x == l.operator) {
         p as u8
      } else {
         ops.push(l.operator);
         (ops.len() - 1) as u8
      };
      blegs.push(BookLeg {
         event_id: l.event_id,
         player: l.player,
         mkt: l.mkt,
         period: l.period,
         operator_idx: op_idx,
         side: l.side,
         rollback_deadline: l.rollback_deadline,
         odds_scaled: l.odds_scaled,
      });
   }
   compute_book_row_ticket_type_hash(kind, &blegs, &ops).unwrap()
}

#[test]
fn NV1L_roundtrip_single_40leg_and_remove() {
   let enc_pda = addr(7);
   let op = addr(42);

   // 1. Single ADD (156 bytes)
   let single_legs = vec![make_leg(soccer_event(100, 1), 1, 0, op, 0, 0)];
   let single_tth = hash_legs(TICKET_KIND_SINGLE, &single_legs);
   let ev_single = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_pda,
      seq: 1,
      stake: 1_000_000,
      reserved_profit: 1_500_000,
      ticket_type_hash: single_tth,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: single_legs,
   };
   let raw_single = encode_NV1L_event(&ev_single).unwrap();
   assert_eq!(raw_single.len(), MODE1_LOG_ADD_PREFIX_LEN + 67);
   assert_eq!(decode_NV1L_bytes(&raw_single).unwrap(), ev_single);

   // 2. 40-leg RFQ parlay ADD
   let parlay_legs: Vec<MirrorLegInput> = (0..MAX_RFQ_PARLAY_LEGS)
      .map(|i| {
         make_leg(
            soccer_event(1000 + i as u64, 2),
            0,
            (i % 2) as u8,
            op,
            if i % 5 == 0 { 1_700_000_600 } else { 0 },
            12_500 + (i as u32) * 100,
         )
      })
      .collect();
   let parlay_tth = hash_legs(TICKET_KIND_PARLAY, &parlay_legs);
   let ev_parlay = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_pda,
      seq: 2,
      stake: 500_000,
      reserved_profit: 25_000_000,
      ticket_type_hash: parlay_tth,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_PARLAY,
      legs: parlay_legs,
   };
   let raw_parlay = encode_NV1L_event(&ev_parlay).unwrap();
   assert_eq!(raw_parlay.len(), MODE1_LOG_ADD_PREFIX_LEN + 40 * 67);
   assert_eq!(decode_NV1L_bytes(&raw_parlay).unwrap(), ev_parlay);

   // 3. REMOVE (94 bytes)
   let ev_remove = Mode1LogEvent {
      op: LOG_OP_REMOVE,
      encumbrance_pda: enc_pda,
      seq: 3,
      stake: 1_000_000,
      reserved_profit: 1_500_000,
      ticket_type_hash: single_tth,
      from_ticket_type_hash: [0u8; 32],
      kind: 0,
      legs: Vec::new(),
   };
   let raw_remove = encode_NV1L_event(&ev_remove).unwrap();
   assert_eq!(raw_remove.len(), MODE1_LOG_HEADER_LEN);
   assert_eq!(decode_NV1L_bytes(&raw_remove).unwrap(), ev_remove);

   // 4. Reject tampered magic / version / hash / length
   let mut bad_magic = raw_remove.clone();
   bad_magic[0] = b'X';
   assert!(decode_NV1L_bytes(&bad_magic).is_err());

   let mut bad_ver = raw_remove.clone();
   bad_ver[4] = 9;
   assert!(decode_NV1L_bytes(&bad_ver).is_err());

   let mut bad_hash = raw_single.clone();
   bad_hash[62] ^= 0xff;
   assert!(decode_NV1L_bytes(&bad_hash).is_err());

   assert!(decode_NV1L_bytes(&raw_remove[..40]).is_err());
}

#[test]
fn NV1L_log_parsing_filtering_dedup_and_hash_verification() {
   let enc_a = addr(11);
   let enc_b = addr(22);
   let op = addr(33);

   let leg1 = vec![make_leg(soccer_event(1, 1), 0, 0, op, 0, 0)];
   let tth1 = hash_legs(TICKET_KIND_SINGLE, &leg1);
   let leg2 = vec![make_leg(soccer_event(1, 1), 0, 1, op, 0, 0)];
   let tth2 = hash_legs(TICKET_KIND_SINGLE, &leg2);

   let ev1 = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_a,
      seq: 1,
      stake: 100,
      reserved_profit: 200,
      ticket_type_hash: tth1,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: leg1.clone(),
   };
   let ev2 = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_a,
      seq: 2,
      stake: 150,
      reserved_profit: 300,
      ticket_type_hash: tth2,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: leg2,
   };
   let ev_other_vault = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_b,
      seq: 1,
      stake: 999,
      reserved_profit: 999,
      ticket_type_hash: tth1,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: leg1,
   };
   let ev3 = Mode1LogEvent {
      op: LOG_OP_REMOVE,
      encumbrance_pda: enc_a,
      seq: 3,
      stake: 100,
      reserved_profit: 200,
      ticket_type_hash: tth1,
      from_ticket_type_hash: [0u8; 32],
      kind: 0,
      legs: Vec::new(),
   };

   let h1 = fold_log_hash(&[0u8; 32], LOG_OP_ADD, &tth1, 100, 200);
   let h2 = fold_log_hash(&h1, LOG_OP_ADD, &tth2, 150, 300);
   let h3 = fold_log_hash(&h2, LOG_OP_REMOVE, &tth1, 100, 200);

   let agg_id = Address::new_from_array([99u8; 32]);
   let other_prog = Address::new_from_array([88u8; 32]);
   let wrap = |ev: &Mode1LogEvent| {
      let mut data = vec![spamm_aggregator::instructions::portfolio::emit_mode1_log::EMIT_MODE1_LOG_IX_DISCRIMINATOR];
      data.extend_from_slice(&encode_NV1L_event(ev).unwrap());
      data
   };

   // Simulate out-of-order + duplicate + unrelated program + unrelated vault inner instructions.
   let inner_ixs = vec![
      InnerInstructionEvent {
         program_id: other_prog,
         data: wrap(&ev1),
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: vec![1, 2, 3],
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: wrap(&ev3),
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: wrap(&ev_other_vault),
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: wrap(&ev1),
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: wrap(&ev2),
      },
      InnerInstructionEvent {
         program_id: agg_id,
         data: wrap(&ev2),
      },
   ];

   let parsed = parse_NV1L_from_inner_instructions(&inner_ixs, &agg_id, Some(&enc_a));
   assert_eq!(parsed.len(), 4);
   assert!(decode_emit_mode1_log_ix_data(&inner_ixs[1].data).is_err());

   let ordered = order_and_verify_log_gap(parsed.clone(), 0, [0u8; 32], 3, h3).unwrap();
   assert_eq!(ordered.len(), 3);
   assert_eq!(ordered[0].seq, 1);
   assert_eq!(ordered[1].seq, 2);
   assert_eq!(ordered[2].seq, 3);

   // Tampered target hash must fail.
   let mut wrong_h3 = h3;
   wrong_h3[0] ^= 1;
   assert!(order_and_verify_log_gap(parsed, 0, [0u8; 32], 3, wrong_h3).is_err());
}

#[test]
fn hydrate_book_mirror_from_onchain_accounts_and_apply_NV1L() {
   let op = addr(55);
   let mut rows_buf = vec![0u8; ACTIVE_BOOK_HEADER_LEN + 2 * BOOK_ROW_LEN];
   let mut legs_buf = vec![0u8; ACTIVE_BOOK_LEGS_HEADER_LEN + 2 * BOOK_LEG_LEN];

   let synced_hash = [0xabu8; 32];
   {
      let hdr = unsafe { ActiveBookHeader::view_unchecked_mut(&mut rows_buf[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_discriminator(ACTIVE_BOOK_ROWS_DISCRIMINATOR).unwrap();
      hdr.set_bump(254).unwrap();
      hdr.set_synced_seq(10).unwrap();
      hdr.set_synced_log_hash(&synced_hash).unwrap();
      hdr.set_num_rows(2).unwrap();
      hdr.set_live_rows(1).unwrap();
      hdr.set_leg_pool_len(2).unwrap();
   }
   let op_idx = get_or_add_book_operator(&mut rows_buf, &op).unwrap();
   assert_eq!(op_idx, 0);

   {
      let lhdr = unsafe {
         ActiveBookLegsHeader::view_unchecked_mut(&mut legs_buf[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      lhdr.set_discriminator(ACTIVE_BOOK_LEGS_DISCRIMINATOR).unwrap();
      lhdr.set_bump(253).unwrap();
   }

   let leg0 = BookLeg {
      event_id: soccer_event(50, 1),
      player: 0,
      mkt: 0,
      period: 1,
      operator_idx: 0,
      side: 0,
      rollback_deadline: 0,
      odds_scaled: 0,
   };
   let leg1 = BookLeg {
      event_id: soccer_event(50, 1),
      player: 0,
      mkt: 0,
      period: 1,
      operator_idx: 0,
      side: 1,
      rollback_deadline: 0,
      odds_scaled: 0,
   };
   let tth0 = compute_book_row_ticket_type_hash(TICKET_KIND_SINGLE, &[leg0], &[op]).unwrap();
   let tth1 = compute_book_row_ticket_type_hash(TICKET_KIND_SINGLE, &[leg1], &[op]).unwrap();

   // Row 0 is live, Row 1 is dead (previously settled) — hydration must index BOTH in row_by_hash.
   write_book_leg(&mut legs_buf, 0, &leg0).unwrap();
   write_book_leg(&mut legs_buf, 1, &leg1).unwrap();
   write_book_row(
      &mut rows_buf,
      0,
      &BookRow {
         ticket_type_hash: tth0,
         stake: 1_000,
         reserved_profit: 1_000,
         modified_win_max_profit: 0,
         leg_start: 0,
         num_legs: 1,
         flags: 0,
         island_id: u16::MAX,
      },
   )
   .unwrap();
   write_book_row(
      &mut rows_buf,
      1,
      &BookRow {
         ticket_type_hash: tth1,
         stake: 0,
         reserved_profit: 0,
         modified_win_max_profit: 0,
         leg_start: 1,
         num_legs: 1,
         flags: 0,
         island_id: u16::MAX,
      },
   )
   .unwrap();

   let mut mirror = BookMirror::from_onchain_accounts(&rows_buf, &legs_buf).unwrap();
   assert_eq!(mirror.synced_seq, 10);
   assert_eq!(mirror.synced_log_hash, synced_hash);
   assert_eq!(mirror.rows.len(), 2);
   assert_eq!(mirror.dead_row_count(), 1);
   assert_eq!(mirror.gross_profit(), 1_000);

   // Revive dead row 1 via ADD, then settle row 0 via RemoveByHash (NV1L REMOVE).
   let ev_revive = DeltaEvent::Add {
      kind: TICKET_KIND_SINGLE,
      stake: 500,
      reserved_profit: 500,
      legs: vec![make_leg(soccer_event(50, 1), 0, 1, op, 0, 0)],
   };
   let ev_settle = DeltaEvent::RemoveByHash {
      ticket_type_hash: tth0,
      stake: 1_000,
      reserved_profit: 1_000,
   };
   assert_eq!(mirror.needed_growth_for_events(&[ev_revive.clone(), ev_settle.clone()]), (0, 0));
   let chunks = mirror.apply_events_and_encode_deltas(&[ev_revive, ev_settle], 900);
   assert_eq!(chunks.len(), 1);
   assert_eq!(mirror.synced_seq, 12);
   assert_eq!(mirror.rows.len(), 2);
   assert_eq!(mirror.rows[0].reserved_profit, 0);
   assert_eq!(mirror.rows[1].reserved_profit, 500);
   assert_eq!(mirror.gross_profit(), 500);
}

#[test]
fn cluster_aware_oversized_island_splitting_keeps_opposing_bets_together() {
   let op = addr(9);
   let mut approved = HashSet::new();
   approved.insert(op);

   let mut book = BookMirror::new();
   let mut events = Vec::new();

   // Create 150 distinct events across 3 leagues (each with Home + Away = 300 opposing singles),
   // interleaved so Home(i) and Away(i) are 150 rows apart in insertion order, and bridged into
   // ONE giant connected component by a single chain of 2-leg parlays across adjacent events.
   for i in 0..150u64 {
      let league = (i % 3) as u16 + 1;
      events.push(DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_000,
         legs: vec![make_leg(soccer_event(1000 + i, league), 0, 0, op, 0, 0)],
      });
   }
   for i in 0..150u64 {
      let league = (i % 3) as u16 + 1;
      events.push(DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_000,
         legs: vec![make_leg(soccer_event(1000 + i, league), 0, 1, op, 0, 0)],
      });
   }
   // Add 149 tiny bridging parlays linking event i -> event i+1 so Union-Find forms 1 giant
   // 449-row component (> MAX_ISLAND_ROWS = 256).
   for i in 0..149u64 {
      let l1 = (i % 3) as u16 + 1;
      let l2 = ((i + 1) % 3) as u16 + 1;
      events.push(DeltaEvent::Add {
         kind: TICKET_KIND_PARLAY,
         stake: 1,
         reserved_profit: 2,
         legs: vec![
            make_leg(soccer_event(1000 + i, l1), 0, 0, op, 0, 15_000),
            make_leg(soccer_event(1000 + i + 1, l2), 0, 0, op, 0, 15_000),
         ],
      });
   }

   book.apply_events_and_encode_deltas(&events, 4096);
   assert_eq!(book.live_row_indices().len(), 449);

   let plan = find_portfolio_proof_with_config(&book, &approved, &FinderConfig::production(128));
   assert!(plan.islands.len() >= 2);
   for isl in &plan.islands {
      assert!(isl.global_rows.len() <= 256);
   }

   // Verify opposing Home/Away singles for almost every event landed in the SAME sub-island!
   let mut row_to_island = vec![usize::MAX; book.rows.len()];
   for (isl_idx, isl) in plan.islands.iter().enumerate() {
      for &gi in &isl.global_rows {
         row_to_island[gi as usize] = isl_idx;
      }
   }
   let mut same_island_pairs = 0usize;
   for i in 0..150usize {
      if row_to_island[i] == row_to_island[150 + i] {
         same_island_pairs += 1;
      }
   }
   assert_eq!(
      same_island_pairs, 150,
      "all 150 opposing Home/Away pairs should stay in the same sub-island"
   );
   // Total-payout Option B: 150 pairs * (1000 stake + 1000 profit = 2000) + 149 bridges * 3 = 300,447
   // vs 600,447 gross total payout (0 net MM capital across all 150 balanced pairs!).
   assert!(
      plan.total_c <= 301_000,
      "expected total-payout netting across all 150 events, got {}",
      plan.total_c
   );
}

#[test]
fn leaf_sum_islands_coalesce_and_bridged_multi_league_book_nets_cleanly() {
   let op = addr(21);
   let rogue = addr(99);
   let mut approved = HashSet::new();
   approved.insert(op);

   let mut book = BookMirror::new();
   let mut events = Vec::new();

   // Two independent 4-game balanced 16-parlay blocks (League 1 + League 2), bridged by a single
   // 8-leg longshot, plus 10 unrelated unapproved-operator singles.
   let stake = 6_666_666u64;
   let profit = 99_999_990u64;
   for league in [1u16, 2u16] {
      let base = (league as u64) * 100;
      for mask in 0..16u8 {
         let legs: Vec<MirrorLegInput> = (0..4u64)
            .map(|g| make_leg(soccer_event(base + g, league), 101, (mask >> g) & 1, op, 0, 20_000))
            .collect();
         events.push(DeltaEvent::Add {
            kind: TICKET_KIND_PARLAY,
            stake,
            reserved_profit: profit,
            legs,
         });
      }
   }
   // Single 8-leg bridging longshot touching all 8 games across both leagues.
   let bridge_legs: Vec<MirrorLegInput> = (0..4u64)
      .map(|g| make_leg(soccer_event(100 + g, 1), 101, 0, op, 0, 12_000))
      .chain((0..4u64).map(|g| make_leg(soccer_event(200 + g, 2), 101, 0, op, 0, 12_000)))
      .collect();
   events.push(DeltaEvent::Add {
      kind: TICKET_KIND_PARLAY,
      stake: 1_000_000,
      reserved_profit: 3_000_000,
      legs: bridge_legs,
   });
   // 10 unapproved-operator singles (each trivial LeafSum -> must coalesce into 1 island!).
   for i in 0..10u64 {
      events.push(DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000_000,
         reserved_profit: 1_000_000,
         legs: vec![make_leg(soccer_event(500 + i, 3), 101, 0, rogue, 0, 0)],
      });
   }

   book.apply_events_and_encode_deltas(&events, 4096);
   let gross = book.gross_total_payout();
   let plan = find_portfolio_proof(&book, &approved, 256);

   // Each 4-game block: max(single 16x payout = 106.67M, Cancel 16 * 6.67M = 106.67M) = 106.67M!
   // Plus bridge (4M) + 10 rogue singles (20M) = ~237.3M vs ~3,437M gross total payout (> 93% reduction!).
   let block_payout = stake + profit;
   assert!(
      plan.total_c <= 2 * block_payout + 24_000_000,
      "expected >93% reduction across bridged leagues: gross={gross}, cap={}",
      plan.total_c
   );
   // All 10 unapproved singles must coalesce into a single LeafSum island (total islands <= 4).
   assert!(
      plan.islands.len() <= 4,
      "expected coalesced islands (<= 4), got {}",
      plan.islands.len()
   );
}

#[test]
fn rollout_lb_and_tolerance_match_exact_4game_16parlay_book() {
   let op = addr(19);
   let mut approved = HashSet::new();
   approved.insert(op);

   let mut book = BookMirror::new();
   let mut events = Vec::new();
   // 4 games, all 16 combinations at 2.0x per leg (`2^4 = 16x`, stake = 6_666_666, profit = 100_000_000).
   let stake = 6_666_666u64;
   let profit = 99_999_990u64;
   for mask in 0..16u8 {
      let mut legs = Vec::with_capacity(4);
      for g in 0..4u64 {
         let side = (mask >> g) & 1;
         // Non-pushable 2-way half-line spread (`mkt = 101`, AH -0.5, 2.0x = 20_000).
         legs.push(make_leg(soccer_event(200 + g, 1), 101, side, op, 0, 20_000));
      }
      events.push(DeltaEvent::Add {
         kind: TICKET_KIND_PARLAY,
         stake,
         reserved_profit: profit,
         legs,
      });
   }
   book.apply_events_and_encode_deltas(&events, 4096);
   let gross_payout = stake + profit;
   assert_eq!(book.gross_total_payout(), 16 * gross_payout);

   let exact = find_portfolio_proof(&book, &approved, 256);
   // 16 parlays of stake=6_666_666 each -> on Cancel sum(stakes) = 106_666_656 == stake + profit!
   assert_eq!(exact.total_c, gross_payout);

   let prod = find_portfolio_proof_with_config(&book, &approved, &FinderConfig::production(256));
   assert_eq!(prod.total_c, gross_payout);

   // CU-aware chunker splits cleanly without dropping ops.
   let chunks = prod.islands[0].encode_step_chunks_for_cu(&book, 120_000, 800, 0);
   assert!(!chunks.is_empty());
}

#[test]
fn offline_plan_json_and_signed_legacy_tx_verify() {
   let mm = addr(3);
   let mint = addr(4);
   let op = addr(5);
   #[cfg(feature = "rpc")]
   let kp = solana_keypair::Keypair::new_from_array([7u8; 32]);
   #[cfg(feature = "rpc")]
   let authority = {
      use solana_signer::Signer;
      Address::new_from_array(kp.pubkey().to_bytes())
   };
   #[cfg(not(feature = "rpc"))]
   let authority = addr(7);
   let pdas = derive_vault_pdas(&PROGRAM_ID, &mm, &mint);

   let leg_h = vec![make_leg(soccer_event(10, 1), 0, 0, op, 0, 0)];
   let leg_a = vec![make_leg(soccer_event(10, 1), 0, 1, op, 0, 0)];
   let tth_h = hash_legs(TICKET_KIND_SINGLE, &leg_h);
   let tth_a = hash_legs(TICKET_KIND_SINGLE, &leg_a);
   let h1 = fold_log_hash(&[0u8; 32], LOG_OP_ADD, &tth_h, 1_000, 1_000);
   let h2 = fold_log_hash(&h1, LOG_OP_ADD, &tth_a, 1_000, 1_000);

   let NV1L = vec![
      Mode1LogEvent {
         op: LOG_OP_ADD,
         encumbrance_pda: pdas.mm_encumbrance_pda,
         seq: 1,
         stake: 1_000,
         reserved_profit: 1_000,
         ticket_type_hash: tth_h,
         from_ticket_type_hash: [0u8; 32],
         kind: TICKET_KIND_SINGLE,
         legs: leg_h,
      },
      Mode1LogEvent {
         op: LOG_OP_ADD,
         encumbrance_pda: pdas.mm_encumbrance_pda,
         seq: 2,
         stake: 1_000,
         reserved_profit: 1_000,
         ticket_type_hash: tth_a,
         from_ticket_type_hash: [0u8; 32],
         kind: TICKET_KIND_SINGLE,
         legs: leg_a,
      },
   ];

   let mut enc_data = vec![0u8; MM_ENCUMBRANCE_PDA_LEN];
   let mut enc_struct = MmEncumbrancePdaData::new(255, Address::default(), Address::default());
   enc_struct.portfolio_mode = PORTFOLIO_MODE_STREAMING;
   enc_struct.encumbrance_mode1 = 4_000;
   enc_struct.open_total_payout_mode1 = 4_000;
   enc_struct.seq = 2;
   enc_struct.log_hash = h2;
   zeropod::write(&enc_struct, &mut enc_data).unwrap();

   let mut approved = HashSet::new();
   approved.insert(op);

   let (plan, _) = build_proof_plan_from_state(
      &pdas,
      &authority,
      &authority,
      &approved,
      &enc_data,
      None,
      None,
      0,
      &NV1L,
      &RunCycleConfig::default(),
   )
   .unwrap();

   assert_eq!(plan.current_encumbrance, 4_000);
   assert_eq!(plan.projected_encumbrance, 2_000);
   assert_eq!(plan.estimated_savings, 2_000);
   assert_eq!(plan.island_count, 1);
   let labels: Vec<&str> = plan.instructions.iter().map(|ix| ix.label.as_str()).collect();
   assert_eq!(
      labels,
      vec![
         "grow_active_book",
         "snapshot_portfolio",
         "apply_log_delta",
         "start_proof_session",
         "start_island",
         "step_verify_tree",
         "finalize_proof_session",
      ]
   );

   // Verify V1 multi-ix batching packs the entire 7-ix small proof into 1 single transaction!
   assert_eq!(plan.tx_batches.len(), 1);
   assert_eq!(plan.tx_batches[0].instructions.len(), 7);
   assert!(plan.tx_batches[0].estimated_wire_bytes <= 4_096);

   // Verify JSON roundtrip + Ed25519 legacy tx signing on the full multi-ix batch.
   let json = serde_json::to_string(&plan).unwrap();
   assert!(json.contains("\"apply_log_delta\""));
   assert!(json.contains("\"tx_batches\""));

   #[cfg(feature = "rpc")]
   {
      use solana_signer::Signer;
      use solana_transaction::Transaction;

      let solana_ixs: Vec<_> = plan.tx_batches[0]
         .instructions
         .iter()
         .map(|ix| ix.to_solana_instruction().unwrap())
         .collect();
      let tx = Transaction::new_signed_with_payer(
         &solana_ixs,
         Some(&kp.pubkey()),
         &[&kp],
         solana_transaction::Hash::new_from_array([0x42u8; 32]),
      );
      assert_eq!(tx.signatures.len(), 1);
      assert!(
         tx.signatures[0].verify(kp.pubkey().as_ref(), &tx.message_data()),
         "multi-ix batch signature must verify"
      );
   }
}

#[test]
fn leaf_event_staircase_nets_nfl_cross_line_spreads_totals_and_sgps() {
   let op = addr(77);
   let mut approved = HashSet::new();
   approved.insert(op);

   let nfl_ev = EventId {
      event: 9001,
      league: 10,
      sport: 2, // AmericanFootball
   };

   let mut book = BookMirror::new();
   let events = vec![
      // Home ML (mkt 0, side 0) vs Away ML (mkt 0, side 1)
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 900,
         legs: vec![make_leg(nfl_ev, 0, 0, op, 0, 0)],
      },
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_100,
         legs: vec![make_leg(nfl_ev, 0, 1, op, 0, 0)],
      },
      // Home -3.5 (mkt 193, side 0 -> 200 - 7) vs Away +6.5 (mkt 187, side 1 -> 200 - 13)
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_000,
         legs: vec![make_leg(nfl_ev, 193, 0, op, 0, 0)],
      },
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 800,
         legs: vec![make_leg(nfl_ev, 187, 1, op, 0, 0)],
      },
      // Over 44.5 (mkt 1089, side 0) vs Under 47.5 (mkt 1095, side 1)
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 950,
         legs: vec![make_leg(nfl_ev, 1089, 0, op, 0, 0)],
      },
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 950,
         legs: vec![make_leg(nfl_ev, 1095, 1, op, 0, 0)],
      },
      // SGP: Home -3.5 + Over 44.5
      DeltaEvent::Add {
         kind: TICKET_KIND_PARLAY,
         stake: 500,
         reserved_profit: 1_500,
         legs: vec![
            make_leg(nfl_ev, 193, 0, op, 0, 20_000),
            make_leg(nfl_ev, 1089, 0, op, 0, 20_000),
         ],
      },
   ];
   book.apply_events_and_encode_deltas(&events, 4096);
   let gross = book.gross_total_payout();
   let plan = find_portfolio_proof_with_config(&book, &approved, &FinderConfig::exact(128));

   assert_eq!(plan.islands.len(), 1);
   // Entire 7-row NFL cross-line + SGP island solves in a single LeafEventStaircase op!
   assert_eq!(plan.islands[0].ops.len(), 1);
   // Worst cell is margin in [4, 6] & total in [45, 47] where Home ML (1900) + Home -3.5 (2000)
   // + Away +6.5 (1800) + Over 44.5 (1950) + Under 47.5 (1950) + SGP (2000) = 11600 vs 13700 gross.
   assert_eq!(gross, 13_700);
   assert_eq!(plan.total_c, 11_600);
}

#[test]
fn bucketed_live_rollback_expiry_unlocks_netting_with_session_ts() {
   let op = addr(88);
   let mut approved = HashSet::new();
   approved.insert(op);

   let mut book = BookMirror::new();
   let events = vec![
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_000,
         legs: vec![make_leg(soccer_event(777, 1), 101, 0, op, 1_700_000_600, 0)],
      },
      DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_000,
         legs: vec![make_leg(soccer_event(777, 1), 101, 1, op, 1_700_000_600, 0)],
      },
   ];
   book.apply_events_and_encode_deltas(&events, 4096);

   // Before rollback_deadline (session_ts = 1_700_000_500 <= 1_700_000_600): both legs are still
   // rollbackable, so opposing stakes must both be reserved in worst-case (one wins = 2000,
   // opposing rolls back = 1000 -> total 3000 instead of 2000).
   let cfg_before = FinderConfig::production(64).with_session_ts(1_700_000_500);
   let plan_before = find_portfolio_proof_with_config(&book, &approved, &cfg_before);
   assert_eq!(plan_before.total_c, 3_000);

   // After rollback_deadline (session_ts = 1_700_000_601 > 1_700_000_600): both legs are
   // non-rollbackable, unlocking full total-payout netting -> 2000!
   let cfg_after = FinderConfig::production(64).with_session_ts(1_700_000_601);
   let plan_after = find_portfolio_proof_with_config(&book, &approved, &cfg_after);
   assert_eq!(plan_after.total_c, 2_000);
}

#[test]
fn NV1L_rollback_roundtrip_and_book_mirror_delta_ops() {
   use spamm_aggregator::instructions::portfolio::snapshot_and_delta::{
      DELTA_OP_ROLLBACK_EXISTING, DELTA_OP_ROLLBACK_NEW,
   };

   let enc_pda = addr(91);
   let op = addr(92);
   let old_legs = vec![make_leg(soccer_event(555, 1), 0, 0, op, 1_700_000_600, 0)];
   let new_legs = vec![make_leg(soccer_event(555, 1), 0, 0, op, u64::MAX, 0)];
   let from_tth = hash_legs(TICKET_KIND_SINGLE, &old_legs);
   let to_tth = hash_legs(TICKET_KIND_SINGLE, &new_legs);

   // 2 identical time-batched bets land in row 0, then rolled back one by one:
   // - 1st rollback emits DELTA_OP_ROLLBACK_NEW (row 0 -> new row 1)
   // - 2nd rollback emits DELTA_OP_ROLLBACK_EXISTING (row 0 -> existing row 1)
   let ev_add1 = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_pda,
      seq: 1,
      stake: 1_000,
      reserved_profit: 1_000,
      ticket_type_hash: from_tth,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: old_legs.clone(),
   };
   let ev_add2 = Mode1LogEvent {
      op: LOG_OP_ADD,
      encumbrance_pda: enc_pda,
      seq: 2,
      stake: 500,
      reserved_profit: 500,
      ticket_type_hash: from_tth,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: old_legs,
   };
   let ev_rb1 = Mode1LogEvent {
      op: LOG_OP_ROLLBACK,
      encumbrance_pda: enc_pda,
      seq: 3,
      stake: 1_000,
      reserved_profit: 1_000,
      ticket_type_hash: to_tth,
      from_ticket_type_hash: from_tth,
      kind: TICKET_KIND_SINGLE,
      legs: new_legs.clone(),
   };
   let ev_rb2 = Mode1LogEvent {
      op: LOG_OP_ROLLBACK,
      encumbrance_pda: enc_pda,
      seq: 4,
      stake: 500,
      reserved_profit: 500,
      ticket_type_hash: to_tth,
      from_ticket_type_hash: from_tth,
      kind: TICKET_KIND_SINGLE,
      legs: new_legs,
   };

   // Codec round-trip + tamper check on LOG_OP_ROLLBACK
   let raw_rb1 = encode_NV1L_event(&ev_rb1).unwrap();
   assert_eq!(raw_rb1.len(), MODE1_LOG_ROLLBACK_PREFIX_LEN + 67);
   assert_eq!(decode_NV1L_bytes(&raw_rb1).unwrap(), ev_rb1);
   let mut bad_rb = raw_rb1.clone();
   bad_rb[94] ^= 0x55; // tamper to_tth
   assert!(decode_NV1L_bytes(&bad_rb).is_err());

   // Rolling log hash verification across ADD + ADD + ROLLBACK + ROLLBACK
   let h1 = fold_log_hash(&[0u8; 32], LOG_OP_ADD, &from_tth, 1_000, 1_000);
   let h2 = fold_log_hash(&h1, LOG_OP_ADD, &from_tth, 500, 500);
   let h3 = fold_rollback_log_hash(&h2, &from_tth, &to_tth, 1_000, 1_000);
   let h4 = fold_rollback_log_hash(&h3, &from_tth, &to_tth, 500, 500);

   let ordered = order_and_verify_log_gap(
      vec![ev_rb2.clone(), ev_add1.clone(), ev_rb1.clone(), ev_add2.clone()],
      0,
      [0u8; 32],
      4,
      h4,
   )
   .unwrap();
   assert_eq!(ordered.len(), 4);

   // BookMirror growth & encoding check
   let mut mirror = BookMirror::new();
   let add_deltas = vec![
      DeltaEvent::from_NV1L(&ev_add1).unwrap(),
      DeltaEvent::from_NV1L(&ev_add2).unwrap(),
   ];
   mirror.apply_events_and_encode_deltas(&add_deltas, 4096);
   assert_eq!(mirror.rows.len(), 1);
   assert_eq!(mirror.rows[0].stake, 1_500);

   let rb_deltas = vec![
      DeltaEvent::from_NV1L(&ev_rb1).unwrap(),
      DeltaEvent::from_NV1L(&ev_rb2).unwrap(),
   ];
   let (grow_r, grow_l) = mirror.needed_growth_for_events(&rb_deltas);
   assert!(grow_r > 0 && grow_l > 0);
   let chunks = mirror.apply_events_and_encode_deltas(&rb_deltas, 4096);
   assert_eq!(chunks.len(), 1);
   // First op is DELTA_OP_ROLLBACK_NEW (1 + 20 + 67 = 88 bytes), second is DELTA_OP_ROLLBACK_EXISTING (21 bytes).
   assert_eq!(chunks[0][0], DELTA_OP_ROLLBACK_NEW);
   assert_eq!(chunks[0][88], DELTA_OP_ROLLBACK_EXISTING);
   assert_eq!(chunks[0].len(), 88 + 21);
   assert_eq!(mirror.synced_seq, 4);
   assert_eq!(mirror.synced_log_hash, h4);
   assert_eq!(mirror.rows[0].stake, 0);
   assert_eq!(mirror.rows[0].reserved_profit, 0);
   assert_eq!(mirror.rows[1].stake, 1_500);
   assert_eq!(mirror.rows[1].reserved_profit, 1_500);
}

#[test]
fn ring_buffer_decode_roundtrip_wrap_and_eviction() {
   use portfolio_prover::indexer::{decode_ring_buffer, encode_NV1L_event};
   use spamm_aggregator::state::{
      MODE1_LOG_BUF_HEADER_LEN, MODE1_LOG_BUF_MAGIC, Mode1LogBufferHeader,
      try_append_mode1_ring_record,
   };

   let enc_pda = addr(9);
   let op = addr(2);
   // Uninitialized (base len only) => Ok(None).
   let base_only = vec![0u8; MM_ENCUMBRANCE_PDA_LEN];
   assert_eq!(decode_ring_buffer(&base_only, &enc_pda).unwrap(), None);

   // Initialize a small 300-byte ring (holds 2 singles at 128B each, forces wrap + eviction on 3rd).
   let cap = 300usize;
   let ring_start = MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN;
   let mut data = vec![0u8; ring_start + cap];
   let hdr = unsafe {
      Mode1LogBufferHeader::view_unchecked_mut(&mut data[MM_ENCUMBRANCE_PDA_LEN..ring_start])
   };
   hdr.set_magic(&MODE1_LOG_BUF_MAGIC).unwrap();
   hdr.set_capacity(cap as u32).unwrap();

   let (oldest, newest, empty_events) = decode_ring_buffer(&data, &enc_pda).unwrap().unwrap();
   assert_eq!(oldest, 0);
   assert_eq!(newest, 0);
   assert!(empty_events.is_empty());

   let make_single = |seq: u64, side: u8| {
      let ev_id = soccer_event(seq + 10, 1);
      let leg = vec![make_leg(ev_id, 1, side, op, 0, 0)];
      let tth = hash_legs(TICKET_KIND_SINGLE, &leg);
      Mode1LogEvent {
         op: LOG_OP_ADD,
         encumbrance_pda: enc_pda,
         seq,
         stake: 1_000,
         reserved_profit: 1_000,
         ticket_type_hash: tth,
         from_ticket_type_hash: [0u8; 32],
         kind: TICKET_KIND_SINGLE,
         legs: leg,
      }
   };

   let e1 = make_single(1, 0);
   let e2 = make_single(2, 1);
   let e3 = make_single(3, 0);
   let e4 = Mode1LogEvent {
      op: LOG_OP_REMOVE,
      encumbrance_pda: enc_pda,
      seq: 4,
      stake: 1_000,
      reserved_profit: 1_000,
      ticket_type_hash: e1.ticket_type_hash,
      from_ticket_type_hash: [0u8; 32],
      kind: TICKET_KIND_SINGLE,
      legs: Vec::new(),
   };

   for ev in [&e1, &e2, &e3, &e4] {
      let raw_nv1l = encode_NV1L_event(ev).unwrap();
      try_append_mode1_ring_record(&mut data, &raw_nv1l, ev.seq);
   }

   let (oldest, newest, decoded) = decode_ring_buffer(&data, &enc_pda).unwrap().unwrap();
   assert_eq!(oldest, 3);
   assert_eq!(newest, 4);
   assert_eq!(decoded, vec![e3, e4]);

   // Verify corrupted record length is rejected loudly.
   let hdr = Mode1LogBufferHeader::view_checked(&data).unwrap();
   let head = hdr.head_offset() as usize;
   data[ring_start + head] = 0xFF;
   data[ring_start + head + 1] = 0xFF;
   assert!(decode_ring_buffer(&data, &enc_pda).is_err());
}

#[test]
fn canonical_book_odds_applied_on_remove_and_rollback() {
   let op = addr(61);
   let ev = soccer_event(420, 1);
   let non_zero_odds = 25_000u32;

   // ADD a single with non-zero odds_scaled; BookMirror canonicalizes it to 0.
   let mut mirror = BookMirror::new();
   let leg_add = make_leg(ev, 0, 0, op, 1_700_000_600, non_zero_odds);
   mirror.apply_events_and_encode_deltas(
      &[DeltaEvent::Add {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_500,
         legs: vec![leg_add.clone()],
      }],
      4096,
   );
   assert_eq!(mirror.rows.len(), 1);
   assert_eq!(mirror.legs[0].odds_scaled, 0);
   let from_tth = mirror.rows[0].ticket_type_hash;

   // Rollback target single also carries non-zero odds_scaled; must canonicalize to 0.
   let leg_rb = make_leg(ev, 0, 0, op, u64::MAX, non_zero_odds);
   let expected_to_tth = hash_legs(
      TICKET_KIND_SINGLE,
      &[make_leg(ev, 0, 0, op, u64::MAX, 0)],
   );
   let rb_events = [DeltaEvent::Rollback {
      from_ticket_type_hash: from_tth,
      kind: TICKET_KIND_SINGLE,
      stake: 1_000,
      reserved_profit: 1_500,
      legs: vec![leg_rb.clone()],
   }];
   assert_eq!(mirror.needed_growth_for_events(&rb_events), mirror.needed_growth_for_events(&rb_events));
   mirror.apply_events_and_encode_deltas(&rb_events, 4096);
   assert_eq!(mirror.rows.len(), 2);
   assert_eq!(mirror.rows[1].ticket_type_hash, expected_to_tth);
   assert_eq!(mirror.legs[1].odds_scaled, 0);

   // Remove the rolled-back single using non-zero input odds_scaled; must match row 1!
   mirror.apply_events_and_encode_deltas(
      &[DeltaEvent::Remove {
         kind: TICKET_KIND_SINGLE,
         stake: 1_000,
         reserved_profit: 1_500,
         legs: vec![leg_rb],
      }],
      4096,
   );
   assert_eq!(mirror.rows[1].stake, 0);
   assert_eq!(mirror.rows[1].reserved_profit, 0);
}

#[test]
fn grow_proof_session_steps_emitted_for_large_row_counts() {
   use portfolio_prover::compute_grow_proof_session_steps;
   use spamm_aggregator::state::{
      MAX_SINGLE_REALLOC_BYTES, PROOF_SESSION_BASE_LEN, proof_session_len_for_rows,
   };

   // Small book fits inside a single create reallocation.
   assert!(compute_grow_proof_session_steps(0, 100).is_empty());

   // Large book (> MAX_SINGLE_REALLOC_BYTES) emits chunked grow steps summing to exact needed len.
   let large_rows = 8_000usize;
   let needed = proof_session_len_for_rows(large_rows);
   assert!(needed > MAX_SINGLE_REALLOC_BYTES);

   let fresh_steps = compute_grow_proof_session_steps(0, large_rows);
   assert!(fresh_steps.len() >= 2);
   assert!(PROOF_SESSION_BASE_LEN + fresh_steps[0] as usize <= MAX_SINGLE_REALLOC_BYTES);
   for &s in &fresh_steps {
      assert!(s as usize <= MAX_SINGLE_REALLOC_BYTES);
   }
   let total_fresh: usize = PROOF_SESSION_BASE_LEN + fresh_steps.iter().map(|&s| s as usize).sum::<usize>();
   assert_eq!(total_fresh, needed);

   // Growing an existing ProofSessionPda only adds the delta.
   let existing = PROOF_SESSION_BASE_LEN + 2_000;
   let grow_steps = compute_grow_proof_session_steps(existing, large_rows);
   for &s in &grow_steps {
      assert!(s as usize <= MAX_SINGLE_REALLOC_BYTES);
   }
   assert_eq!(
      existing + grow_steps.iter().map(|&s| s as usize).sum::<usize>(),
      needed
   );
}

#[test]
fn encode_step_chunks_with_cu_splits_large_leaf_into_leaf_grid_chunks() {
   use portfolio_prover::FinderTreeOp;
   use spamm_aggregator::{
      instructions::portfolio::proof_session::TREE_OP_LEAF_GRID_CHUNK,
      state::{
         LEAF_CHUNK_KIND_EVENT_GRID, MAX_LEAF_CHUNK_CELLS, netting_grids::FIXED_GRID_CELLS,
      },
   };

   let op = addr(62);
   let ev = soccer_event(808, 1);
   let mut book = BookMirror::new();
   book.apply_events_and_encode_deltas(
      &[
         DeltaEvent::Add {
            kind: TICKET_KIND_SINGLE,
            stake: 1_000,
            reserved_profit: 1_000,
            legs: vec![make_leg(ev, 0, 0, op, 0, 0)],
         },
         DeltaEvent::Add {
            kind: TICKET_KIND_SINGLE,
            stake: 1_000,
            reserved_profit: 1_000,
            legs: vec![make_leg(ev, 0, 1, op, 0, 0)],
         },
      ],
      4096,
   );

   let island = portfolio_prover::IslandProof {
      global_rows: vec![0, 1],
      row_weights: vec![10_000, 10_000],
      cap_c: 2_000,
      ops: vec![FinderTreeOp::LeafEventGrid {
         local_row: 0,
         leg_idx: 0,
      }],
   };

   // Force a tight CU budget so the full LeafEventGrid (80_000+ CU) splits into LeafGridChunk ops
   // across multiple step_verify_tree payloads.
   let chunks = island.encode_step_chunks_with_cu(&book, 35_000, 800, 0);
   assert_eq!(chunks.len(), 2);

   let mut next_cell = 0u16;
   for (bytes, _) in &chunks {
      assert_eq!(bytes.len(), 9);
      assert_eq!(bytes[0], TREE_OP_LEAF_GRID_CHUNK);
      assert_eq!(bytes[1], LEAF_CHUNK_KIND_EVENT_GRID);
      let cell_start = u16::from_le_bytes([bytes[5], bytes[6]]);
      let cell_end = u16::from_le_bytes([bytes[7], bytes[8]]);
      assert_eq!(cell_start, next_cell);
      assert!(cell_end > cell_start);
      assert!((cell_end - cell_start) as usize <= MAX_LEAF_CHUNK_CELLS);
      next_cell = cell_end;
   }
   assert_eq!(next_cell as usize, FIXED_GRID_CELLS);
}

#[test]
fn select_checkpoint_sig_skips_tx_above_target() {
   use portfolio_prover::indexer::select_checkpoint_sig;

   let tx_seqs = vec![
      ("sig_above".to_string(), vec![11]),
      ("sig_target_and_above".to_string(), vec![10, 11]),
      ("sig_older".to_string(), vec![9]),
   ];
   assert_eq!(
      select_checkpoint_sig(&tx_seqs, 10).as_deref(),
      Some("sig_older")
   );

   let tx_seqs_mixed_only = vec![("sig_mixed".to_string(), vec![10, 11])];
   assert_eq!(select_checkpoint_sig(&tx_seqs_mixed_only, 10), None);

   let tx_seqs_clean_target = vec![
      ("sig_above".to_string(), vec![12, 11]),
      ("sig_target".to_string(), vec![10]),
      ("sig_older".to_string(), vec![9]),
   ];
   assert_eq!(
      select_checkpoint_sig(&tx_seqs_clean_target, 10).as_deref(),
      Some("sig_target")
   );
}

#[test]
fn simulate_compact_chunks_handles_dead_prefix_and_heavy_live_suffix() {
   use portfolio_prover::runner::simulate_compact_chunks;

   let mut book = BookMirror::new();
   // 2,048 dead rows followed by 952 live 4-leg parlays (3,808 legs).
   // Naive max(ceil(3000/2048), ceil(3808/2500)) == 2, but actual on-chain loop needs 3 chunks:
   // chunk 1 processes 2,048 dead rows; chunk 2 processes 625 live rows (2,500 legs); chunk 3
   // processes remaining 327 live rows (1,308 legs).
   for i in 0..2_048u32 {
      let ev = soccer_event(10_000 + i as u64, 1);
      book.rows.push(spamm_aggregator::state::BookRow {
         ticket_type_hash: [0u8; 32],
         stake: 0,
         reserved_profit: 0,
         modified_win_max_profit: 0,
         leg_start: book.legs.len() as u32,
         num_legs: 1,
         flags: 0,
         island_id: spamm_aggregator::state::NO_ISLAND_ID,
      });
      book.legs.push(spamm_aggregator::state::BookLeg {
         event_id: ev,
         player: 0,
         mkt: 0,
         period: 1,
         operator_idx: 0,
         side: 0,
         rollback_deadline: 0,
         odds_scaled: 0,
      });
   }
   for i in 0..952u32 {
      let start = book.legs.len() as u32;
      for k in 0..4u64 {
         let ev = soccer_event(20_000 + (i as u64) * 4 + k, 1);
         book.legs.push(spamm_aggregator::state::BookLeg {
            event_id: ev,
            player: 0,
            mkt: 0,
            period: 1,
            operator_idx: 0,
            side: 0,
            rollback_deadline: 0,
            odds_scaled: 20_000,
         });
      }
      book.rows.push(spamm_aggregator::state::BookRow {
         ticket_type_hash: [1u8; 32],
         stake: 1_000,
         reserved_profit: 1_000,
         modified_win_max_profit: 1_000,
         leg_start: start,
         num_legs: 4,
         flags: 0,
         island_id: spamm_aggregator::state::NO_ISLAND_ID,
      });
   }
   assert_eq!(simulate_compact_chunks(&book, 2_048, 2_500), 3);
}

#[test]
fn has_rollback_crossing_detects_both_clock_directions() {
   use portfolio_prover::runner::has_rollback_crossing;

   let ev = soccer_event(30_001, 1);
   let mut book = BookMirror::new();
   book.legs.push(spamm_aggregator::state::BookLeg {
      event_id: ev,
      player: 0,
      mkt: 0,
      period: 1,
      operator_idx: 0,
      side: 0,
      rollback_deadline: 1_050,
      odds_scaled: 20_000,
   });
   book.rows.push(spamm_aggregator::state::BookRow {
      ticket_type_hash: [2u8; 32],
      stake: 1_000,
      reserved_profit: 1_000,
      modified_win_max_profit: 1_000,
      leg_start: 0,
      num_legs: 1,
      flags: 0,
      island_id: spamm_aggregator::state::NO_ISLAND_ID,
   });

   assert!(has_rollback_crossing(&book, 1_000, 1_100));
   assert!(has_rollback_crossing(&book, 1_100, 1_000));
   assert!(!has_rollback_crossing(&book, 1_060, 1_100));
   assert!(!has_rollback_crossing(&book, 900, 1_040));
}

#[test]
fn book_mirror_compact_clears_island_id_and_try_apply_returns_err() {
   let op = addr(73);
   let ev = soccer_event(40_001, 1);
   let mut book = BookMirror::new();
   book
      .try_apply_events_and_encode_deltas(
         &[
            DeltaEvent::Add {
               kind: TICKET_KIND_SINGLE,
               stake: 1_000,
               reserved_profit: 1_000,
               legs: vec![make_leg(ev, 0, 0, op, 0, 0)],
            },
            DeltaEvent::Add {
               kind: TICKET_KIND_SINGLE,
               stake: 2_000,
               reserved_profit: 2_000,
               legs: vec![make_leg(ev, 0, 1, op, 0, 0)],
            },
         ],
         4096,
      )
      .unwrap();
   book.rows[0].stake = 0;
   book.rows[0].reserved_profit = 0;
   book.rows[1].island_id = 3;

   book.compact();
   assert_eq!(book.rows.len(), 1);
   assert_eq!(book.rows[0].island_id, spamm_aggregator::state::NO_ISLAND_ID);

   // Removing more than available stake must return Err instead of panicking.
   let err = book.try_apply_events_and_encode_deltas(
      &[DeltaEvent::Remove {
         kind: TICKET_KIND_SINGLE,
         stake: 9_999_999,
         reserved_profit: 1,
         legs: vec![make_leg(ev, 0, 1, op, 0, 0)],
      }],
      4096,
   );
   assert!(err.is_err());
}
