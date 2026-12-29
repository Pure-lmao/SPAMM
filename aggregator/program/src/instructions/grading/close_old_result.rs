//! Close an old `EventResultPda`, `MarketResultPda`, or `EventSeqPda` after
//! `RESULT_PDA_HOLD_OPEN_SECS` and return rent to the Market Operator (`operator`).
//!
//! Accounts (5):
//! 0. `operator` (writable signer) — Market Operator that owns the PDA; receives closed PDA rent
//! 1. `config_pda` (readonly)
//! 2. `result_pda` (writable)
//! 3. `clock_sysvar` (readonly)
//! 4. `system_program` (readonly)
//!
//! Data (seed suffix used to prove `operator` owns `result_pda`):
//! - `EventSeqPda` (`disc = 16`): `event_id_wire: [u8; 11]` (11 bytes)
//! - `EventResultPda` (`disc = 14`): `event_id_wire: [u8; 11] + period: u8` (12 bytes)
//! - `MarketResultPda` (`disc = 15`): `event_id_wire: [u8; 11] + player: u64 LE + mkt: u16 LE + period: u8` (22 bytes)

use pinocchio::{
   AccountView, ProgramResult, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;

use crate::{
   ID,
   constants::RESULT_PDA_HOLD_OPEN_SECS,
   helpers::{
      clock_unix_timestamp_u64, close_pda_return_rent, derive_event_result_pda,
      derive_event_seq_pda, derive_market_result_pda, verify_clock_sysvar, verify_config_pda,
      verify_signer, verify_system_program,
   },
   state::{
      EVENT_RESULT_DISCRIMINATOR, EVENT_SEQ_DISCRIMINATOR, EventId, EventResultPdaData,
      EventSeqPdaHeader, MARKET_RESULT_DISCRIMINATOR, MarketResultPdaData,
   },
};

pub const CLOSE_OLD_RESULT_IX_DISCRIMINATOR: u8 = 106;

const CLOSE_EVENT_SEQ_DATA_LEN: usize = EventId::WIRE_SIZE;
const CLOSE_EVENT_RESULT_DATA_LEN: usize = EventId::WIRE_SIZE + 1;
const CLOSE_MARKET_RESULT_DATA_LEN: usize = EventId::WIRE_SIZE + 8 + 2 + 1;

pub fn process(accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let [operator, config_pda, result_pda, clock_sysvar, system_program] = accounts else {
      log!("close_old_result: accounts mismatch");
      return Err(ProgramError::NotEnoughAccountKeys);
   };

   verify_signer(operator)?;
   verify_config_pda(config_pda, false)?;
   verify_clock_sysvar(clock_sysvar)?;
   verify_system_program(system_program)?;

   if unlikely(!result_pda.owned_by(&ID) || result_pda.is_data_empty()) {
      return Err(ProgramError::InvalidAccountOwner);
   }

   let finalized_at = {
      let raw = result_pda.try_borrow()?;
      let bytes = raw.as_ref();
      match bytes[0] {
         EVENT_RESULT_DISCRIMINATOR => {
            if unlikely(data.len() != CLOSE_EVENT_RESULT_DATA_LEN) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let er = EventResultPdaData::decode(bytes)?;
            let event_id_wire: &[u8; EventId::WIRE_SIZE] =
               data[..EventId::WIRE_SIZE].try_into().unwrap();
            let expected = derive_event_result_pda(
               operator.address(),
               event_id_wire,
               data[EventId::WIRE_SIZE],
               er.bump,
            );
            if unlikely(!address_eq(result_pda.address(), &expected)) {
               log!("close_old_result: operator/event_result PDA mismatch");
               return Err(ProgramError::IncorrectAuthority);
            }
            er.finalized_at
         }
         MARKET_RESULT_DISCRIMINATOR => {
            if unlikely(data.len() != CLOSE_MARKET_RESULT_DATA_LEN) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let mr = MarketResultPdaData::decode(bytes)?;
            let player = u64::from_le_bytes(
               data[EventId::WIRE_SIZE..EventId::WIRE_SIZE + 8]
                  .try_into()
                  .unwrap(),
            );
            let mkt = u16::from_le_bytes(
               data[EventId::WIRE_SIZE + 8..EventId::WIRE_SIZE + 10]
                  .try_into()
                  .unwrap(),
            );
            let period = data[EventId::WIRE_SIZE + 10];
            let event_id_wire: &[u8; EventId::WIRE_SIZE] =
               data[..EventId::WIRE_SIZE].try_into().unwrap();
            let expected = derive_market_result_pda(
               operator.address(),
               event_id_wire,
               player,
               mkt,
               period,
               mr.bump,
            );
            if unlikely(!address_eq(result_pda.address(), &expected)) {
               log!("close_old_result: operator/market_result PDA mismatch");
               return Err(ProgramError::IncorrectAuthority);
            }
            mr.finalized_at
         }
         EVENT_SEQ_DISCRIMINATOR => {
            if unlikely(data.len() != CLOSE_EVENT_SEQ_DATA_LEN) {
               return Err(ProgramError::InvalidInstructionData);
            }
            let es = EventSeqPdaHeader::decode(bytes)?;
            let event_id_wire: &[u8; EventId::WIRE_SIZE] =
               data[..EventId::WIRE_SIZE].try_into().unwrap();
            let expected = derive_event_seq_pda(
               operator.address(),
               event_id_wire,
               es.bump,
            );
            if unlikely(!address_eq(result_pda.address(), &expected)) {
               log!("close_old_result: operator/event_seq PDA mismatch");
               return Err(ProgramError::IncorrectAuthority);
            }
            es.updated_at
         }
         _ => return Err(ProgramError::InvalidAccountData),
      }
   };

   let now = clock_unix_timestamp_u64(clock_sysvar)?;
   let ready_at = finalized_at
      .checked_add(RESULT_PDA_HOLD_OPEN_SECS as u64)
      .ok_or(ProgramError::ArithmeticOverflow)?;
   if unlikely(now < ready_at) {
      log!("close_old_result: hold-open cooldown has not elapsed");
      return Err(ProgramError::InvalidInstructionData);
   }

   close_pda_return_rent(result_pda, operator)
}
