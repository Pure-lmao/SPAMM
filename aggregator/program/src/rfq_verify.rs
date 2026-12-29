//! brine-ed25519 verification for RFQ quote signatures.

use pinocchio::{address::address_eq, error::ProgramError, hint::unlikely, Address};
use pinocchio_log::log;

use brine_ed25519::verify_strict;

use crate::errors::SpammError;

/// Verify an ed25519 signature over `message` using the MM config `rfq_signer` pubkey.
#[inline(always)]
pub fn verify_rfq_ed25519_signature(
   rfq_signer: &Address,
   signature: &[u8; 64],
   message: &[u8],
) -> Result<(), ProgramError> {
   verify_rfq_ed25519_signature_parts(rfq_signer, signature, &[message])
}

/// Verify over concatenated `parts` without copying them into one buffer.
#[inline(never)]
pub fn verify_rfq_ed25519_signature_parts(
   rfq_signer: &Address,
   signature: &[u8; 64],
   parts: &[&[u8]],
) -> Result<(), ProgramError> {
   if unlikely(address_eq(rfq_signer, &Address::default())) {
      log!("verify_rfq_ed25519_signature: zero rfq_signer");
      return Err(SpammError::InvalidRfqSignature.into());
   }
   if unlikely(parts.is_empty() || parts.iter().all(|p| p.is_empty())) {
      log!("verify_rfq_ed25519_signature: empty message");
      return Err(ProgramError::InvalidInstructionData);
   }
   verify_strict(rfq_signer, signature, parts).map_err(|_| {
      log!("verify_rfq_ed25519_signature: signature invalid");
      SpammError::InvalidRfqSignature.into()
   })
}
