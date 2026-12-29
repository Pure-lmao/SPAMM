use spamm_aggregator::{
   state::{
      mm_quote::QUOTE_DATA_LEN, CASHOUT_QUOTE_RETURN_LEN, PARLAY_QUOTE_RETURN_HEADER_LEN,
   },
   QuoteResult,
};

#[cfg(target_os = "solana")]
use pinocchio::syscalls::sol_set_return_data;

#[inline(always)]
pub fn set_single_zero() -> QuoteResult {
   set_return(&[0u8; QUOTE_DATA_LEN]);
   Ok(())
}

#[inline(always)]
pub fn set_parlay_zero() -> QuoteResult {
   set_return(&[0u8; PARLAY_QUOTE_RETURN_HEADER_LEN]);
   Ok(())
}

#[inline(always)]
pub fn set_cashout_zero() -> QuoteResult {
   set_return(&[0u8; CASHOUT_QUOTE_RETURN_LEN]);
   Ok(())
}

#[inline(always)]
fn set_return(out: &[u8]) {
   #[cfg(target_os = "solana")]
   unsafe {
      sol_set_return_data(out.as_ptr(), out.len() as u64);
   }
   #[cfg(not(target_os = "solana"))]
   {
      let _ = out;
   }
}
