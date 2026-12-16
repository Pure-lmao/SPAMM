//! Mode 1 streaming DFS proof session instructions:
//! - `start_proof_session` (disc `142`)
//! - `start_island` (disc `143`)
//! - `step_verify_tree` (disc `144`)
//! - `finalize_proof_session` (disc `145`)
//! - `abort_proof_session` (disc `146`)

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, cpi::{Seed, Signer},
   error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   errors::SpammError,
   helpers::{
      clock_unix_timestamp_u32, close_pda_return_rent, create_pda_account, ensure_pda_unused,
      find_proof_session_pda, get_rent, is_netting_operator_approved, verify_active_book_legs_pda,
      verify_active_book_rows_pda, verify_authority, verify_clock_sysvar, verify_config_pda,
      verify_mint, verify_mm_admin, verify_mm_encumbrance_pda, verify_mm_program_executable,
      verify_mode1_vault_accounts, verify_proof_session_pda, verify_rent_sysvar, verify_signer,
      verify_system_program,
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ActiveBookHeader, BookLeg, MAX_BOOK_ROWS, MAX_STACK_DEPTH,
      MmEncumbrancePdaData, PORTFOLIO_MODE_STREAMING, PROOF_SESSION_LEN, PROOF_SESSION_SEED,
      ParsedTreeOp, ProofSessionPdaData, SportFamily, StackFrame, StartIslandIxHeader,
      build_split_children, eval_leaf_cliques, eval_leaf_event_grid, eval_leaf_event_staircase,
      eval_leaf_fight_grid, eval_leaf_sum, parse_next_tree_op, read_book_leg, read_book_operator,
      read_book_row, split_market_info, sport_family,
   },
};

pub use crate::state::{
   TREE_OP_LEAF_CLIQUES, TREE_OP_LEAF_EVENT_GRID, TREE_OP_LEAF_EVENT_STAIRCASE,
   TREE_OP_LEAF_FIGHT_GRID, TREE_OP_LEAF_SUM, TREE_OP_SPLIT_MARKET,
};

pub const START_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 142;
pub const START_ISLAND_IX_DISCRIMINATOR: u8 = 143;
pub const STEP_VERIFY_TREE_IX_DISCRIMINATOR: u8 = 144;
pub const FINALIZE_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 145;
pub const ABORT_PROOF_SESSION_IX_DISCRIMINATOR: u8 = 146;

/// Accounts (11):
/// 0. `payer` (writable signer) — authorized prover; pays `ProofSessionPda` rent
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (writable)
/// 7. `proof_session_pda` (writable)
/// 8. `rent_sysvar` (readonly)
/// 9. `system_program` (readonly)
/// 10. `clock_sysvar` (readonly)
pub fn process_start_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      rent_sysvar,
      system_program,
      clock_sysvar,
   ] = accounts else {
      log!("start_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_rent_sysvar(rent_sysvar)?;
   verify_system_program(system_program)?;
   verify_mode1_vault_accounts(
      payer,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   ensure_pda_unused(proof_session_pda, "start_proof_session")?;

   let (snap_seq, snap_hash, snap_ts): (u64, [u8; 32], u32) = {
      let raw = mm_encumbrance_pda.try_borrow()?;
      let v = MmEncumbrancePdaData::view_checked(raw.as_ref())?;
      if unlikely(v.portfolio_mode() != PORTFOLIO_MODE_STREAMING) {
         return Err(SpammError::PortfolioModeMismatch.into());
      }
      (v.snap_seq(), ZeroPod::own(v.snap_log_hash()), v.snap_ts())
   };
   {
      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 0) {
         return Err(SpammError::ProofSessionActive.into());
      }
      let book_hash: [u8; 32] = ZeroPod::own(hdr.synced_log_hash());
      if unlikely(hdr.synced_seq() != snap_seq || book_hash != snap_hash) {
         log!("start_proof_session: active book not synced to snapshot");
         return Err(SpammError::ProofLogHashMismatch.into());
      }
      hdr.set_session_locked(1)?;
   }

   let (expected, bump) = find_proof_session_pda(mm_program.address(), mint.address());
   if unlikely(!address_eq(proof_session_pda.address(), &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   let now = clock_unix_timestamp_u32(clock_sysvar)?;
   let bump_seed = [bump];
   let seeds = [
      Seed::from(PROOF_SESSION_SEED),
      Seed::from(mm_program.address().as_ref()),
      Seed::from(mint.address().as_ref()),
      Seed::from(&bump_seed),
   ];
   create_pda_account(
      payer,
      proof_session_pda,
      get_rent(rent_sysvar, PROOF_SESSION_LEN as u64)?,
      PROOF_SESSION_LEN as u64,
      &ID,
      &[Signer::from(&seeds)],
   )?;

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   ProofSessionPdaData::init_in_place(
      ps_raw.as_mut(),
      bump,
      payer.address(),
      now,
      snap_ts,
      snap_seq,
   )
}

/// Accounts (9):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly)
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `proof_session_pda` (writable)
/// 8. `clock_sysvar` (readonly)
///
/// Data: [`StartIslandIxHeader`] + `[row_idx: u16 LE; island_len]`.
pub fn process_start_island(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("start_island: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   let (island_cap_c, island_len, row_bytes) = StartIslandIxHeader::parse(data)?;

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let num_rows = {
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if unlikely(hdr.session_locked() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      hdr.num_rows() as usize
   };

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(view.island_active() != 0 || view.stack_len() != 0) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
   }

   let mut root = StackFrame::default();
   for local_i in 0..island_len {
      let row_idx = StartIslandIxHeader::read_row_idx(row_bytes, local_i);
      if unlikely(row_idx >= num_rows || row_idx >= MAX_BOOK_ROWS) {
         return Err(ProgramError::InvalidInstructionData);
      }
      let row = read_book_row(book_data, row_idx)?;
      if unlikely(row.stake == 0 && row.reserved_profit == 0) {
         return Err(ProgramError::InvalidInstructionData);
      }
      for prev in 0..local_i {
         if unlikely(ProofSessionPdaData::read_island_row(ps, prev) == row_idx) {
            return Err(ProgramError::InvalidInstructionData);
         }
      }
      ProofSessionPdaData::write_island_row(ps, local_i, row_idx as u16);
      ProofSessionPdaData::mark_row_covered(ps, row_idx);
      root.full_mask[local_i >> 6] |= 1u64 << (local_i & 63);
   }

   ProofSessionPdaData::write_stack_frame(ps, 0, &root)?;
   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   view.set_island_active(1)?;
   view.set_island_cap_c(island_cap_c)?;
   view.set_island_len(island_len as u16)?;
   view.set_stack_len(1)?;
   Ok(())
}

fn resolve_approved_target_leg(
   ps: &[u8],
   book_data: &[u8],
   legs_data: &[u8],
   config_pda: &AccountView,
   island_len: usize,
   local_row: usize,
   leg_idx: u32,
) -> Result<(u32, BookLeg), ProgramError> {
   if unlikely(local_row >= island_len) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let global_row_idx = ProofSessionPdaData::read_island_row(ps, local_row);
   let target_row = read_book_row(book_data, global_row_idx)?;
   if unlikely(leg_idx >= target_row.num_legs as u32) {
      return Err(ProgramError::InvalidInstructionData);
   }
   let target_global_leg_idx = target_row.leg_start + leg_idx;
   let target_leg = read_book_leg(legs_data, target_global_leg_idx)?;
   let op_addr = read_book_operator(book_data, target_leg.operator_idx)?;
   if unlikely(!is_netting_operator_approved(config_pda, op_addr)?) {
      log!("step_verify_tree: operator not approved for netting");
      return Err(SpammError::OperatorNotNettingApproved.into());
   }
   Ok((target_global_leg_idx, target_leg))
}

/// Accounts (10):
/// 0. `authority` (signer)
/// 1. `mm_program` (readonly)
/// 2. `mm_config_pda` (readonly)
/// 3. `config_pda` (readonly) — pause-checked + approved-netting-operators list
/// 4. `mm_encumbrance_pda` (readonly)
/// 5. `mint` (readonly)
/// 6. `active_book_rows_pda` (readonly)
/// 7. `active_book_legs_pda` (readonly)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
///
/// Data: packed stream of `TreeOp`s parsed by [`parse_next_tree_op`].
#[inline(never)]
pub fn process_step_verify_tree(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      active_book_legs_pda,
      proof_session_pda,
      clock_sysvar,
   ] = accounts else {
      log!("step_verify_tree: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_active_book_legs_pda(active_book_legs_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let book_raw = active_book_rows_pda.try_borrow()?;
   let book_data = book_raw.as_ref();
   let legs_raw = active_book_legs_pda.try_borrow()?;
   let legs_data = legs_raw.as_ref();

   let mut ps_raw = proof_session_pda.try_borrow_mut()?;
   let ps = ps_raw.as_mut();
   let (island_cap_c, island_len, mut stack_len, session_ts) = {
      let view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(view.island_active() != 1) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(authority.address(), view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
      (
         view.island_cap_c(),
         view.island_len() as usize,
         view.stack_len() as usize,
         view.snap_ts(),
      )
   };

   let mut off = 0usize;
   let mut children_buf = [StackFrame::default(); 12];

   while off < data.len() {
      if unlikely(stack_len == 0) {
         return Err(SpammError::ProofStackOverflow.into());
      }
      stack_len -= 1;
      let cur = ProofSessionPdaData::read_stack_frame(ps, stack_len);

      match parse_next_tree_op(data, &mut off)? {
         ParsedTreeOp::SplitMarket { local_row, leg_idx } => {
            let (target_global_leg_idx, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            let Some(info) = split_market_info(
               target_leg.event_id.sport,
               target_leg.player,
               target_leg.mkt,
            ) else {
               log!("step_verify_tree: market not cleanly splittable");
               return Err(SpammError::MarketNotSplittable.into());
            };

            let num_children = build_split_children(
               &cur,
               island_len,
               &target_leg,
               target_global_leg_idx,
               info,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
               &mut children_buf,
            )?;
            if unlikely(stack_len + num_children > MAX_STACK_DEPTH) {
               return Err(SpammError::ProofStackOverflow.into());
            }
            for c in 0..num_children {
               ProofSessionPdaData::write_stack_frame(ps, stack_len, &children_buf[c])?;
               stack_len += 1;
            }
         }
         ParsedTreeOp::LeafSum => {
            let sum = eval_leaf_sum(
               &cur,
               island_len,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
            )?;
            if unlikely(sum > island_cap_c) {
               log!("step_verify_tree: LeafSum {} > cap {}", sum, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafCliques {
            num_groups,
            group_masks,
         } => {
            let total = eval_leaf_cliques(
               &cur,
               island_len,
               num_groups,
               &group_masks,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
               |op_idx| {
                  let op_addr = read_book_operator(book_data, op_idx)?;
                  is_netting_operator_approved(config_pda, op_addr)
               },
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafCliques {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafEventGrid { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(
               sport_family(target_leg.event_id.sport, target_leg.period)
                  != SportFamily::ScorelineLow,
            ) {
               log!("step_verify_tree: LeafEventGrid requires ScorelineLow sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_event_grid(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafEventGrid {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafEventStaircase { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(!matches!(
               sport_family(target_leg.event_id.sport, target_leg.period),
               SportFamily::ScorelineLow | SportFamily::ScorelineHigh
            )) {
               log!("step_verify_tree: LeafEventStaircase requires Scoreline sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_event_staircase(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
            )?;
            if unlikely(total > island_cap_c) {
               log!(
                  "step_verify_tree: LeafEventStaircase {} > cap {}",
                  total,
                  island_cap_c
               );
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
         ParsedTreeOp::LeafFightGrid { local_row, leg_idx } => {
            let (_, target_leg) = resolve_approved_target_leg(
               ps,
               book_data,
               legs_data,
               config_pda,
               island_len,
               local_row,
               leg_idx,
            )?;
            if unlikely(
               sport_family(target_leg.event_id.sport, target_leg.period) != SportFamily::Combat,
            ) {
               log!("step_verify_tree: LeafFightGrid requires Combat sport");
               return Err(SpammError::MarketNotSplittable.into());
            }
            let total = eval_leaf_fight_grid(
               &cur,
               island_len,
               target_leg.operator_idx,
               &target_leg.event_id,
               target_leg.period,
               session_ts,
               |li| read_book_row(book_data, ProofSessionPdaData::read_island_row(ps, li)),
               |leg_i| read_book_leg(legs_data, leg_i),
            )?;
            if unlikely(total > island_cap_c) {
               log!("step_verify_tree: LeafFightGrid {} > cap {}", total, island_cap_c);
               return Err(SpammError::ProofLeafCapExceeded.into());
            }
         }
      }
   }

   let view = ProofSessionPdaData::view_checked_mut(ps)?;
   view.set_stack_len(stack_len as u8)?;
   if stack_len == 0 {
      let next_total = view
         .running_total_c()
         .checked_add(island_cap_c)
         .ok_or(ProgramError::ArithmeticOverflow)?;
      view.set_running_total_c(next_total)?;
      view.set_island_active(0)?;
   }

   Ok(())
}

/// Accounts (11):
/// 0. `authority` (signer)
/// 1. `payer` (writable) — `session.payer`; receives closed `ProofSessionPda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (writable)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
/// 10. `system_program` (readonly)
pub fn process_finalize_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
      system_program,
   ] = accounts else {
      log!("finalize_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_system_program(system_program)?;
   verify_mode1_vault_accounts(
      authority,
      config_pda,
      mm_program,
      mm_config_pda,
      mm_encumbrance_pda,
      mint,
      clock_sysvar,
   )?;
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let now = clock_unix_timestamp_u32(clock_sysvar)?;

   {
      let ps_raw = proof_session_pda.try_borrow()?;
      let ps = ps_raw.as_ref();
      let ps_view = ProofSessionPdaData::view_checked(ps)?;
      if unlikely(ps_view.island_active() != 0 || ps_view.stack_len() != 0) {
         return Err(SpammError::ProofSessionMismatch.into());
      }
      if unlikely(!address_eq(payer.address(), ps_view.payer())) {
         return Err(ProgramError::InvalidAccountData);
      }
      if unlikely(!address_eq(authority.address(), ps_view.payer())) {
         return Err(ProgramError::IncorrectAuthority);
      }
      let session_snap_seq = ps_view.snap_seq();
      let running_total_c = ps_view.running_total_c();

      let mut enc_raw = mm_encumbrance_pda.try_borrow_mut()?;
      let enc = MmEncumbrancePdaData::view_checked_mut(enc_raw.as_mut())?;
      let snap_seq = enc.snap_seq();
      let snap_hash: [u8; 32] = ZeroPod::own(enc.snap_log_hash());

      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      let book_data = book_raw.as_mut();
      let num_rows = {
         let hdr =
            unsafe { ActiveBookHeader::view_unchecked(&book_data[..ACTIVE_BOOK_HEADER_LEN]) };
         let book_hash: [u8; 32] = ZeroPod::own(hdr.synced_log_hash());
         if unlikely(
            hdr.session_locked() != 1
               || hdr.synced_seq() != snap_seq
               || book_hash != snap_hash
               || session_snap_seq != snap_seq,
         ) {
            return Err(SpammError::ProofSessionMismatch.into());
         }
         hdr.num_rows() as usize
      };

      for row_i in 0..num_rows {
         let row = read_book_row(book_data, row_i)?;
         if row.stake == 0 && row.reserved_profit == 0 {
            continue;
         }
         if unlikely(!ProofSessionPdaData::is_row_covered(ps, row_i)) {
            log!("finalize_proof_session: live row {} omitted from islands", row_i);
            return Err(SpammError::ProofCoverageIncomplete.into());
         }
      }

      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut book_data[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_session_locked(0)?;

      // Race-free catch-up update on `MmEncumbrancePdaData`.
      let added_since = enc
         .cum_payout_added()
         .wrapping_sub(enc.snap_cum_payout_added());
      let paid_since = enc
         .cum_payouts_paid()
         .wrapping_sub(enc.snap_cum_payouts_paid());
      let candidate = running_total_c
         .checked_add(added_since)
         .ok_or(ProgramError::ArithmeticOverflow)?
         .saturating_sub(paid_since);
      let next_enc = core::cmp::min(enc.encumbrance(), candidate);
      enc.set_encumbrance(next_enc)?;
      enc.set_verified_seq(snap_seq)?;
      enc.set_verified_log_hash(&snap_hash)?;
      enc.set_last_verified_ts(now)?;
   }

   close_pda_return_rent(proof_session_pda, payer)
}

/// Accounts (11):
/// 0. `authority` (signer) — `session.payer`, `config.authority`, or `mm_admin`
/// 1. `payer` (writable) — `session.payer`; receives closed `ProofSessionPda` rent
/// 2. `mm_program` (readonly)
/// 3. `mm_config_pda` (readonly)
/// 4. `config_pda` (readonly)
/// 5. `mm_encumbrance_pda` (readonly)
/// 6. `mint` (readonly)
/// 7. `active_book_rows_pda` (writable)
/// 8. `proof_session_pda` (writable)
/// 9. `clock_sysvar` (readonly)
/// 10. `system_program` (readonly)
pub fn process_abort_session(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [
      authority,
      payer,
      mm_program,
      mm_config_pda,
      config_pda,
      mm_encumbrance_pda,
      mint,
      active_book_rows_pda,
      proof_session_pda,
      clock_sysvar,
      system_program,
   ] = accounts else {
      log!("abort_proof_session: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   if unlikely(!data.is_empty()) {
      return Err(ProgramError::InvalidInstructionData);
   }

   verify_signer(authority)?;
   verify_config_pda(config_pda, false)?;
   verify_mm_program_executable(mm_program)?;
   verify_mint(mint, mint.address())?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_system_program(system_program)?;
   if verify_mm_encumbrance_pda(mm_encumbrance_pda, mm_program, mint.address()).is_none() {
      return Err(ProgramError::InvalidAccountOwner);
   }
   verify_active_book_rows_pda(active_book_rows_pda, mm_program, mint.address())?;
   verify_proof_session_pda(proof_session_pda, mm_program, mint.address())?;

   let is_payer = {
      let ps_raw = proof_session_pda.try_borrow()?;
      let ps_view = ProofSessionPdaData::view_checked(ps_raw.as_ref())?;
      let session_payer = ps_view.payer();
      if unlikely(!address_eq(payer.address(), session_payer)) {
         return Err(ProgramError::InvalidAccountData);
      }
      address_eq(authority.address(), session_payer)
   };

   let is_config_auth = verify_authority(authority, config_pda).is_ok();
   let is_mm_admin = verify_mm_admin(authority, mm_program, mm_config_pda).is_ok();
   if unlikely(!is_payer && !is_config_auth && !is_mm_admin) {
      return Err(ProgramError::IncorrectAuthority);
   }

   {
      let mut book_raw = active_book_rows_pda.try_borrow_mut()?;
      let hdr =
         unsafe { ActiveBookHeader::view_unchecked_mut(&mut book_raw[..ACTIVE_BOOK_HEADER_LEN]) };
      hdr.set_session_locked(0)?;
   }

   close_pda_return_rent(proof_session_pda, payer)
}
