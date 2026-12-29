//! `NV1L` self-CPI inner-instruction wire codec and Solana JSON-RPC ordered delta fetcher.

use std::collections::BTreeMap;

use pinocchio::Address;
use spamm_aggregator::{
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   helpers::sha256_parts,
   instructions::portfolio::emit_mode1_log::EMIT_MODE1_LOG_IX_DISCRIMINATOR,
   state::{
      CANONICAL_LEG_HASH_LEN, EventId, LOG_OP_ADD, LOG_OP_REMOVE, LOG_OP_ROLLBACK,
      MM_ENCUMBRANCE_PDA_LEN, MODE1_LOG_ADD_PREFIX_LEN, MODE1_LOG_BUF_HEADER_LEN,
      MODE1_LOG_HEADER_LEN, MODE1_LOG_MAGIC, MODE1_LOG_ROLLBACK_PREFIX_LEN,
      MODE1_LOG_VERSION, Mode1LogBufferHeader, TICKET_KIND_NEGATED_PARLAY, TICKET_KIND_PARLAY,
      TICKET_KIND_SINGLE,
      fold_log_hash, fold_rollback_log_hash, write_canonical_leg_hash_bytes,
      write_mode1_log_header,
   },
};

use crate::mirror::MirrorLegInput;

/// Decoded inner instruction `(program_id, raw data)` extracted from `tx.meta.innerInstructions`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InnerInstructionEvent {
   pub program_id: Address,
   pub data: Vec<u8>,
}

/// Optional signature checkpoint so delta fetches only scan signatures newer than `last_synced_sig`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DeltaCheckpoint {
   pub last_synced_sig: Option<String>,
   pub last_synced_seq: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Mode1LogEvent {
   pub op: u8,
   pub encumbrance_pda: Address,
   pub seq: u64,
   pub stake: u64,
   pub reserved_profit: u64,
   /// Target `ticket_type_hash` (for `ADD` and `ROLLBACK`, matches `legs`; for `REMOVE`, removed row).
   pub ticket_type_hash: [u8; 32],
   /// Previous `ticket_type_hash` for `LOG_OP_ROLLBACK`; zeroed for `ADD` / `REMOVE`.
   pub from_ticket_type_hash: [u8; 32],
   pub kind: u8,
   pub legs: Vec<MirrorLegInput>,
}

/// Encode a `Mode1LogEvent` into exact on-chain `NV1L` wire bytes.
pub fn encode_NV1L_event(event: &Mode1LogEvent) -> Result<Vec<u8>, String> {
   match event.op {
      LOG_OP_REMOVE => {
         let mut out = vec![0u8; MODE1_LOG_HEADER_LEN];
         write_mode1_log_header(
            &mut out,
            LOG_OP_REMOVE,
            &event.encumbrance_pda,
            event.seq,
            event.stake,
            event.reserved_profit,
            &event.ticket_type_hash,
         );
         Ok(out)
      }
      LOG_OP_ADD => {
         let n = event.legs.len();
         if n == 0 || n > MAX_RFQ_PARLAY_LEGS {
            return Err(format!("invalid NV1L ADD leg count: {n}"));
         }
         let total_len = MODE1_LOG_ADD_PREFIX_LEN + n * CANONICAL_LEG_HASH_LEN;
         let mut out = vec![0u8; total_len];
         out[MODE1_LOG_HEADER_LEN] = event.kind;
         out[MODE1_LOG_HEADER_LEN + 1] = n as u8;
         for (i, leg) in event.legs.iter().enumerate() {
            let off = MODE1_LOG_ADD_PREFIX_LEN + i * CANONICAL_LEG_HASH_LEN;
            let mut leg_buf = [0u8; CANONICAL_LEG_HASH_LEN];
            write_canonical_leg_hash_bytes(
               &mut leg_buf,
               &leg.event_id,
               leg.player,
               leg.mkt,
               leg.period,
               &leg.operator,
               leg.side,
               leg.rollback_deadline,
               leg.odds_scaled,
            );
            out[off..off + CANONICAL_LEG_HASH_LEN].copy_from_slice(&leg_buf);
         }
         let computed_tth = sha256_parts(&[&out[MODE1_LOG_HEADER_LEN..total_len]]);
         if computed_tth != event.ticket_type_hash {
            return Err("NV1L ADD ticket_type_hash does not match canonical legs".to_string());
         }
         write_mode1_log_header(
            &mut out,
            LOG_OP_ADD,
            &event.encumbrance_pda,
            event.seq,
            event.stake,
            event.reserved_profit,
            &event.ticket_type_hash,
         );
         Ok(out)
      }
      LOG_OP_ROLLBACK => {
         let n = event.legs.len();
         if n == 0 || n > MAX_RFQ_PARLAY_LEGS {
            return Err(format!("invalid NV1L ROLLBACK leg count: {n}"));
         }
         let body_start = MODE1_LOG_HEADER_LEN + 32;
         let total_len = MODE1_LOG_ROLLBACK_PREFIX_LEN + n * CANONICAL_LEG_HASH_LEN;
         let mut out = vec![0u8; total_len];
         out[body_start] = event.kind;
         out[body_start + 1] = n as u8;
         for (i, leg) in event.legs.iter().enumerate() {
            let off = MODE1_LOG_ROLLBACK_PREFIX_LEN + i * CANONICAL_LEG_HASH_LEN;
            let mut leg_buf = [0u8; CANONICAL_LEG_HASH_LEN];
            write_canonical_leg_hash_bytes(
               &mut leg_buf,
               &leg.event_id,
               leg.player,
               leg.mkt,
               leg.period,
               &leg.operator,
               leg.side,
               leg.rollback_deadline,
               leg.odds_scaled,
            );
            out[off..off + CANONICAL_LEG_HASH_LEN].copy_from_slice(&leg_buf);
         }
         let computed_tth = sha256_parts(&[&out[body_start..total_len]]);
         if computed_tth != event.ticket_type_hash {
            return Err(
               "NV1L ROLLBACK new ticket_type_hash does not match canonical legs".to_string(),
            );
         }
         write_mode1_log_header(
            &mut out,
            LOG_OP_ROLLBACK,
            &event.encumbrance_pda,
            event.seq,
            event.stake,
            event.reserved_profit,
            &event.from_ticket_type_hash,
         );
         out[MODE1_LOG_HEADER_LEN..body_start].copy_from_slice(&event.ticket_type_hash);
         Ok(out)
      }
      other => Err(format!("unknown NV1L op: {other}")),
   }
}

fn decode_canonical_legs(raw_legs: &[u8], num_legs: usize, label: &str) -> Result<Vec<MirrorLegInput>, String> {
   let mut legs = Vec::with_capacity(num_legs);
   for i in 0..num_legs {
      let off = i * CANONICAL_LEG_HASH_LEN;
      let raw_leg = &raw_legs[off..off + CANONICAL_LEG_HASH_LEN];
      let event_id = EventId::decode(&raw_leg[0..11])
         .ok_or_else(|| format!("{label} invalid EventId bytes"))?;
      let player = read_u64_le(&raw_leg[11..19]);
      let mkt = u16::from_le_bytes([raw_leg[19], raw_leg[20]]);
      let period = raw_leg[21];
      let mut op_bytes = [0u8; ADDRESS_LEN];
      op_bytes.copy_from_slice(&raw_leg[22..54]);
      let operator = Address::new_from_array(op_bytes);
      let side = raw_leg[54];
      let rollback_deadline = u64::from_le_bytes([
         raw_leg[55], raw_leg[56], raw_leg[57], raw_leg[58],
         raw_leg[59], raw_leg[60], raw_leg[61], raw_leg[62],
      ]);
      let odds_scaled = u32::from_le_bytes([raw_leg[63], raw_leg[64], raw_leg[65], raw_leg[66]]);
      legs.push(MirrorLegInput {
         event_id,
         player,
         mkt,
         period,
         operator,
         side,
         rollback_deadline,
         odds_scaled,
      });
   }
   Ok(legs)
}

/// Decode raw `NV1L` bytes emitted by `emit_mode1_log` self-CPI inner instructions (or `NRB1` ring buffer).
pub fn decode_NV1L_bytes(data: &[u8]) -> Result<Mode1LogEvent, String> {
   if data.len() < MODE1_LOG_HEADER_LEN {
      return Err(format!(
         "NV1L record too short: {} < {MODE1_LOG_HEADER_LEN}",
         data.len()
      ));
   }
   if data[0..4] != MODE1_LOG_MAGIC {
      return Err("invalid NV1L magic".to_string());
   }
   let version = data[4];
   if version != MODE1_LOG_VERSION {
      return Err(format!("unsupported NV1L version: {version}"));
   }
   let op = data[5];
   let mut enc_bytes = [0u8; ADDRESS_LEN];
   enc_bytes.copy_from_slice(&data[6..38]);
   let encumbrance_pda = Address::new_from_array(enc_bytes);
   let seq = read_u64_le(&data[38..46]);
   let stake = read_u64_le(&data[46..54]);
   let reserved_profit = read_u64_le(&data[54..62]);
   let mut header_tth = [0u8; 32];
   header_tth.copy_from_slice(&data[62..94]);

   match op {
      LOG_OP_REMOVE => {
         if data.len() != MODE1_LOG_HEADER_LEN {
            return Err(format!(
               "NV1L REMOVE unexpected length: {} != {MODE1_LOG_HEADER_LEN}",
               data.len()
            ));
         }
         Ok(Mode1LogEvent {
            op,
            encumbrance_pda,
            seq,
            stake,
            reserved_profit,
            ticket_type_hash: header_tth,
            from_ticket_type_hash: [0u8; 32],
            kind: 0,
            legs: Vec::new(),
         })
      }
      LOG_OP_ADD => {
         if data.len() < MODE1_LOG_ADD_PREFIX_LEN {
            return Err("NV1L ADD missing kind/num_legs prefix".to_string());
         }
         let kind = data[94];
         let num_legs = data[95] as usize;
         if kind != TICKET_KIND_SINGLE
            && kind != TICKET_KIND_PARLAY
            && kind != TICKET_KIND_NEGATED_PARLAY
         {
            return Err(format!("NV1L ADD invalid kind: {kind}"));
         }
         if num_legs == 0 || num_legs > MAX_RFQ_PARLAY_LEGS {
            return Err(format!("NV1L ADD invalid num_legs: {num_legs}"));
         }
         let expected_len = MODE1_LOG_ADD_PREFIX_LEN + num_legs * CANONICAL_LEG_HASH_LEN;
         if data.len() != expected_len {
            return Err(format!(
               "NV1L ADD length mismatch: {} != {expected_len}",
               data.len()
            ));
         }
         let computed_tth = sha256_parts(&[&data[MODE1_LOG_HEADER_LEN..expected_len]]);
         if computed_tth != header_tth {
            return Err("NV1L ADD ticket_type_hash verification failed".to_string());
         }
         let legs = decode_canonical_legs(&data[MODE1_LOG_ADD_PREFIX_LEN..expected_len], num_legs, "NV1L ADD")?;
         Ok(Mode1LogEvent {
            op,
            encumbrance_pda,
            seq,
            stake,
            reserved_profit,
            ticket_type_hash: header_tth,
            from_ticket_type_hash: [0u8; 32],
            kind,
            legs,
         })
      }
      LOG_OP_ROLLBACK => {
         if data.len() < MODE1_LOG_ROLLBACK_PREFIX_LEN {
            return Err("NV1L ROLLBACK missing to_tth/kind/num_legs prefix".to_string());
         }
         let body_start = MODE1_LOG_HEADER_LEN + 32;
         let mut to_tth = [0u8; 32];
         to_tth.copy_from_slice(&data[MODE1_LOG_HEADER_LEN..body_start]);
         let kind = data[body_start];
         let num_legs = data[body_start + 1] as usize;
         if kind != TICKET_KIND_SINGLE
            && kind != TICKET_KIND_PARLAY
            && kind != TICKET_KIND_NEGATED_PARLAY
         {
            return Err(format!("NV1L ROLLBACK invalid kind: {kind}"));
         }
         if num_legs == 0 || num_legs > MAX_RFQ_PARLAY_LEGS {
            return Err(format!("NV1L ROLLBACK invalid num_legs: {num_legs}"));
         }
         let expected_len = MODE1_LOG_ROLLBACK_PREFIX_LEN + num_legs * CANONICAL_LEG_HASH_LEN;
         if data.len() != expected_len {
            return Err(format!(
               "NV1L ROLLBACK length mismatch: {} != {expected_len}",
               data.len()
            ));
         }
         let computed_tth = sha256_parts(&[&data[body_start..expected_len]]);
         if computed_tth != to_tth {
            return Err("NV1L ROLLBACK new ticket_type_hash verification failed".to_string());
         }
         let legs = decode_canonical_legs(
            &data[MODE1_LOG_ROLLBACK_PREFIX_LEN..expected_len],
            num_legs,
            "NV1L ROLLBACK",
         )?;
         Ok(Mode1LogEvent {
            op,
            encumbrance_pda,
            seq,
            stake,
            reserved_profit,
            ticket_type_hash: to_tth,
            from_ticket_type_hash: header_tth,
            kind,
            legs,
         })
      }
      other => Err(format!("NV1L unknown op: {other}")),
   }
}

/// Decode raw `emit_mode1_log` self-CPI instruction data (`[153, <NV1L bytes>]`).
pub fn decode_emit_mode1_log_ix_data(data: &[u8]) -> Result<Mode1LogEvent, String> {
   let Some((&disc, payload)) = data.split_first() else {
      return Err("empty inner instruction data".to_string());
   };
   if disc != EMIT_MODE1_LOG_IX_DISCRIMINATOR {
      return Err(format!(
         "unexpected emit_mode1_log discriminator: {disc} != {EMIT_MODE1_LOG_IX_DISCRIMINATOR}"
      ));
   }
   decode_NV1L_bytes(payload)
}

/// Extract all valid `NV1L` events emitted via self-CPI inner instructions by `target_program_id`.
pub fn parse_NV1L_from_inner_instructions(
   inner_ixs: &[InnerInstructionEvent],
   target_program_id: &Address,
   target_encumbrance: Option<&Address>,
) -> Vec<Mode1LogEvent> {
   let mut out = Vec::new();
   for ix in inner_ixs {
      if ix.program_id != *target_program_id {
         continue;
      }
      let Ok(ev) = decode_emit_mode1_log_ix_data(&ix.data) else {
         continue;
      };
      if let Some(target) = target_encumbrance {
         if ev.encumbrance_pda != *target {
            continue;
         }
      }
      out.push(ev);
   }
   out
}

/// Deduplicate, filter to `(start_seq + 1)..=target_seq`, order strictly ascending by `seq`,
/// and verify that rolling `fold_log_hash` from `start_hash` reproduces `expected_hash`.
pub fn order_and_verify_log_gap(
   events: Vec<Mode1LogEvent>,
   start_seq: u64,
   start_hash: [u8; 32],
   target_seq: u64,
   expected_hash: [u8; 32],
) -> Result<Vec<Mode1LogEvent>, String> {
   if target_seq < start_seq {
      return Err(format!(
         "target_seq ({target_seq}) < start_seq ({start_seq})"
      ));
   }
   if target_seq == start_seq {
      if start_hash != expected_hash {
         return Err("log hash mismatch at identical seq".to_string());
      }
      return Ok(Vec::new());
   }

   let mut by_seq: BTreeMap<u64, Mode1LogEvent> = BTreeMap::new();
   for ev in events {
      if ev.seq <= start_seq || ev.seq > target_seq {
         continue;
      }
      if let Some(existing) = by_seq.get(&ev.seq) {
         if existing != &ev {
            return Err(format!("conflicting NV1L events for seq {}", ev.seq));
         }
      } else {
         by_seq.insert(ev.seq, ev);
      }
   }

   let expected_count = (target_seq - start_seq) as usize;
   if by_seq.len() != expected_count {
      let mut missing = Vec::new();
      for s in (start_seq + 1)..=target_seq {
         if !by_seq.contains_key(&s) {
            missing.push(s);
            if missing.len() >= 8 {
               break;
            }
         }
      }
      return Err(format!(
         "missing NV1L events in seq {}..={target_seq}: found {}, missing {:?}",
         start_seq + 1,
         by_seq.len(),
         missing
      ));
   }

   let mut ordered = Vec::with_capacity(expected_count);
   let mut cur_hash = start_hash;
   for expected_seq in (start_seq + 1)..=target_seq {
      let ev = by_seq
         .remove(&expected_seq)
         .ok_or_else(|| format!("missing seq {expected_seq}"))?;
      cur_hash = if ev.op == LOG_OP_ROLLBACK {
         fold_rollback_log_hash(
            &cur_hash,
            &ev.from_ticket_type_hash,
            &ev.ticket_type_hash,
            ev.stake,
            ev.reserved_profit,
         )
      } else {
         fold_log_hash(
            &cur_hash,
            ev.op,
            &ev.ticket_type_hash,
            ev.stake,
            ev.reserved_profit,
         )
      };
      ordered.push(ev);
   }

   if cur_hash != expected_hash {
      return Err(format!(
         "rolling log_hash mismatch at seq {target_seq}: computed {:02x?}, expected {:02x?}",
         &cur_hash[..8],
         &expected_hash[..8]
      ));
   }

   Ok(ordered)
}

fn read_u64_le(bytes: &[u8]) -> u64 {
   u64::from_le_bytes([
      bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
   ])
}

/// Decode all compact records from the trailing `NRB1` ring buffer inside `MmEncumbrancePdaData`.
/// Returns `Ok(None)` if the account has no initialized ring buffer.
/// Returns `Ok(Some((oldest_seq, newest_seq, events)))` when initialized.
pub fn decode_ring_buffer(
   encumbrance_data: &[u8],
   encumbrance_pda: &Address,
) -> Result<Option<(u64, u64, Vec<Mode1LogEvent>)>, String> {
   let ring_start = MM_ENCUMBRANCE_PDA_LEN + MODE1_LOG_BUF_HEADER_LEN;
   if encumbrance_data.len() < ring_start {
      return Ok(None);
   }
   let Some(hdr) = Mode1LogBufferHeader::view_checked(encumbrance_data) else {
      return Ok(None);
   };
   let head = hdr.head_offset() as usize;
   let used = hdr.used_bytes() as usize;
   let oldest_seq = hdr.oldest_seq();
   let newest_seq = hdr.newest_seq();
   let capacity = hdr.capacity() as usize;

   if capacity == 0 || encumbrance_data.len() < ring_start + capacity {
      return Err(format!(
         "NRB1 ring buffer capacity {capacity} exceeds account len {}",
         encumbrance_data.len()
      ));
   }
   if used > capacity || head >= capacity {
      return Err(format!(
         "NRB1 ring buffer invalid header: head={head}, used={used}, capacity={capacity}"
      ));
   }
   if used == 0 {
      return Ok(Some((oldest_seq, newest_seq, Vec::new())));
   }

   let ring = &encumbrance_data[ring_start..ring_start + capacity];
   let mut events = Vec::new();
   let mut off = head;
   let mut consumed = 0usize;
   let mut full_nv1l = Vec::with_capacity(MODE1_LOG_ADD_PREFIX_LEN + 4 * CANONICAL_LEG_HASH_LEN);

   while consumed < used {
      if capacity - off < 2 {
         let pad = capacity - off;
         if consumed + pad > used {
            return Err("NRB1 ring buffer implicit tail pad exceeds used_bytes".to_string());
         }
         consumed += pad;
         off = 0;
         continue;
      }
      let compact_len = u16::from_le_bytes([ring[off], ring[off + 1]]) as usize;
      if compact_len == 0 {
         let pad = capacity - off;
         if consumed + pad > used {
            return Err("NRB1 ring buffer wrap sentinel pad exceeds used_bytes".to_string());
         }
         consumed += pad;
         off = 0;
         continue;
      }
      let total = 2 + compact_len;
      if off + total > capacity {
         return Err(format!(
            "NRB1 ring buffer record truncated at off={off}, len={compact_len}, capacity={capacity}"
         ));
      }
      if consumed + total > used {
         return Err(format!(
            "NRB1 ring buffer record exceeds used_bytes: consumed={consumed}, total={total}, used={used}"
         ));
      }
      let compact = &ring[off + 2..off + total];
      full_nv1l.clear();
      full_nv1l.extend_from_slice(&MODE1_LOG_MAGIC);
      full_nv1l.push(MODE1_LOG_VERSION);
      full_nv1l.push(compact[0]);
      full_nv1l.extend_from_slice(encumbrance_pda.as_ref());
      full_nv1l.extend_from_slice(&compact[1..]);
      let ev = decode_NV1L_bytes(&full_nv1l)
         .map_err(|e| format!("NRB1 ring buffer invalid record at off={off}: {e}"))?;
      events.push(ev);
      off += total;
      if off == capacity {
         off = 0;
      }
      consumed += total;
   }

   Ok(Some((oldest_seq, newest_seq, events)))
}

/// Choose the safe `DeltaCheckpoint::last_synced_sig` from fetched `(signature, seqs)` pairs
/// ordered newest-first.
///
/// Only selects a signature that emitted `ev.seq == target_seq` and did NOT also emit any
/// `ev.seq > target_seq` (since Solana RPC `until` is exclusive and would skip those events).
/// Falls back to the newest signature whose events all satisfy `ev.seq <= target_seq` if no
/// clean `target_seq` signature exists; returns `None` otherwise so the caller keeps its prior
/// checkpoint.
pub fn select_checkpoint_sig(
   tx_seqs: &[(String, Vec<u64>)],
   target_seq: u64,
) -> Option<String> {
   let mut fallback: Option<&str> = None;
   for (sig, seqs) in tx_seqs {
      if seqs.is_empty() {
         continue;
      }
      if seqs.iter().any(|&s| s > target_seq) {
         continue;
      }
      if seqs.iter().any(|&s| s == target_seq) {
         return Some(sig.clone());
      }
      if fallback.is_none() {
         fallback = Some(sig.as_str());
      }
   }
   fallback.map(str::to_string)
}

#[cfg(feature = "rpc")]
mod rpc_client {
   use super::{decode_ring_buffer, select_checkpoint_sig};
   use std::str::FromStr;
   use std::thread;
   use std::time::Duration;

   use pinocchio::Address;
   use solana_commitment_config::CommitmentConfig;
   use solana_pubkey::Pubkey;
   use solana_rpc_client::rpc_client::{GetConfirmedSignaturesForAddress2Config, RpcClient};
   use solana_rpc_client_api::config::RpcTransactionConfig;
   use solana_signature::Signature;
   use solana_transaction_status_client_types::{
      EncodedTransaction, UiInnerInstructions, UiInstruction, UiLoadedAddresses, UiMessage,
      UiTransactionEncoding,
   };

   use super::{
      DeltaCheckpoint, InnerInstructionEvent, Mode1LogEvent, order_and_verify_log_gap,
      parse_NV1L_from_inner_instructions,
   };

   const MAX_RPC_RETRIES: u32 = 3;
   const INITIAL_BACKOFF_MS: u64 = 200;
   const SIGNATURE_PAGE_LIMIT: usize = 1000;

   #[derive(Clone, Debug)]
   pub struct RpcSignatureInfo {
      pub signature: String,
      pub slot: u64,
      pub err: Option<String>,
   }

   /// Solana JSON-RPC client wrapper for `NV1L` self-CPI indexing and transaction submission.
   pub struct SolanaRpcClient {
      url: String,
      client: RpcClient,
      fallback_url: Option<String>,
      fallback_client: Option<RpcClient>,
   }

   fn parse_b58_address(s: &str) -> Result<Address, String> {
      let bytes = bs58::decode(s)
         .into_vec()
         .map_err(|e| format!("invalid base58 pubkey {s:?}: {e}"))?;
      if bytes.len() != 32 {
         return Err(format!("pubkey {s:?} has {} bytes, expected 32", bytes.len()));
      }
      let mut arr = [0u8; 32];
      arr.copy_from_slice(&bytes);
      Ok(Address::new_from_array(arr))
   }

   fn retry_rpc<T, F>(label: &str, mut op: F) -> Result<T, String>
   where
      F: FnMut() -> Result<T, String>,
   {
      let mut last_err = String::new();
      for attempt in 0..MAX_RPC_RETRIES {
         match op() {
            Ok(val) => return Ok(val),
            Err(err) => {
               last_err = err;
               if attempt + 1 < MAX_RPC_RETRIES {
                  let delay = INITIAL_BACKOFF_MS.saturating_mul(1u64 << attempt);
                  thread::sleep(Duration::from_millis(delay));
               }
            }
         }
      }
      Err(format!("{label} failed after {MAX_RPC_RETRIES} attempts: {last_err}"))
   }

   impl SolanaRpcClient {
      pub fn new(url: impl Into<String>) -> Self {
         let url = url.into();
         let client = RpcClient::new_with_commitment(url.clone(), CommitmentConfig::confirmed());
         Self {
            url,
            client,
            fallback_url: None,
            fallback_client: None,
         }
      }

      pub fn with_fallback(
         primary_url: impl Into<String>,
         fallback_url: impl Into<String>,
      ) -> Self {
         let url = primary_url.into();
         let fallback_url = fallback_url.into();
         let client = RpcClient::new_with_commitment(url.clone(), CommitmentConfig::confirmed());
         let fallback_client =
            RpcClient::new_with_commitment(fallback_url.clone(), CommitmentConfig::confirmed());
         Self {
            url,
            client,
            fallback_url: Some(fallback_url),
            fallback_client: Some(fallback_client),
         }
      }

      pub fn url(&self) -> &str {
         &self.url
      }

      pub fn fallback_url(&self) -> Option<&str> {
         self.fallback_url.as_deref()
      }

      pub fn inner(&self) -> &RpcClient {
         &self.client
      }

      pub fn get_account_data(&self, address: &Address) -> Result<Option<Vec<u8>>, String> {
         let pubkey = Pubkey::new_from_array(address.to_bytes());
         let mut last_err = None;
         for attempt in 0..3 {
            match self
               .client
               .get_account_with_commitment(&pubkey, CommitmentConfig::confirmed())
            {
               Ok(resp) => return Ok(resp.value.map(|acc| acc.data)),
               Err(e) => {
                  last_err = Some(format!("getAccountInfo({pubkey}): {e}"));
                  if attempt < 2 {
                     std::thread::sleep(std::time::Duration::from_millis(150 * (attempt + 1)));
                  }
               }
            }
         }
         if let Some(ref fb) = self.fallback_client {
            match fb.get_account_with_commitment(&pubkey, CommitmentConfig::confirmed()) {
               Ok(resp) => return Ok(resp.value.map(|acc| acc.data)),
               Err(e) => {
                  return Err(format!(
                     "{}; fallback getAccountInfo({pubkey}): {e}",
                     last_err.unwrap_or_default()
                  ));
               }
            }
         }
         Err(last_err.unwrap_or_else(|| format!("getAccountInfo({pubkey}): unknown error")))
      }

      pub fn get_multiple_accounts_data(
         &self,
         addresses: &[Address],
      ) -> Result<Vec<Option<Vec<u8>>>, String> {
         let pubkeys: Vec<Pubkey> = addresses
            .iter()
            .map(|a| Pubkey::new_from_array(a.to_bytes()))
            .collect();
         let fetch = |client: &RpcClient| {
            client
               .get_multiple_accounts_with_commitment(&pubkeys, CommitmentConfig::confirmed())
               .map(|resp| resp.value.into_iter().map(|opt| opt.map(|a| a.data)).collect())
               .map_err(|e| format!("getMultipleAccounts({}): {e}", pubkeys.len()))
         };
         match retry_rpc("primary getMultipleAccounts", || fetch(&self.client)) {
            Ok(v) => Ok(v),
            Err(primary_err) => {
               let Some(fb) = &self.fallback_client else {
                  return Err(primary_err);
               };
               retry_rpc("fallback getMultipleAccounts", || fetch(fb))
                  .map_err(|fb_err| format!("{primary_err}; {fb_err}"))
            }
         }
      }

      pub fn get_signatures_for_address(
         &self,
         address: &Address,
         before: Option<&str>,
         limit: usize,
      ) -> Result<Vec<RpcSignatureInfo>, String> {
         self.get_signatures_for_address_with_until(address, before, None, limit)
      }

      pub fn get_signatures_for_address_with_until(
         &self,
         address: &Address,
         before: Option<&str>,
         until: Option<&str>,
         limit: usize,
      ) -> Result<Vec<RpcSignatureInfo>, String> {
         let pubkey = Pubkey::new_from_array(address.to_bytes());
         let before_sig = before
            .map(|s| Signature::from_str(s).map_err(|e| format!("invalid before signature {s}: {e}")))
            .transpose()?;
         let until_sig = until
            .map(|s| Signature::from_str(s).map_err(|e| format!("invalid until signature {s}: {e}")))
            .transpose()?;
         let fetch = |client: &RpcClient| {
            let cfg = GetConfirmedSignaturesForAddress2Config {
               before: before_sig,
               until: until_sig,
               limit: Some(limit.min(SIGNATURE_PAGE_LIMIT)),
               commitment: Some(CommitmentConfig::confirmed()),
            };
            client
               .get_signatures_for_address_with_config(&pubkey, cfg)
               .map_err(|e| format!("getSignaturesForAddress({pubkey}): {e}"))
         };
         let statuses = match retry_rpc("primary getSignaturesForAddress", || fetch(&self.client)) {
            Ok(s) => s,
            Err(primary_err) => {
               let Some(fb) = &self.fallback_client else {
                  return Err(primary_err);
               };
               retry_rpc("fallback getSignaturesForAddress", || fetch(fb))
                  .map_err(|fb_err| format!("{primary_err}; {fb_err}"))?
            }
         };
         Ok(statuses
            .into_iter()
            .map(|st| RpcSignatureInfo {
               signature: st.signature,
               slot: st.slot,
               err: st.err.map(|e| format!("{e:?}")),
            })
            .collect())
      }

      /// Fetch decoded inner instructions for `signature` from primary RPC (with retries and
      /// optional archival fallback). Never swallows RPC errors.
      pub fn get_transaction_inner_instructions(
         &self,
         signature: &str,
      ) -> Result<Vec<InnerInstructionEvent>, String> {
         let sig = Signature::from_str(signature)
            .map_err(|e| format!("invalid signature {signature}: {e}"))?;
         let cfg = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Json),
            commitment: Some(CommitmentConfig::confirmed()),
            max_supported_transaction_version: Some(1),
         };
         let fetch = |client: &RpcClient| {
            client
               .get_transaction_with_config(&sig, cfg)
               .map_err(|e| format!("getTransaction({signature}): {e}"))
         };
         let tx = match retry_rpc("primary getTransaction", || fetch(&self.client)) {
            Ok(tx) => tx,
            Err(primary_err) => {
               let Some(fb) = &self.fallback_client else {
                  return Err(primary_err);
               };
               retry_rpc("fallback getTransaction", || fetch(fb))
                  .map_err(|fb_err| format!("{primary_err}; {fb_err}"))?
            }
         };

         let mut all_keys: Vec<Address> = Vec::new();
         if let EncodedTransaction::Json(ui_tx) = tx.transaction.transaction {
            match ui_tx.message {
               UiMessage::Raw(raw) => {
                  for k in raw.account_keys {
                     all_keys.push(parse_b58_address(&k)?);
                  }
               }
               UiMessage::Parsed(parsed) => {
                  for k in parsed.account_keys {
                     all_keys.push(parse_b58_address(&k.pubkey)?);
                  }
               }
            }
         } else {
            return Err(format!("getTransaction({signature}): unexpected non-JSON encoding"));
         }

         let Some(meta) = tx.transaction.meta else {
            return Err(format!("getTransaction({signature}): missing transaction meta"));
         };
         if let Some(loaded) = Option::<UiLoadedAddresses>::from(meta.loaded_addresses) {
            for k in loaded.writable {
               all_keys.push(parse_b58_address(&k)?);
            }
            for k in loaded.readonly {
               all_keys.push(parse_b58_address(&k)?);
            }
         }

         let mut out = Vec::new();
         if let Some(groups) = Option::<Vec<UiInnerInstructions>>::from(meta.inner_instructions) {
            for group in groups {
               for ui_ix in group.instructions {
                  if let UiInstruction::Compiled(ci) = ui_ix {
                     let Some(&program_id) = all_keys.get(ci.program_id_index as usize) else {
                        return Err(format!(
                           "getTransaction({signature}): inner ix program_id_index {} out of bounds ({})",
                           ci.program_id_index,
                           all_keys.len()
                        ));
                     };
                     let data = bs58::decode(&ci.data).into_vec().map_err(|e| {
                        format!("getTransaction({signature}): invalid base58 inner ix data: {e}")
                     })?;
                     out.push(InnerInstructionEvent { program_id, data });
                  }
               }
            }
         }
         Ok(out)
      }

      /// Fetch and verify all `NV1L` deltas covering `(synced_seq + 1)..=target_seq`.
      pub fn fetch_NV1L_delta_gap(
         &self,
         program_id: &Address,
         encumbrance_pda: &Address,
         synced_seq: u64,
         synced_hash: [u8; 32],
         target_seq: u64,
         target_hash: [u8; 32],
      ) -> Result<Vec<Mode1LogEvent>, String> {
         self.fetch_NV1L_delta_gap_since(
            program_id,
            encumbrance_pda,
            synced_seq,
            synced_hash,
            target_seq,
            target_hash,
            None,
         )
      }

      /// Try recovering `(synced_seq + 1)..=target_seq` from the trailing `NRB1` ring buffer in
      /// `encumbrance_data` (0 extra RPC calls). Falls back transparently to
      /// `fetch_NV1L_delta_gap_since` if the ring is absent, too small, or lagged behind `synced_seq`.
      #[allow(clippy::too_many_arguments)]
      pub fn fetch_NV1L_delta_gap_ring_first(
         &self,
         program_id: &Address,
         encumbrance_pda: &Address,
         encumbrance_data: &[u8],
         synced_seq: u64,
         synced_hash: [u8; 32],
         target_seq: u64,
         target_hash: [u8; 32],
         checkpoint: Option<&mut DeltaCheckpoint>,
      ) -> Result<Vec<Mode1LogEvent>, String> {
         if target_seq == synced_seq {
            return order_and_verify_log_gap(
               Vec::new(),
               synced_seq,
               synced_hash,
               target_seq,
               target_hash,
            );
         }
         if let Ok(Some((oldest_seq, newest_seq, events))) =
            decode_ring_buffer(encumbrance_data, encumbrance_pda)
         {
            if oldest_seq > 0 && oldest_seq <= synced_seq + 1 && newest_seq >= target_seq {
               let filtered: Vec<Mode1LogEvent> = events
                  .into_iter()
                  .filter(|ev| ev.seq > synced_seq && ev.seq <= target_seq)
                  .collect();
               if let Ok(ordered) = order_and_verify_log_gap(
                  filtered,
                  synced_seq,
                  synced_hash,
                  target_seq,
                  target_hash,
               ) {
                  return Ok(ordered);
               }
            }
         }
         self.fetch_NV1L_delta_gap_since(
            program_id,
            encumbrance_pda,
            synced_seq,
            synced_hash,
            target_seq,
            target_hash,
            checkpoint,
         )
      }

      #[allow(clippy::too_many_arguments)]
      fn collect_NV1L_delta_gap(
         &self,
         program_id: &Address,
         encumbrance_pda: &Address,
         synced_seq: u64,
         target_seq: u64,
         until_sig: Option<&str>,
      ) -> Result<(Vec<Mode1LogEvent>, Option<String>), String> {
         let mut collected = Vec::new();
         let mut tx_seqs: Vec<(String, Vec<u64>)> = Vec::new();
         let mut before: Option<String> = None;
         let mut reached_synced = false;

         loop {
            let sigs = self.get_signatures_for_address_with_until(
               encumbrance_pda,
               before.as_deref(),
               until_sig,
               SIGNATURE_PAGE_LIMIT,
            )?;
            if sigs.is_empty() {
               break;
            }
            before = sigs.last().map(|s| s.signature.clone());
            let page_len = sigs.len();
            let valid_sigs: Vec<String> = sigs
               .into_iter()
               .filter(|info| info.err.is_none())
               .map(|info| info.signature)
               .collect();

            const TX_BATCH: usize = 16;
            for batch in valid_sigs.chunks(TX_BATCH) {
               let fetched: Vec<Result<Vec<InnerInstructionEvent>, String>> =
                  std::thread::scope(|s| {
                     let handles: Vec<_> = batch
                        .iter()
                        .map(|sig| s.spawn(|| self.get_transaction_inner_instructions(sig)))
                        .collect();
                     handles
                        .into_iter()
                        .map(|h| h.join().expect("getTransaction worker panicked"))
                        .collect()
                  });
               for (sig, inner_res) in batch.iter().zip(fetched) {
                  let inner_ixs = inner_res?;
                  let parsed = parse_NV1L_from_inner_instructions(
                     &inner_ixs,
                     program_id,
                     Some(encumbrance_pda),
                  );
                  if !parsed.is_empty() {
                     let seqs: Vec<u64> = parsed.iter().map(|ev| ev.seq).collect();
                     tx_seqs.push((sig.clone(), seqs));
                  }
                  for ev in parsed {
                     if ev.seq <= synced_seq {
                        reached_synced = true;
                     } else if ev.seq <= target_seq {
                        collected.push(ev);
                     }
                  }
                  if reached_synced {
                     break;
                  }
               }
               if reached_synced {
                  break;
               }
            }
            if reached_synced || page_len < SIGNATURE_PAGE_LIMIT {
               break;
            }
         }

         let checkpoint_sig = select_checkpoint_sig(&tx_seqs, target_seq);
         Ok((collected, checkpoint_sig))
      }

      /// Fetch and verify all `NV1L` deltas covering `(synced_seq + 1)..=target_seq`, paginating
      /// without a hardcoded page cap and optionally using / advancing a `DeltaCheckpoint`.
      #[allow(clippy::too_many_arguments)]
      pub fn fetch_NV1L_delta_gap_since(
         &self,
         program_id: &Address,
         encumbrance_pda: &Address,
         synced_seq: u64,
         synced_hash: [u8; 32],
         target_seq: u64,
         target_hash: [u8; 32],
         mut checkpoint: Option<&mut DeltaCheckpoint>,
      ) -> Result<Vec<Mode1LogEvent>, String> {
         if target_seq == synced_seq {
            return order_and_verify_log_gap(
               Vec::new(),
               synced_seq,
               synced_hash,
               target_seq,
               target_hash,
            );
         }
         let until_sig = checkpoint
            .as_deref()
            .and_then(|cp| cp.last_synced_sig.as_deref())
            .map(str::to_string);

         let (collected, next_sig) = self.collect_NV1L_delta_gap(
            program_id,
            encumbrance_pda,
            synced_seq,
            target_seq,
            until_sig.as_deref(),
         )?;
         let (ordered, checkpoint_sig) = match order_and_verify_log_gap(
            collected,
            synced_seq,
            synced_hash,
            target_seq,
            target_hash,
         ) {
            Ok(ordered) => (ordered, next_sig),
            Err(_) if until_sig.is_some() => {
               let (retry_collected, retry_sig) = self.collect_NV1L_delta_gap(
                  program_id,
                  encumbrance_pda,
                  synced_seq,
                  target_seq,
                  None,
               )?;
               let ordered = order_and_verify_log_gap(
                  retry_collected,
                  synced_seq,
                  synced_hash,
                  target_seq,
                  target_hash,
               )?;
               (ordered, retry_sig)
            }
            Err(e) => return Err(e),
         };

         if let Some(cp) = checkpoint.as_deref_mut() {
            if let Some(sig) = checkpoint_sig {
               cp.last_synced_sig = Some(sig);
            }
            cp.last_synced_seq = target_seq;
         }
         Ok(ordered)
      }
   }
}

#[cfg(feature = "rpc")]
pub use rpc_client::{RpcSignatureInfo, SolanaRpcClient};
