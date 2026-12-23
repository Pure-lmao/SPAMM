//! `NV1L` `sol_log_data` wire codec and Solana JSON-RPC ordered delta fetcher.

use std::collections::BTreeMap;

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64_STD;
use pinocchio::Address;
use spamm_aggregator::{
   constants::{ADDRESS_LEN, MAX_RFQ_PARLAY_LEGS},
   helpers::sha256_parts,
   state::{
      CANONICAL_LEG_HASH_LEN, EventId, LOG_OP_ADD, LOG_OP_REMOVE, LOG_OP_ROLLBACK,
      MODE1_LOG_ADD_PREFIX_LEN, MODE1_LOG_HEADER_LEN, MODE1_LOG_MAGIC,
      MODE1_LOG_ROLLBACK_PREFIX_LEN, MODE1_LOG_VERSION, TICKET_KIND_PARLAY, TICKET_KIND_SINGLE,
      fold_log_hash, fold_rollback_log_hash, write_canonical_leg_hash_bytes,
      write_mode1_log_header,
   },
};

use crate::mirror::MirrorLegInput;

const PROGRAM_DATA_PREFIX: &str = "Program data: ";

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

/// Decode raw `NV1L` bytes emitted by on-chain `sol_log_data`.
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
         if kind != TICKET_KIND_SINGLE && kind != TICKET_KIND_PARLAY {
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
         if kind != TICKET_KIND_SINGLE && kind != TICKET_KIND_PARLAY {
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

/// Extract all valid `NV1L` events from Solana transaction `logMessages`.
pub fn parse_NV1L_from_log_messages(
   logs: &[String],
   target_encumbrance: Option<&Address>,
) -> Vec<Mode1LogEvent> {
   let mut out = Vec::new();
   for line in logs {
      let Some(rest) = line.strip_prefix(PROGRAM_DATA_PREFIX) else {
         continue;
      };
      for token in rest.split_whitespace() {
         let Ok(raw) = BASE64_STD.decode(token) else {
            continue;
         };
         let Ok(ev) = decode_NV1L_bytes(&raw) else {
            continue;
         };
         if let Some(target) = target_encumbrance {
            if ev.encumbrance_pda != *target {
               continue;
            }
         }
         out.push(ev);
      }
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

#[cfg(feature = "rpc")]
mod rpc_client {
   use std::str::FromStr;

   use pinocchio::Address;
   use solana_commitment_config::CommitmentConfig;
   use solana_pubkey::Pubkey;
   use solana_rpc_client::rpc_client::{GetConfirmedSignaturesForAddress2Config, RpcClient};
   use solana_rpc_client_api::client_error::ErrorKind;
   use solana_rpc_client_api::config::RpcTransactionConfig;
   use solana_rpc_client_api::request::RpcError;
   use solana_signature::Signature;
   use solana_transaction_status_client_types::UiTransactionEncoding;

   use super::{Mode1LogEvent, order_and_verify_log_gap, parse_NV1L_from_log_messages};

   #[derive(Clone, Debug)]
   pub struct RpcSignatureInfo {
      pub signature: String,
      pub slot: u64,
      pub err: Option<String>,
   }

   /// Solana JSON-RPC client wrapper for `NV1L` indexing and transaction submission.
   pub struct SolanaRpcClient {
      url: String,
      client: RpcClient,
   }

   impl SolanaRpcClient {
      pub fn new(url: impl Into<String>) -> Self {
         let url = url.into();
         let client = RpcClient::new_with_commitment(url.clone(), CommitmentConfig::confirmed());
         Self { url, client }
      }

      pub fn url(&self) -> &str {
         &self.url
      }

      pub fn inner(&self) -> &RpcClient {
         &self.client
      }

      pub fn get_account_data(&self, address: &Address) -> Result<Option<Vec<u8>>, String> {
         let pubkey = Pubkey::new_from_array(address.to_bytes());
         match self
            .client
            .get_account_with_commitment(&pubkey, CommitmentConfig::confirmed())
         {
            Ok(resp) => Ok(resp.value.map(|acc| acc.data)),
            Err(e) => {
               if matches!(e.kind(), ErrorKind::RpcError(RpcError::ForUser(_))) {
                  return Ok(None);
               }
               Err(format!("getAccountInfo({pubkey}): {e}"))
            }
         }
      }

      pub fn get_signatures_for_address(
         &self,
         address: &Address,
         before: Option<&str>,
         limit: usize,
      ) -> Result<Vec<RpcSignatureInfo>, String> {
         let pubkey = Pubkey::new_from_array(address.to_bytes());
         let before_sig = before
            .map(|s| Signature::from_str(s).map_err(|e| format!("invalid before signature {s}: {e}")))
            .transpose()?;
         let cfg = GetConfirmedSignaturesForAddress2Config {
            before: before_sig,
            until: None,
            limit: Some(limit.min(1000)),
            commitment: Some(CommitmentConfig::confirmed()),
         };
         let statuses = self
            .client
            .get_signatures_for_address_with_config(&pubkey, cfg)
            .map_err(|e| format!("getSignaturesForAddress({pubkey}): {e}"))?;
         Ok(statuses
            .into_iter()
            .map(|st| RpcSignatureInfo {
               signature: st.signature,
               slot: st.slot,
               err: st.err.map(|e| format!("{e:?}")),
            })
            .collect())
      }

      pub fn get_transaction_logs(&self, signature: &str) -> Result<Vec<String>, String> {
         let sig = Signature::from_str(signature)
            .map_err(|e| format!("invalid signature {signature}: {e}"))?;
         let cfg = RpcTransactionConfig {
            encoding: Some(UiTransactionEncoding::Json),
            commitment: Some(CommitmentConfig::confirmed()),
            max_supported_transaction_version: Some(0),
         };
         let tx = match self.client.get_transaction_with_config(&sig, cfg) {
            Ok(tx) => tx,
            Err(_) => return Ok(Vec::new()),
         };
         let logs = tx
            .transaction
            .meta
            .and_then(|m| Option::<Vec<String>>::from(m.log_messages))
            .unwrap_or_default();
         Ok(logs)
      }

      /// Fetch and verify all `NV1L` deltas covering `(synced_seq + 1)..=target_seq`.
      pub fn fetch_NV1L_delta_gap(
         &self,
         encumbrance_pda: &Address,
         synced_seq: u64,
         synced_hash: [u8; 32],
         target_seq: u64,
         target_hash: [u8; 32],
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
         let mut collected = Vec::new();
         let mut before: Option<String> = None;
         let mut reached_synced = false;

         for _page in 0..50 {
            let sigs = self.get_signatures_for_address(encumbrance_pda, before.as_deref(), 100)?;
            if sigs.is_empty() {
               break;
            }
            before = sigs.last().map(|s| s.signature.clone());
            for info in sigs {
               if info.err.is_some() {
                  continue;
               }
               let logs = self.get_transaction_logs(&info.signature)?;
               let parsed = parse_NV1L_from_log_messages(&logs, Some(encumbrance_pda));
               for ev in parsed {
                  if ev.seq <= synced_seq {
                     reached_synced = true;
                  } else if ev.seq <= target_seq {
                     collected.push(ev);
                  }
               }
            }
            if reached_synced {
               break;
            }
         }

         order_and_verify_log_gap(
            collected,
            synced_seq,
            synced_hash,
            target_seq,
            target_hash,
         )
      }
   }
}

#[cfg(feature = "rpc")]
pub use rpc_client::{RpcSignatureInfo, SolanaRpcClient};
