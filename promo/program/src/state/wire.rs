use zeropod::ZeroPod;

/// Return payload for `sol_set_return_data` (aggregator `parse_quote_data` expects 12 bytes LE).
#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct GetQuoteReturnWire {
   pub max_amount: u64,
   pub odds_scaled: u32,
}

const _: () = assert!(match GetQuoteReturnWire::SIZE {
   Some(n) => n,
   None => panic!("GetQuoteReturnWire must be fixed-size"),
} == 12);
