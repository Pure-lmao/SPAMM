//! Write-once `EventResultPda` and `MarketResultPda` layouts + deterministic grade evaluation.
//!
//! `EventResultPda` seeds: `["event_result", operator, event_id_wire, &[period]]`.
//! `MarketResultPda` seeds: `["market_result", operator, event_id_wire, &player_le, &mkt_le, &[period]]`.

use pinocchio::{
   AccountView, address::address_eq, error::ProgramError, hint::unlikely,
};
use pinocchio_log::log;
use zeropod::{Layout, ZeroPod};

use crate::{
   ID,
   assert_wire_fields,
   errors::SpammError,
   helpers::{derive_event_result_pda, derive_market_result_pda},
   state::{
      MarketId,
      account_bet::BetResult,
      account_event_seq::{EVENT_SEQ_DISCRIMINATOR, EventSeqPdaHeader},
      ids::{BOXING, SOCCER, SportFamily, num_sides_for_mkt, sport_family},
   },
};

pub const EVENT_RESULT_SEED: &[u8] = b"event_result";
pub const EVENT_RESULT_DISCRIMINATOR: u8 = 14;

pub const MARKET_RESULT_SEED: &[u8] = b"market_result";
pub const MARKET_RESULT_DISCRIMINATOR: u8 = 15;

#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum EventResultStatus {
   Pending = 0,
   Final = 1,
   Cancelled = 2,
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct EventResultPdaData {
   pub discriminator: u8,
   pub bump: u8,
   pub status: u8,
   pub home_score: u16,
   pub away_score: u16,
   pub finalized_at: u64,
}

assert_wire_fields!(EventResultPdaData;
   discriminator: 1,
   bump: 1,
   status: 1,
   home_score: 2,
   away_score: 2,
   finalized_at: 8,
);

pub const EVENT_RESULT_LEN: usize = match EventResultPdaData::SIZE {
   Some(n) => n,
   None => panic!("EventResultPdaData must be fixed-size"),
};

#[repr(u8)]
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub enum MarketResultStatus {
   Resolved = 1,
   Cancelled = 2,
   Push = 3,
   HalfWin = 4,
}

#[derive(Copy, Clone, ZeroPod)]
#[repr(C)]
pub struct MarketResultPdaData {
   pub discriminator: u8,
   pub bump: u8,
   pub status: u8,
   pub winning_side: u8,
   pub finalized_at: u64,
}

assert_wire_fields!(MarketResultPdaData;
   discriminator: 1,
   bump: 1,
   status: 1,
   winning_side: 1,
   finalized_at: 8,
);

pub const MARKET_RESULT_LEN: usize = match MarketResultPdaData::SIZE {
   Some(n) => n,
   None => panic!("MarketResultPdaData must be fixed-size"),
};

impl EventResultPdaData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if unlikely(data.len() != EVENT_RESULT_LEN || data[0] != EVENT_RESULT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      let view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(view))
   }
}

impl MarketResultPdaData {
   #[inline(always)]
   pub fn decode(data: &[u8]) -> Result<Self, ProgramError> {
      if unlikely(data.len() != MARKET_RESULT_LEN || data[0] != MARKET_RESULT_DISCRIMINATOR) {
         return Err(ProgramError::InvalidAccountData);
      }
      // SAFETY: length and discriminator checked.
      let view = unsafe { Self::view_unchecked(data) };
      Ok(Self::own(view))
   }
}

pub const FIGHT_WINNER_A: u8 = 0;
pub const FIGHT_WINNER_B: u8 = 1;
pub const FIGHT_WINNER_DRAW: u8 = 2;

pub const FIGHT_METHOD_KO_TKO: u8 = 0;
pub const FIGHT_METHOD_SUB: u8 = 1;
pub const FIGHT_METHOD_DECISION: u8 = 2;
pub const FIGHT_METHOD_DQ_TECH: u8 = 3;

/// Decoded Combat outcome packed inside `EventResultPdaData.(home_score, away_score)`.
#[derive(Copy, Clone, Debug, Eq, PartialEq)]
pub struct FightOutcome {
   pub winner: u8,
   pub method: u8,
   pub round: u8,
   pub half: u8,
}

#[inline(always)]
pub fn pack_fight_outcome(winner: u8, method: u8, round: u8, half: u8) -> (u16, u16) {
   let home_score = (winner as u16) | ((method as u16) << 8);
   let away_score = (round as u16) | ((half as u16) << 8);
   (home_score, away_score)
}

#[inline(always)]
pub fn unpack_fight_outcome(
   sport: u8,
   home_score: u16,
   away_score: u16,
) -> Result<FightOutcome, ProgramError> {
   let winner = (home_score & 0xFF) as u8;
   let method = (home_score >> 8) as u8;
   let round = (away_score & 0xFF) as u8;
   let half = (away_score >> 8) as u8;
   if unlikely(winner > FIGHT_WINNER_DRAW || method > FIGHT_METHOD_DQ_TECH || round == 0 || half > 1)
   {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(
      winner == FIGHT_WINNER_DRAW
         && method != FIGHT_METHOD_DECISION
         && method != FIGHT_METHOD_DQ_TECH,
   ) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(method == FIGHT_METHOD_DECISION && half != 0) {
      return Err(ProgramError::InvalidAccountData);
   }
   if unlikely(sport == BOXING && method == FIGHT_METHOD_SUB) {
      return Err(ProgramError::InvalidAccountData);
   }
   Ok(FightOutcome {
      winner,
      method,
      round,
      half,
   })
}

/// True if `(sport, period, player, mkt)` grades deterministically from `EventResultPda`.
/// Soccer `mkt == 0` (To Qualify) and all `SportFamily::Generic` markets route to `MarketResultPda`.
#[inline(always)]
pub fn market_uses_event_result_parts(sport: u8, period: u8, player: u64, mkt: u16) -> bool {
   if player != 0 {
      return false;
   }
   match sport_family(sport, period) {
      SportFamily::ScorelineLow | SportFamily::ScorelineHigh => match mkt {
         0 => sport != SOCCER,
         1 | 4 | 5 | 6 => true,
         51..=99 => true,
         100..=299 => true,
         300..=499 => true,
         1000..=1999 => true,
         2000..=2999 => true,
         3000..=3999 => true,
         4000..=4999 => true,
         5000..=5999 => true,
         10000..=10909 => (mkt - 10000) % 100 <= 9,
         _ => false,
      },
      SportFamily::Combat => matches!(mkt, 0 | 1 | 5 | 600 | 601 | 602 | 603 | 604 | 1000..=1999),
      SportFamily::Generic => false,
   }
}

#[inline(always)]
pub fn market_uses_event_result(market_id: &MarketId) -> bool {
   market_uses_event_result_parts(
      market_id.event_id.sport,
      market_id.period,
      market_id.player,
      market_id.mkt,
   )
}

#[inline(always)]
fn eval_quarter_diff(diff_q: i32, side: u8) -> Result<BetResult, ProgramError> {
   let res = if diff_q >= 2 {
      if side == 0 { BetResult::Won } else { BetResult::Lost }
   } else if diff_q == 1 {
      if side == 0 { BetResult::HalfWon } else { BetResult::HalfLost }
   } else if diff_q == 0 {
      BetResult::Push
   } else if diff_q == -1 {
      if side == 0 { BetResult::HalfLost } else { BetResult::HalfWon }
   } else if side == 0 {
      BetResult::Lost
   } else {
      BetResult::Won
   };
   Ok(res)
}

#[inline(always)]
fn eval_half_diff(diff_h: i32, side: u8) -> Result<BetResult, ProgramError> {
   let res = if diff_h > 0 {
      if side == 0 { BetResult::Won } else { BetResult::Lost }
   } else if diff_h == 0 {
      BetResult::Push
   } else if side == 0 {
      BetResult::Lost
   } else {
      BetResult::Won
   };
   Ok(res)
}

/// Deterministic score-derived grade evaluation for `EventResultPda` markets.
pub fn evaluate_score_market(
   mkt: u16,
   side: u8,
   home_score: u16,
   away_score: u16,
) -> Result<BetResult, ProgramError> {
   let Some(num_sides) = num_sides_for_mkt(mkt) else {
      return Err(ProgramError::InvalidAccountData);
   };
   if unlikely(side >= num_sides) {
      return Err(ProgramError::InvalidAccountData);
   }

   let h = home_score as i32;
   let a = away_score as i32;

   match mkt {
      // ML 2-way: 0 = home, 1 = away; tie pushes.
      0 => {
         if h == a {
            Ok(BetResult::Push)
         } else if (h > a && side == 0) || (a > h && side == 1) {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      // 1X2 3-way: 0 = home, 1 = away, 2 = draw.
      1 => {
         let winner = if h > a { 0 } else if a > h { 1 } else { 2 };
         Ok(if side == winner { BetResult::Won } else { BetResult::Lost })
      }
      // BTTS: 0 = yes, 1 = no.
      4 => {
         let winner = if h >= 1 && a >= 1 { 0 } else { 1 };
         Ok(if side == winner { BetResult::Won } else { BetResult::Lost })
      }
      // Double Chance: 0 = not home (a >= h), 1 = not away (h >= a), 2 = not draw (h != a).
      5 => {
         let won = match side {
            0 => a >= h,
            1 => h >= a,
            2 => h != a,
            _ => return Err(ProgramError::InvalidAccountData),
         };
         Ok(if won { BetResult::Won } else { BetResult::Lost })
      }
      // FT + BTTS: 0=h-y, 1=a-y, 2=d-y, 3=h-n, 4=a-n, 5=d-n.
      6 => {
         let res_idx = if h > a { 0 } else if a > h { 1 } else { 2 };
         let btts_off = if h >= 1 && a >= 1 { 0 } else { 3 };
         let winner = res_idx + btts_off;
         Ok(if side == winner { BetResult::Won } else { BetResult::Lost })
      }
      // OU x.25: 50 + 4*L; side 0 = over, side 1 = under.
      51..=99 => {
         let line_q = (mkt - 50) as i32;
         let diff_q = 4 * (h + a) - line_q;
         eval_quarter_diff(diff_q, side)
      }
      // AH x.5: 200 + 2*L; side 0 = home, side 1 = away.
      100..=299 => {
         let line_h = (mkt as i32) - 200;
         let diff_h = 2 * (h - a) + line_h;
         eval_half_diff(diff_h, side)
      }
      // AH x.25: 400 + 4*L; side 0 = home, side 1 = away.
      300..=499 => {
         let line_q = (mkt as i32) - 400;
         let diff_q = 4 * (h - a) + line_q;
         eval_quarter_diff(diff_q, side)
      }
      // OU x.5: 1000 + 2*L.
      1000..=1999 => {
         let line_h = (mkt - 1000) as i32;
         eval_half_diff(2 * (h + a) - line_h, side)
      }
      // Home OU x.5: 2000 + 2*L.
      2000..=2999 => {
         let line_h = (mkt - 2000) as i32;
         eval_half_diff(2 * h - line_h, side)
      }
      // Away OU x.5: 3000 + 2*L.
      3000..=3999 => {
         let line_h = (mkt - 3000) as i32;
         eval_half_diff(2 * a - line_h, side)
      }
      // BTTS + OU: 0=y-o, 1=y-u, 2=n-o, 3=n-u.
      // If the BTTS part loses, the bet is Lost even when the total hits an integer push line.
      4000..=4999 => {
         let btts_yes = h >= 1 && a >= 1;
         let wants_yes = side < 2;
         if btts_yes != wants_yes {
            return Ok(BetResult::Lost);
         }
         let line_h = (mkt - 4000) as i32;
         let diff_h = 2 * (h + a) - line_h;
         let wants_over = (side & 1) == 0;
         if diff_h == 0 {
            Ok(BetResult::Push)
         } else if (diff_h > 0) == wants_over {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      // FT + OU: 0=h-o, 1=a-o, 2=d-o, 3=h-u, 4=a-u, 5=d-u.
      // If the 1X2 part loses, the bet is Lost even when the total hits an integer push line.
      5000..=5999 => {
         let actual_1x2 = if h > a { 0 } else if a > h { 1 } else { 2 };
         let wants_1x2 = side % 3;
         if actual_1x2 != wants_1x2 {
            return Ok(BetResult::Lost);
         }
         let line_h = (mkt - 5000) as i32;
         let diff_h = 2 * (h + a) - line_h;
         let wants_over = side < 3;
         if diff_h == 0 {
            Ok(BetResult::Push)
         } else if (diff_h > 0) == wants_over {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      // Correct Score: [10][home][0][away], scores 0..=9.
      10000..=10909 => {
         let n = mkt - 10000;
         let target_h = (n / 100) as i32;
         let target_a = (n % 100) as i32;
         if unlikely(target_a > 9) {
            return Err(ProgramError::InvalidAccountData);
         }
         Ok(if h == target_h && a == target_a {
            BetResult::Won
         } else {
            BetResult::Lost
         })
      }
      _ => Err(ProgramError::InvalidAccountData),
   }
}

/// Deterministic fight-derived grade evaluation for `SportFamily::Combat` markets.
pub fn evaluate_fight_market(
   mkt: u16,
   side: u8,
   outcome: FightOutcome,
) -> Result<BetResult, ProgramError> {
   let Some(num_sides) = num_sides_for_mkt(mkt) else {
      return Err(ProgramError::InvalidAccountData);
   };
   if unlikely(side >= num_sides) {
      return Err(ProgramError::InvalidAccountData);
   }

   match mkt {
      0 => {
         if outcome.winner == FIGHT_WINNER_DRAW {
            Ok(BetResult::Push)
         } else if side == outcome.winner {
            Ok(BetResult::Won)
         } else {
            Ok(BetResult::Lost)
         }
      }
      1 => Ok(if side == outcome.winner {
         BetResult::Won
      } else {
         BetResult::Lost
      }),
      5 => {
         let won = match side {
            0 => outcome.winner != FIGHT_WINNER_A,
            1 => outcome.winner != FIGHT_WINNER_B,
            2 => outcome.winner != FIGHT_WINNER_DRAW,
            _ => return Err(ProgramError::InvalidAccountData),
         };
         Ok(if won { BetResult::Won } else { BetResult::Lost })
      }
      600 => {
         let went_distance = outcome.method == FIGHT_METHOD_DECISION;
         Ok(if (side == 0) == went_distance {
            BetResult::Won
         } else {
            BetResult::Lost
         })
      }
      601 => Ok(if side == outcome.method {
         BetResult::Won
      } else {
         BetResult::Lost
      }),
      602 => {
         let win_side = if outcome.winner == FIGHT_WINNER_DRAW {
            8
         } else {
            outcome.winner * 4 + outcome.method
         };
         Ok(if side == win_side {
            BetResult::Won
         } else {
            BetResult::Lost
         })
      }
      603 => {
         let won = if outcome.method == FIGHT_METHOD_DECISION {
            side == 12
         } else {
            outcome.round >= 1 && outcome.round <= 12 && side == outcome.round - 1
         };
         Ok(if won { BetResult::Won } else { BetResult::Lost })
      }
      604 => {
         let won = if outcome.winner == FIGHT_WINNER_DRAW {
            side == 26
         } else if outcome.method == FIGHT_METHOD_DECISION {
            side == 24 + outcome.winner
         } else {
            outcome.round >= 1
               && outcome.round <= 12
               && side == outcome.winner * 12 + (outcome.round - 1)
         };
         Ok(if won { BetResult::Won } else { BetResult::Lost })
      }
      1000..=1999 => {
         let line_h = (mkt - 1000) as i32;
         let elapsed_q = if outcome.method == FIGHT_METHOD_DECISION {
            4 * (outcome.round as i32)
         } else {
            4 * ((outcome.round as i32) - 1) + if outcome.half == 0 { 1 } else { 3 }
         };
         eval_half_diff(elapsed_q - 2 * line_h, side)
      }
      _ => Err(ProgramError::InvalidAccountData),
   }
}

/// Evaluate an `EventResultPdaData` for `(market_id, side)`.
pub fn evaluate_event_result(
   event_result: &EventResultPdaData,
   market_id: &MarketId,
   side: u8,
) -> Result<BetResult, ProgramError> {
   if event_result.status == EventResultStatus::Cancelled as u8 {
      return Ok(BetResult::Cancelled);
   }
   if unlikely(event_result.status != EventResultStatus::Final as u8) {
      return Err(SpammError::ResultNotPosted.into());
   }
   match sport_family(market_id.event_id.sport, market_id.period) {
      SportFamily::ScorelineLow | SportFamily::ScorelineHigh => evaluate_score_market(
         market_id.mkt,
         side,
         event_result.home_score,
         event_result.away_score,
      ),
      SportFamily::Combat => {
         let outcome = unpack_fight_outcome(
            market_id.event_id.sport,
            event_result.home_score,
            event_result.away_score,
         )?;
         evaluate_fight_market(market_id.mkt, side, outcome)
      }
      SportFamily::Generic => Err(ProgramError::InvalidAccountData),
   }
}

/// Evaluate a `MarketResultPdaData` for `side`.
pub fn evaluate_market_result(
   market_result: &MarketResultPdaData,
   side: u8,
) -> Result<BetResult, ProgramError> {
   match market_result.status {
      x if x == MarketResultStatus::Resolved as u8 => {
         Ok(if side == market_result.winning_side {
            BetResult::Won
         } else {
            BetResult::Lost
         })
      }
      x if x == MarketResultStatus::Cancelled as u8 => Ok(BetResult::Cancelled),
      x if x == MarketResultStatus::Push as u8 => Ok(BetResult::Push),
      x if x == MarketResultStatus::HalfWin as u8 => {
         Ok(if side == market_result.winning_side {
            BetResult::HalfWon
         } else {
            BetResult::HalfLost
         })
      }
      _ => Err(SpammError::ResultNotPosted.into()),
   }
}

/// Verify `result_pda` seeds/owner/layout against `market_id` and compute the deterministic `BetResult`.
pub fn evaluate_result_account(
   result_pda: &AccountView,
   market_id: &MarketId,
   side: u8,
) -> Result<BetResult, ProgramError> {
   if unlikely(!result_pda.owned_by(&ID) || result_pda.is_data_empty()) {
      log!("evaluate_result_account: result pda not posted");
      return Err(SpammError::ResultNotPosted.into());
   }

   let raw = result_pda.try_borrow()?;
   let data = raw.as_ref();
   let event_id_wire = market_id.event_id.as_wire_bytes();

   if market_uses_event_result(market_id) {
      let er = EventResultPdaData::decode(data)?;
      let expected = derive_event_result_pda(
         &market_id.operator,
         &event_id_wire,
         market_id.period,
         er.bump,
      );
      if unlikely(!address_eq(result_pda.address(), &expected)) {
         log!("evaluate_result_account: event result pda seeds mismatch");
         return Err(ProgramError::InvalidSeeds);
      }
      evaluate_event_result(&er, market_id, side)
   } else {
      let mr = MarketResultPdaData::decode(data)?;
      let expected = derive_market_result_pda(
         &market_id.operator,
         &event_id_wire,
         market_id.player,
         market_id.mkt,
         market_id.period,
         mr.bump,
      );
      if unlikely(!address_eq(result_pda.address(), &expected)) {
         log!("evaluate_result_account: market result pda seeds mismatch");
         return Err(ProgramError::InvalidSeeds);
      }
      evaluate_market_result(&mr, side)
   }
}

/// Validate `result_pda` is a valid `EventResultPda`, `MarketResultPda`, or `EventSeqPda` and
/// return its `finalized_at` / `updated_at`.
pub fn read_result_pda_finalized_at(result_pda: &AccountView) -> Result<u64, ProgramError> {
   if unlikely(!result_pda.owned_by(&ID) || result_pda.is_data_empty()) {
      return Err(ProgramError::InvalidAccountOwner);
   }
   let raw = result_pda.try_borrow()?;
   let data = raw.as_ref();
   match data[0] {
      EVENT_RESULT_DISCRIMINATOR => Ok(EventResultPdaData::decode(data)?.finalized_at),
      MARKET_RESULT_DISCRIMINATOR => Ok(MarketResultPdaData::decode(data)?.finalized_at),
      EVENT_SEQ_DISCRIMINATOR => {
         Ok(EventSeqPdaHeader::decode(data)?.updated_at)
      }
      _ => Err(ProgramError::InvalidAccountData),
   }
}
