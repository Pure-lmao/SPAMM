//! Off-chain mirror of `ActiveBookRowsPda` + `ActiveBookLegsPda`, including cold-start
//! hydration directly from on-chain account bytes and `NV1L` event replay.

use std::collections::{HashMap, HashSet};
use std::fmt;

use pinocchio::Address;
use spamm_aggregator::{
   helpers::sha256_parts,
   instructions::portfolio::snapshot_and_delta::{
      DELTA_OP_ADD_EXISTING, DELTA_OP_ADD_NEW, DELTA_OP_REMOVE, DELTA_OP_ROLLBACK_EXISTING,
      DELTA_OP_ROLLBACK_NEW,
   },
   state::{
      ACTIVE_BOOK_HEADER_LEN, ACTIVE_BOOK_LEGS_DISCRIMINATOR, ACTIVE_BOOK_LEGS_HEADER_LEN,
      ACTIVE_BOOK_ROWS_DISCRIMINATOR, ActiveBookHeader, ActiveBookLegsHeader, BOOK_LEG_LEN,
      BOOK_ROW_FLAG_IS_MULTI_EVENT, BOOK_ROW_FLAG_IS_NEGATED, BOOK_ROW_FLAG_IS_PARLAY,
      BOOK_ROW_LEN, BookLeg, BookRow, CachedIsland, EventId, ISLAND_FLAG_DIRTY,
      ISLAND_FLAG_VALID, LOG_OP_ADD, LOG_OP_REMOVE, LOG_OP_ROLLBACK, MAX_BOOK_OPERATORS,
      MAX_CACHED_ISLANDS, NO_ISLAND_ID, TICKET_KIND_NEGATED_PARLAY, TICKET_KIND_PARLAY,
      canonical_book_leg_odds, compute_book_row_mod_max_profit,
      compute_book_row_ticket_type_hash, fold_log_hash, fold_rollback_log_hash, read_book_leg,
      read_book_operator, read_book_row, read_cached_island,
   },
};
use zeropod::{Layout, ZeroPod};

use crate::indexer::Mode1LogEvent;

#[derive(Clone)]
pub struct MirrorLegInput {
   pub event_id: EventId,
   pub player: u64,
   pub mkt: u16,
   pub period: u8,
   pub operator: Address,
   pub side: u8,
   pub rollback_deadline: u64,
   pub odds_scaled: u32,
}

impl PartialEq for MirrorLegInput {
   fn eq(&self, other: &Self) -> bool {
      self.event_id.eq(&other.event_id)
         && self.player == other.player
         && self.mkt == other.mkt
         && self.period == other.period
         && self.operator == other.operator
         && self.side == other.side
         && self.rollback_deadline == other.rollback_deadline
         && self.odds_scaled == other.odds_scaled
   }
}

impl Eq for MirrorLegInput {}

impl fmt::Debug for MirrorLegInput {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.debug_struct("MirrorLegInput")
         .field("event", &self.event_id.event)
         .field("league", &self.event_id.league)
         .field("sport", &self.event_id.sport)
         .field("player", &self.player)
         .field("mkt", &self.mkt)
         .field("period", &self.period)
         .field("operator", &self.operator)
         .field("side", &self.side)
         .field("rollback_deadline", &self.rollback_deadline)
         .field("odds_scaled", &self.odds_scaled)
         .finish()
   }
}

#[derive(Clone, Debug)]
pub enum DeltaEvent {
   Add {
      kind: u8,
      stake: u64,
      reserved_profit: u64,
      legs: Vec<MirrorLegInput>,
   },
   Remove {
      kind: u8,
      stake: u64,
      reserved_profit: u64,
      legs: Vec<MirrorLegInput>,
   },
   RemoveByHash {
      ticket_type_hash: [u8; 32],
      stake: u64,
      reserved_profit: u64,
   },
   Rollback {
      from_ticket_type_hash: [u8; 32],
      kind: u8,
      stake: u64,
      reserved_profit: u64,
      legs: Vec<MirrorLegInput>,
   },
}

impl DeltaEvent {
   /// Convert a decoded `NV1L` event (from `emit_mode1_log` or `NRB1` ring buffer) into a `DeltaEvent`.
   pub fn from_NV1L(ev: &Mode1LogEvent) -> Result<Self, String> {
      match ev.op {
         LOG_OP_ADD => Ok(Self::Add {
            kind: ev.kind,
            stake: ev.stake,
            reserved_profit: ev.reserved_profit,
            legs: ev.legs.clone(),
         }),
         LOG_OP_REMOVE => Ok(Self::RemoveByHash {
            ticket_type_hash: ev.ticket_type_hash,
            stake: ev.stake,
            reserved_profit: ev.reserved_profit,
         }),
         LOG_OP_ROLLBACK => Ok(Self::Rollback {
            from_ticket_type_hash: ev.from_ticket_type_hash,
            kind: ev.kind,
            stake: ev.stake,
            reserved_profit: ev.reserved_profit,
            legs: ev.legs.clone(),
         }),
         other => Err(format!("unknown NV1L op {other}")),
      }
   }
}

/// Off-chain mirror of `ActiveBookRowsPda` + `ActiveBookLegsPda`.
#[derive(Clone, Default)]
pub struct BookMirror {
   pub operators: Vec<Address>,
   pub rows: Vec<BookRow>,
   pub legs: Vec<BookLeg>,
   pub row_by_hash: HashMap<[u8; 32], usize>,
   pub cached_islands: Vec<CachedIsland>,
   pub allocated_rows_bytes: usize,
   pub allocated_legs_bytes: usize,
   pub synced_seq: u64,
   pub synced_log_hash: [u8; 32],
}

impl BookMirror {
   pub fn new() -> Self {
      Self {
         operators: Vec::new(),
         rows: Vec::new(),
         legs: Vec::new(),
         row_by_hash: HashMap::new(),
         cached_islands: Vec::new(),
         allocated_rows_bytes: 0,
         allocated_legs_bytes: 0,
         synced_seq: 0,
         synced_log_hash: [0u8; 32],
      }
   }

   /// Hydrate a complete `BookMirror` directly from live on-chain `ActiveBookRowsPda` and
   /// `ActiveBookLegsPda` account bytes (stateless cold-start recovery).
   pub fn from_onchain_accounts(rows_data: &[u8], legs_data: &[u8]) -> Result<Self, String> {
      if rows_data.len() < ACTIVE_BOOK_HEADER_LEN {
         return Err(format!(
            "ActiveBookRowsPda too small: {} < {ACTIVE_BOOK_HEADER_LEN}",
            rows_data.len()
         ));
      }
      if legs_data.len() < ACTIVE_BOOK_LEGS_HEADER_LEN {
         return Err(format!(
            "ActiveBookLegsPda too small: {} < {ACTIVE_BOOK_LEGS_HEADER_LEN}",
            legs_data.len()
         ));
      }

      // SAFETY: lengths verified above.
      let hdr = unsafe { ActiveBookHeader::view_unchecked(&rows_data[..ACTIVE_BOOK_HEADER_LEN]) };
      if hdr.discriminator() != ACTIVE_BOOK_ROWS_DISCRIMINATOR {
         return Err(format!(
            "invalid ActiveBookRowsPda discriminator: {}",
            hdr.discriminator()
         ));
      }
      let legs_hdr = unsafe {
         ActiveBookLegsHeader::view_unchecked(&legs_data[..ACTIVE_BOOK_LEGS_HEADER_LEN])
      };
      if legs_hdr.discriminator() != ACTIVE_BOOK_LEGS_DISCRIMINATOR {
         return Err(format!(
            "invalid ActiveBookLegsPda discriminator: {}",
            legs_hdr.discriminator()
         ));
      }

      let num_operators = hdr.num_operators() as usize;
      if num_operators > MAX_BOOK_OPERATORS {
         return Err(format!("invalid num_operators: {num_operators}"));
      }
      let mut operators = Vec::with_capacity(num_operators);
      for i in 0..num_operators {
         let op = read_book_operator(rows_data, i as u8)
            .map_err(|e| format!("read_book_operator({i}): {e:?}"))?;
         operators.push(*op);
      }

      let num_rows = hdr.num_rows() as usize;
      let mut rows = Vec::with_capacity(num_rows);
      let mut row_by_hash = HashMap::with_capacity(num_rows);
      for i in 0..num_rows {
         let row = read_book_row(rows_data, i).map_err(|e| format!("read_book_row({i}): {e:?}"))?;
         row_by_hash.insert(row.ticket_type_hash, i);
         rows.push(row);
      }

      let leg_pool_len = hdr.leg_pool_len();
      let mut legs = Vec::with_capacity(leg_pool_len as usize);
      for i in 0..leg_pool_len {
         let leg = read_book_leg(legs_data, i).map_err(|e| format!("read_book_leg({i}): {e:?}"))?;
         legs.push(leg);
      }

      let mut cached_islands = Vec::with_capacity(MAX_CACHED_ISLANDS);
      for s in 0..MAX_CACHED_ISLANDS {
         let ci = read_cached_island(rows_data, s)
            .map_err(|e| format!("read_cached_island({s}): {e:?}"))?;
         cached_islands.push(ci);
      }

      Ok(Self {
         operators,
         rows,
         legs,
         row_by_hash,
         cached_islands,
         allocated_rows_bytes: rows_data.len(),
         allocated_legs_bytes: legs_data.len(),
         synced_seq: hdr.synced_seq(),
         synced_log_hash: ZeroPod::own(hdr.synced_log_hash()),
      })
   }

   fn mark_island_dirty(&mut self, island_id: u16) {
      if island_id != NO_ISLAND_ID {
         if let Some(ci) = self.cached_islands.get_mut(island_id as usize) {
            ci.flags |= ISLAND_FLAG_DIRTY;
         }
      }
   }

   /// Return clean, carryable cached islands `(slot, sorted_row_indices, cap_c)` whose rows and
   /// operators are still valid and untouched since the last finalized proof.
   pub fn clean_carryable_islands(
      &self,
      approved_operators: &HashSet<Address>,
   ) -> Vec<(u16, Vec<u16>, u64)> {
      if self.cached_islands.is_empty() {
         return Vec::new();
      }
      let mut by_slot: HashMap<u16, Vec<u16>> = HashMap::new();
      for (gi, row) in self.rows.iter().enumerate() {
         if (row.stake | row.reserved_profit) == 0 || row.island_id == NO_ISLAND_ID {
            continue;
         }
         by_slot.entry(row.island_id).or_default().push(gi as u16);
      }
      let mut out = Vec::new();
      for (slot, ci) in self.cached_islands.iter().enumerate() {
         if ci.flags != ISLAND_FLAG_VALID || ci.live_rows == 0 {
            continue;
         }
         let mut ops_ok = true;
         let mut mask = ci.op_mask;
         while mask != 0 {
            let op_i = mask.trailing_zeros() as usize;
            mask &= mask - 1;
            let approved = self
               .operators
               .get(op_i)
               .map(|a| approved_operators.contains(a))
               .unwrap_or(false);
            if !approved {
               ops_ok = false;
               break;
            }
         }
         if !ops_ok {
            continue;
         }
         let Some(rows) = by_slot.get(&(slot as u16)) else {
            continue;
         };
         if rows.len() != ci.live_rows as usize {
            continue;
         }
         let mut rows_le = Vec::with_capacity(rows.len() * 2);
         for &r in rows {
            rows_le.extend_from_slice(&r.to_le_bytes());
         }
         if sha256_parts(&[&rows_le]) == ci.rows_hash {
            out.push((slot as u16, rows.clone(), ci.cap_c));
         }
      }
      out
   }

   pub fn free_cache_slots(&self) -> usize {
      if self.cached_islands.is_empty() {
         return MAX_CACHED_ISLANDS;
      }
      self
         .cached_islands
         .iter()
         .filter(|ci| ci.flags == 0 || (ci.flags & ISLAND_FLAG_DIRTY) != 0)
         .count()
   }

   fn get_or_add_op(&mut self, op: Address) -> u8 {
      if let Some(pos) = self.operators.iter().position(|x| *x == op) {
         return pos as u8;
      }
      let idx = self.operators.len() as u8;
      self.operators.push(op);
      idx
   }

   /// Compute how many extra `(rows_bytes, legs_bytes)` are needed to absorb `events`.
   pub fn needed_growth_for_events(&self, events: &[DeltaEvent]) -> (usize, usize) {
      let mut extra_rows = 0usize;
      let mut extra_legs = 0usize;
      let mut seen_new: HashSet<[u8; 32]> = HashSet::new();
      let mut sim_ops = self.operators.clone();
      for ev in events {
         if let DeltaEvent::Add { kind, legs, .. } | DeltaEvent::Rollback { kind, legs, .. } = ev {
            let mut blegs = Vec::with_capacity(legs.len());
            for l in legs {
               let op_idx = if let Some(p) = sim_ops.iter().position(|x| *x == l.operator) {
                  p as u8
               } else {
                  sim_ops.push(l.operator);
                  (sim_ops.len() - 1) as u8
               };
               blegs.push(BookLeg {
                  event_id: l.event_id,
                  player: l.player,
                  mkt: l.mkt,
                  period: l.period,
                  operator_idx: op_idx,
                  side: l.side,
                  rollback_deadline: l.rollback_deadline,
                  odds_scaled: canonical_book_leg_odds(*kind, l.odds_scaled),
               });
            }
            if let Ok(tth) = compute_book_row_ticket_type_hash(*kind, &blegs, &sim_ops) {
               if !self.row_by_hash.contains_key(&tth) && seen_new.insert(tth) {
                  extra_rows += 1;
                  extra_legs += legs.len();
               }
            }
         }
      }
      let want_rows = ACTIVE_BOOK_HEADER_LEN + (self.rows.len() + extra_rows) * BOOK_ROW_LEN;
      let want_legs = ACTIVE_BOOK_LEGS_HEADER_LEN + (self.legs.len() + extra_legs) * BOOK_LEG_LEN;
      let add_r = want_rows.saturating_sub(self.allocated_rows_bytes);
      let add_l = want_legs.saturating_sub(self.allocated_legs_bytes);
      (add_r, add_l)
   }

   /// Apply `events` to the mirror and return chunked `apply_log_delta` payloads (`<= max_chunk_bytes`).
   pub fn apply_events_and_encode_deltas(
      &mut self,
      events: &[DeltaEvent],
      max_chunk_bytes: usize,
   ) -> Vec<Vec<u8>> {
      self
         .try_apply_events_and_encode_deltas(events, max_chunk_bytes)
         .expect("BookMirror::apply_events_and_encode_deltas failed")
   }

   /// Fallible variant of `apply_events_and_encode_deltas` for daemon/RPC callers so a book
   /// mismatch returns `Err` instead of panicking the process.
   pub fn try_apply_events_and_encode_deltas(
      &mut self,
      events: &[DeltaEvent],
      max_chunk_bytes: usize,
   ) -> Result<Vec<Vec<u8>>, String> {
      let mut chunks = Vec::new();
      let mut cur = Vec::new();

      for ev in events {
         let encoded = match ev {
            DeltaEvent::Add {
               kind,
               stake,
               reserved_profit,
               legs,
            } => {
               let mut blegs = Vec::with_capacity(legs.len());
               for l in legs {
                  let op_idx = self.get_or_add_op(l.operator);
                  blegs.push(BookLeg {
                     event_id: l.event_id,
                     player: l.player,
                     mkt: l.mkt,
                     period: l.period,
                     operator_idx: op_idx,
                     side: l.side,
                     rollback_deadline: l.rollback_deadline,
                     odds_scaled: canonical_book_leg_odds(*kind, l.odds_scaled),
                  });
               }
               let tth = compute_book_row_ticket_type_hash(*kind, &blegs, &self.operators)
                  .map_err(|e| format!("BookMirror::Add hash failed: {e:?}"))?;

               self.synced_log_hash = fold_log_hash(
                  &self.synced_log_hash,
                  LOG_OP_ADD,
                  &tth,
                  *stake,
                  *reserved_profit,
               );
               self.synced_seq += 1;

               if let Some(&row_idx) = self.row_by_hash.get(&tth) {
                  let old_isl = self.rows[row_idx].island_id;
                  self.mark_island_dirty(old_isl);
                  let row = &mut self.rows[row_idx];
                  row.island_id = NO_ISLAND_ID;
                  row.stake = row
                     .stake
                     .checked_add(*stake)
                     .ok_or_else(|| "BookMirror::Add stake overflow".to_string())?;
                  row.reserved_profit = row
                     .reserved_profit
                     .checked_add(*reserved_profit)
                     .ok_or_else(|| "BookMirror::Add reserved_profit overflow".to_string())?;
                  let start = row.leg_start as usize;
                  let end = start + row.num_legs as usize;
                  let (mod_max, _) = compute_book_row_mod_max_profit(
                     row.stake,
                     row.reserved_profit,
                     (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0,
                     &self.legs[start..end],
                  )
                  .map_err(|e| format!("BookMirror::Add mod_max failed: {e:?}"))?;
                  row.modified_win_max_profit = mod_max;

                  let mut op_bytes = Vec::with_capacity(19);
                  op_bytes.push(DELTA_OP_ADD_EXISTING);
                  op_bytes.extend_from_slice(&(row_idx as u16).to_le_bytes());
                  op_bytes.extend_from_slice(&stake.to_le_bytes());
                  op_bytes.extend_from_slice(&reserved_profit.to_le_bytes());
                  op_bytes
               } else {
                  let leg_start = self.legs.len() as u32;
                  self.legs.extend_from_slice(&blegs);
                  let is_negated = *kind == TICKET_KIND_NEGATED_PARLAY;
                  let (mod_max, is_multi) = compute_book_row_mod_max_profit(
                     *stake,
                     *reserved_profit,
                     is_negated,
                     &blegs,
                  )
                  .map_err(|e| format!("BookMirror::Add new mod_max failed: {e:?}"))?;
                  let mut flags = 0u8;
                  if *kind == TICKET_KIND_PARLAY || *kind == TICKET_KIND_NEGATED_PARLAY {
                     flags |= BOOK_ROW_FLAG_IS_PARLAY;
                  }
                  if is_negated {
                     flags |= BOOK_ROW_FLAG_IS_NEGATED;
                  }
                  if is_multi {
                     flags |= BOOK_ROW_FLAG_IS_MULTI_EVENT;
                  }
                  let row_idx = self.rows.len();
                  self.rows.push(BookRow {
                     ticket_type_hash: tth,
                     stake: *stake,
                     reserved_profit: *reserved_profit,
                     modified_win_max_profit: mod_max,
                     leg_start,
                     num_legs: blegs.len() as u8,
                     flags,
                     island_id: NO_ISLAND_ID,
                  });
                  self.row_by_hash.insert(tth, row_idx);

                  let mut op_bytes = Vec::with_capacity(19 + legs.len() * 67);
                  op_bytes.push(DELTA_OP_ADD_NEW);
                  op_bytes.push(*kind);
                  op_bytes.extend_from_slice(&stake.to_le_bytes());
                  op_bytes.extend_from_slice(&reserved_profit.to_le_bytes());
                  op_bytes.push(legs.len() as u8);
                  for l in legs {
                     op_bytes.extend_from_slice(&l.event_id.as_wire_bytes());
                     op_bytes.extend_from_slice(&l.player.to_le_bytes());
                     op_bytes.extend_from_slice(&l.mkt.to_le_bytes());
                     op_bytes.push(l.period);
                     op_bytes.extend_from_slice(l.operator.as_ref());
                     op_bytes.push(l.side);
                     op_bytes.extend_from_slice(&l.rollback_deadline.to_le_bytes());
                     op_bytes.extend_from_slice(&l.odds_scaled.to_le_bytes());
                  }
                  op_bytes
               }
            }
            DeltaEvent::Remove {
               kind,
               stake,
               reserved_profit,
               legs,
            } => {
               let mut blegs = Vec::with_capacity(legs.len());
               for l in legs {
                  let op_idx = self.get_or_add_op(l.operator);
                  blegs.push(BookLeg {
                     event_id: l.event_id,
                     player: l.player,
                     mkt: l.mkt,
                     period: l.period,
                     operator_idx: op_idx,
                     side: l.side,
                     rollback_deadline: l.rollback_deadline,
                     odds_scaled: canonical_book_leg_odds(*kind, l.odds_scaled),
                  });
               }
               let tth = compute_book_row_ticket_type_hash(*kind, &blegs, &self.operators)
                  .map_err(|e| format!("BookMirror::Remove hash failed: {e:?}"))?;
               self.try_apply_remove_by_hash(tth, *stake, *reserved_profit)?
            }
            DeltaEvent::RemoveByHash {
               ticket_type_hash,
               stake,
               reserved_profit,
            } => self.try_apply_remove_by_hash(*ticket_type_hash, *stake, *reserved_profit)?,
            DeltaEvent::Rollback {
               from_ticket_type_hash,
               kind,
               stake,
               reserved_profit,
               legs,
            } => {
               let old_row_idx = *self
                  .row_by_hash
                  .get(from_ticket_type_hash)
                  .ok_or_else(|| "BookMirror::Rollback old target row not found".to_string())?;
               let mut blegs = Vec::with_capacity(legs.len());
               for l in legs {
                  let op_idx = self.get_or_add_op(l.operator);
                  blegs.push(BookLeg {
                     event_id: l.event_id,
                     player: l.player,
                     mkt: l.mkt,
                     period: l.period,
                     operator_idx: op_idx,
                     side: l.side,
                     rollback_deadline: l.rollback_deadline,
                     odds_scaled: canonical_book_leg_odds(*kind, l.odds_scaled),
                  });
               }
               let to_tth = compute_book_row_ticket_type_hash(*kind, &blegs, &self.operators)
                  .map_err(|e| format!("BookMirror::Rollback hash failed: {e:?}"))?;
               if to_tth == *from_ticket_type_hash {
                  return Err("BookMirror::Rollback to_tth must differ from from_tth".to_string());
               }

               // Decrement old row.
               {
                  let old_isl = self.rows[old_row_idx].island_id;
                  self.mark_island_dirty(old_isl);
                  let old_row = &mut self.rows[old_row_idx];
                  old_row.island_id = NO_ISLAND_ID;
                  old_row.stake = old_row
                     .stake
                     .checked_sub(*stake)
                     .ok_or_else(|| "BookMirror::Rollback stake underflow".to_string())?;
                  old_row.reserved_profit = old_row
                     .reserved_profit
                     .checked_sub(*reserved_profit)
                     .ok_or_else(|| "BookMirror::Rollback reserved_profit underflow".to_string())?;
                  if old_row.stake == 0 && old_row.reserved_profit == 0 {
                     old_row.modified_win_max_profit = 0;
                  } else {
                     let start = old_row.leg_start as usize;
                     let end = start + old_row.num_legs as usize;
                     let (mod_max, _) = compute_book_row_mod_max_profit(
                        old_row.stake,
                        old_row.reserved_profit,
                        (old_row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0,
                        &self.legs[start..end],
                     )
                     .map_err(|e| format!("BookMirror::Rollback old mod_max failed: {e:?}"))?;
                     old_row.modified_win_max_profit = mod_max;
                  }
               }

               self.synced_log_hash = fold_rollback_log_hash(
                  &self.synced_log_hash,
                  from_ticket_type_hash,
                  &to_tth,
                  *stake,
                  *reserved_profit,
               );
               self.synced_seq += 1;

               if let Some(&new_row_idx) = self.row_by_hash.get(&to_tth) {
                  let new_isl = self.rows[new_row_idx].island_id;
                  self.mark_island_dirty(new_isl);
                  let new_row = &mut self.rows[new_row_idx];
                  new_row.island_id = NO_ISLAND_ID;
                  new_row.stake = new_row
                     .stake
                     .checked_add(*stake)
                     .ok_or_else(|| "BookMirror::Rollback stake overflow".to_string())?;
                  new_row.reserved_profit = new_row
                     .reserved_profit
                     .checked_add(*reserved_profit)
                     .ok_or_else(|| "BookMirror::Rollback reserved_profit overflow".to_string())?;
                  let start = new_row.leg_start as usize;
                  let end = start + new_row.num_legs as usize;
                  let (mod_max, _) = compute_book_row_mod_max_profit(
                     new_row.stake,
                     new_row.reserved_profit,
                     (new_row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0,
                     &self.legs[start..end],
                  )
                  .map_err(|e| format!("BookMirror::Rollback existing mod_max failed: {e:?}"))?;
                  new_row.modified_win_max_profit = mod_max;

                  let mut op_bytes = Vec::with_capacity(21);
                  op_bytes.push(DELTA_OP_ROLLBACK_EXISTING);
                  op_bytes.extend_from_slice(&(old_row_idx as u16).to_le_bytes());
                  op_bytes.extend_from_slice(&(new_row_idx as u16).to_le_bytes());
                  op_bytes.extend_from_slice(&stake.to_le_bytes());
                  op_bytes.extend_from_slice(&reserved_profit.to_le_bytes());
                  op_bytes
               } else {
                  let leg_start = self.legs.len() as u32;
                  self.legs.extend_from_slice(&blegs);
                  let is_negated = *kind == TICKET_KIND_NEGATED_PARLAY;
                  let (mod_max, is_multi) = compute_book_row_mod_max_profit(
                     *stake,
                     *reserved_profit,
                     is_negated,
                     &blegs,
                  )
                  .map_err(|e| format!("BookMirror::Rollback new mod_max failed: {e:?}"))?;
                  let mut flags = 0u8;
                  if *kind == TICKET_KIND_PARLAY || *kind == TICKET_KIND_NEGATED_PARLAY {
                     flags |= BOOK_ROW_FLAG_IS_PARLAY;
                  }
                  if is_negated {
                     flags |= BOOK_ROW_FLAG_IS_NEGATED;
                  }
                  if is_multi {
                     flags |= BOOK_ROW_FLAG_IS_MULTI_EVENT;
                  }
                  let new_row_idx = self.rows.len();
                  self.rows.push(BookRow {
                     ticket_type_hash: to_tth,
                     stake: *stake,
                     reserved_profit: *reserved_profit,
                     modified_win_max_profit: mod_max,
                     leg_start,
                     num_legs: blegs.len() as u8,
                     flags,
                     island_id: NO_ISLAND_ID,
                  });
                  self.row_by_hash.insert(to_tth, new_row_idx);

                  let mut op_bytes = Vec::with_capacity(21 + legs.len() * 67);
                  op_bytes.push(DELTA_OP_ROLLBACK_NEW);
                  op_bytes.extend_from_slice(&(old_row_idx as u16).to_le_bytes());
                  op_bytes.push(*kind);
                  op_bytes.extend_from_slice(&stake.to_le_bytes());
                  op_bytes.extend_from_slice(&reserved_profit.to_le_bytes());
                  op_bytes.push(legs.len() as u8);
                  for l in legs {
                     op_bytes.extend_from_slice(&l.event_id.as_wire_bytes());
                     op_bytes.extend_from_slice(&l.player.to_le_bytes());
                     op_bytes.extend_from_slice(&l.mkt.to_le_bytes());
                     op_bytes.push(l.period);
                     op_bytes.extend_from_slice(l.operator.as_ref());
                     op_bytes.push(l.side);
                     op_bytes.extend_from_slice(&l.rollback_deadline.to_le_bytes());
                     op_bytes.extend_from_slice(&l.odds_scaled.to_le_bytes());
                  }
                  op_bytes
               }
            }
         };

         if !cur.is_empty() && cur.len() + encoded.len() > max_chunk_bytes {
            chunks.push(cur);
            cur = Vec::new();
         }
         cur.extend_from_slice(&encoded);
      }

      if !cur.is_empty() {
         chunks.push(cur);
      }
      Ok(chunks)
   }

   fn try_apply_remove_by_hash(
      &mut self,
      tth: [u8; 32],
      stake: u64,
      reserved_profit: u64,
   ) -> Result<Vec<u8>, String> {
      let row_idx = *self
         .row_by_hash
         .get(&tth)
         .ok_or_else(|| "BookMirror::Remove target row not found".to_string())?;
      let old_isl = self.rows[row_idx].island_id;
      self.mark_island_dirty(old_isl);
      let row = &mut self.rows[row_idx];
      row.island_id = NO_ISLAND_ID;
      row.stake = row
         .stake
         .checked_sub(stake)
         .ok_or_else(|| "BookMirror::Remove stake underflow".to_string())?;
      row.reserved_profit = row
         .reserved_profit
         .checked_sub(reserved_profit)
         .ok_or_else(|| "BookMirror::Remove reserved_profit underflow".to_string())?;
      if row.stake == 0 && row.reserved_profit == 0 {
         row.modified_win_max_profit = 0;
      } else {
         let start = row.leg_start as usize;
         let end = start + row.num_legs as usize;
         let (mod_max, _) = compute_book_row_mod_max_profit(
            row.stake,
            row.reserved_profit,
            (row.flags & BOOK_ROW_FLAG_IS_NEGATED) != 0,
            &self.legs[start..end],
         )
         .map_err(|e| format!("BookMirror::Remove mod_max failed: {e:?}"))?;
         row.modified_win_max_profit = mod_max;
      }

      self.synced_log_hash = fold_log_hash(
         &self.synced_log_hash,
         LOG_OP_REMOVE,
         &tth,
         stake,
         reserved_profit,
      );
      self.synced_seq += 1;

      let mut op_bytes = Vec::with_capacity(19);
      op_bytes.push(DELTA_OP_REMOVE);
      op_bytes.extend_from_slice(&(row_idx as u16).to_le_bytes());
      op_bytes.extend_from_slice(&stake.to_le_bytes());
      op_bytes.extend_from_slice(&reserved_profit.to_le_bytes());
      Ok(op_bytes)
   }

   /// Mirror on-chain `compact_active_book`.
   pub fn compact(&mut self) {
      let mut new_rows = Vec::new();
      let mut new_legs = Vec::new();
      let mut op_remap = [u8::MAX; MAX_BOOK_OPERATORS];
      let mut new_ops = Vec::new();
      self.row_by_hash.clear();
      for mut row in self.rows.drain(..) {
         if row.stake == 0 && row.reserved_profit == 0 {
            continue;
         }
         let old_start = row.leg_start as usize;
         let n = row.num_legs as usize;
         let new_start = new_legs.len() as u32;
         for leg in &self.legs[old_start..old_start + n] {
            let mut leg_copy = *leg;
            let old_op = leg_copy.operator_idx as usize;
            if op_remap[old_op] == u8::MAX {
               op_remap[old_op] = new_ops.len() as u8;
               new_ops.push(self.operators[old_op]);
            }
            leg_copy.operator_idx = op_remap[old_op];
            new_legs.push(leg_copy);
         }
         row.island_id = NO_ISLAND_ID;
         row.leg_start = new_start;
         let idx = new_rows.len();
         self.row_by_hash.insert(row.ticket_type_hash, idx);
         new_rows.push(row);
      }
      self.rows = new_rows;
      self.legs = new_legs;
      self.operators = new_ops;
      self.cached_islands.clear();
      let target_rows_len = ACTIVE_BOOK_HEADER_LEN + self.rows.len() * BOOK_ROW_LEN;
      let target_legs_len = ACTIVE_BOOK_LEGS_HEADER_LEN + self.legs.len() * BOOK_LEG_LEN;
      self.allocated_rows_bytes = self.allocated_rows_bytes.min(target_rows_len);
      self.allocated_legs_bytes = self.allocated_legs_bytes.min(target_legs_len);
   }

   pub fn live_row_indices(&self) -> Vec<usize> {
      self
         .rows
         .iter()
         .enumerate()
         .filter(|(_, r)| r.stake > 0 || r.reserved_profit > 0)
         .map(|(i, _)| i)
         .collect()
   }

   pub fn dead_row_count(&self) -> usize {
      self
         .rows
         .iter()
         .filter(|r| r.stake == 0 && r.reserved_profit == 0)
         .count()
   }

   pub fn gross_profit(&self) -> u64 {
      self.rows.iter().map(|r| r.reserved_profit).sum()
   }

   pub fn gross_total_payout(&self) -> u64 {
      self.rows.iter().map(|r| r.stake.saturating_add(r.reserved_profit)).sum()
   }
}
