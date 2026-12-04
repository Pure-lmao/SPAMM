use pinocchio::{
   account::AccountView, address::address_eq, error::ProgramError, hint::unlikely, Address, ProgramResult,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::checks::admin_is;
use spamm_aggregator::{
   helpers::verify_signer,
   state::{
      EventGameState, EventId, EventStateData, EVENT_STATE_DISCRIMINATOR,
      EVENT_STATE_HEADER_LEN, EVENT_STATE_SEED,
   },
};

pub const UPDATE_EVENT_STATE_IX_DISCRIMINATOR: u8 = 114;

pub fn process(program_id: &Address, accounts: &mut [AccountView], data: &[u8]) -> ProgramResult {
   let event_len = EventId::WIRE_SIZE;
   if unlikely(data.len() != event_len + 2 + 8) {
      log!("update_event_state: data len");
      return Err(ProgramError::InvalidInstructionData);
   }
   let event_id = EventId::decode(&data[..event_len]).ok_or(ProgramError::InvalidInstructionData)?;
   let sequence = u16::from_le_bytes([data[event_len], data[event_len + 1]]);
   let game_state = EventGameState::decode(&data[event_len + 2..])?;

   let [
      admin,       // `verify_signer`; `admin_is`
      config,      // `admin_is`
      event_state, // `Address::derive_address`; `EventStateData` header
   ] = accounts else {
      log!("update_event_state: accounts");
      return Err(ProgramError::NotEnoughAccountKeys);
   };
   verify_signer(admin)?;
   if unlikely(!admin_is(admin, config, program_id)) {
      log!("update_event_state: admin");
      return Err(ProgramError::IncorrectAuthority);
   }
   if unlikely(!event_state.owned_by(program_id)) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   if unlikely(event_state.data_len() != EVENT_STATE_HEADER_LEN) {
      return Err(ProgramError::InvalidAccountData);
   }

   let wire = event_id.as_wire_bytes();
   let event_state_address = *event_state.address();
   let mut body = event_state.try_borrow_mut()?;
   // SAFETY: length checked above.
   let event_state_view = unsafe { EventStateData::view_unchecked_mut(body.as_mut()) };
   let expected = Address::derive_address(
      &[EVENT_STATE_SEED, wire.as_slice()],
      Some(event_state_view.bump()),
      program_id,
   );
   if unlikely(!address_eq(&event_state_address, &expected)) {
      return Err(ProgramError::InvalidSeeds);
   }
   if unlikely(event_state_view.discriminator() != EVENT_STATE_DISCRIMINATOR) {
      return Err(ProgramError::InvalidAccountData);
   }
   let stored = EventId::own(event_state_view.event_id());
   if unlikely(!stored.eq(&event_id)) {
      return Err(ProgramError::InvalidAccountData);
   }
   event_state_view.set_sequence(sequence)?;
   event_state_view.set_game_state(&game_state)?;
   Ok(())
}
