//! Extra copies of the example MM binary, each loaded under a distinct program id.

use solana_instruction::AccountMeta;
use solana_pubkey::Pubkey;

use spamm_aggregator::state::{EventId, MarketId};

use super::fixtures::*;

/// Solana transaction account cap. Mollusk does not enforce this.
pub const MAX_TX_ACCOUNTS: usize = 64;

/// Extra slots `1..=12` plus the default program (`0`) = 13 executables (proxy N=12).
pub const EXTRA_MM_SLOTS: u8 = 12;

/// Adversarial MM program id (lying quotes / short transfers).
pub fn adversarial_mm_program_id() -> Pubkey {
   Pubkey::new_from_array([0xAD; 32])
}

pub fn adversarial_mm_admin() -> Pubkey {
   Pubkey::new_from_array([0xAE; 32])
}

pub fn mm_alt_program_id(slot: u8) -> Pubkey {
   assert!((1..=EXTRA_MM_SLOTS).contains(&slot));
   Pubkey::new_from_array([0xB0 + slot; 32])
}

pub fn mm_alt_admin(slot: u8) -> Pubkey {
   assert!((1..=EXTRA_MM_SLOTS).contains(&slot));
   Pubkey::new_from_array([0xC0 + slot; 32])
}

/// Second user for interleaved lifecycle tests.
pub fn user_b() -> Pubkey {
   Pubkey::new_from_array([0xA6; 32])
}

pub fn user_b_collateral_ata() -> Pubkey {
   spl_associated_token_account_interface::address::get_associated_token_address_with_program_id(
      &user_b(),
      &mint_pubkey(),
      &mollusk_svm_programs_token::token::ID,
   )
}

#[derive(Clone, Copy)]
pub struct MmKeys {
   pub slot: u8,
   pub program_id: Pubkey,
   pub admin: Pubkey,
   pub config: Pubkey,
}

impl MmKeys {
   pub fn default_mm() -> Self {
      Self {
         slot: 0,
         program_id: mm_program_id(),
         admin: mm_admin(),
         config: mm_config_pda(),
      }
   }

   pub fn extra(slot: u8) -> Self {
      let program_id = mm_alt_program_id(slot);
      Self {
         slot,
         program_id,
         admin: mm_alt_admin(slot),
         config: Pubkey::find_program_address(&[b"config"], &program_id).0,
      }
   }

   pub fn adversarial() -> Self {
      let program_id = adversarial_mm_program_id();
      Self {
         slot: 99,
         program_id,
         admin: adversarial_mm_admin(),
         config: Pubkey::find_program_address(&[b"config"], &program_id).0,
      }
   }

   pub fn encumbrance(&self) -> Pubkey {
      Pubkey::find_program_address(
         &[b"encumbrance", self.program_id.as_ref(), mint_pubkey().as_ref()],
         &agg_program_id(),
      ).0
   }

   pub fn liability_ata(&self) -> Pubkey {
      spl_associated_token_account_interface::address::get_associated_token_address_with_program_id(
         &self.encumbrance(),
         &mint_pubkey(),
         &mollusk_svm_programs_token::token::ID,
      )
   }

   pub fn collateral_ata(&self) -> Pubkey {
      spl_associated_token_account_interface::address::get_associated_token_address_with_program_id(
         &self.config,
         &mint_pubkey(),
         &mollusk_svm_programs_token::token::ID,
      )
   }

   pub fn event_state(&self, eid: &EventId) -> Pubkey {
      let e = eid.as_wire_bytes();
      Pubkey::find_program_address(&[b"event_state", e.as_slice()], &self.program_id).0
   }

   pub fn market_data(&self, mid: &MarketId) -> Pubkey {
      let w = market_id_wire_bytes(mid);
      let (body, operator, mint) = spamm_aggregator::state::market_id_pda_seed_parts(&w);
      Pubkey::find_program_address(&[b"market_data", body, operator, mint], &self.program_id).0
   }

   pub fn netting_for_period(&self, eid: &EventId, period: u8) -> Pubkey {
      netting_pda_for_scope(
         &self.program_id,
         eid,
         period,
         &market_operator(),
         &mint_pubkey(),
      )
   }

   pub fn netting(&self, eid: &EventId) -> Pubkey {
      self.netting_for_period(eid, 1)
   }

   pub fn active_book_rows(&self) -> Pubkey {
      active_book_rows_pda_for(&self.program_id, &mint_pubkey())
   }

   pub fn active_book_legs(&self) -> Pubkey {
      active_book_legs_pda_for(&self.program_id, &mint_pubkey())
   }

   pub fn proof_session(&self) -> Pubkey {
      proof_session_pda_for(&self.program_id, &mint_pubkey())
   }

   pub fn delta_stage(&self) -> Pubkey {
      delta_stage_pda_for(&self.program_id, &mint_pubkey())
   }

   pub fn fill_bet_group(&self, market: &MarketId, mm_netting: Pubkey) -> Vec<AccountMeta> {
      vec![
         AccountMeta::new_readonly(self.program_id, false),
         AccountMeta::new(self.config, false),
         AccountMeta::new(self.event_state(&market.event_id), false),
         AccountMeta::new(self.market_data(market), false),
         AccountMeta::new(self.encumbrance(), false),
         AccountMeta::new(self.liability_ata(), false),
         AccountMeta::new(self.collateral_ata(), false),
         AccountMeta::new(mm_netting, false),
         AccountMeta::new_readonly(self.mm_info(), false),
      ]
   }

   pub fn fill_parlay_group(&self) -> Vec<AccountMeta> {
      self.fill_parlay_group_with_netting(solana_sdk_ids::system_program::ID)
   }

   pub fn fill_parlay_group_with_netting(&self, mm_netting: Pubkey) -> Vec<AccountMeta> {
      let sys = solana_sdk_ids::system_program::ID;
      let netting_meta = if mm_netting == sys {
         AccountMeta::new_readonly(sys, false)
      } else {
         AccountMeta::new(mm_netting, false)
      };
      vec![
         AccountMeta::new_readonly(self.program_id, false),
         AccountMeta::new(self.config, false),
         AccountMeta::new(self.encumbrance(), false),
         AccountMeta::new(self.liability_ata(), false),
         AccountMeta::new(self.collateral_ata(), false),
         AccountMeta::new_readonly(self.mm_info(), false),
         netting_meta,
      ]
   }

   pub fn mm_info(&self) -> Pubkey {
      mm_info_pda_for(&self.program_id)
   }

   pub fn fill_rfq_bet_group(&self, market: &MarketId, mm_netting: Pubkey) -> Vec<AccountMeta> {
      vec![
         AccountMeta::new_readonly(self.program_id, false),
         AccountMeta::new(self.config, false),
         AccountMeta::new(self.event_state(&market.event_id), false),
         AccountMeta::new(self.market_data(market), false),
         AccountMeta::new(self.encumbrance(), false),
         AccountMeta::new(self.liability_ata(), false),
         AccountMeta::new(self.collateral_ata(), false),
         AccountMeta::new(mm_netting, false),
         AccountMeta::new(self.mm_info(), false),
      ]
   }

   pub fn quote_proxy_group(&self, market: &MarketId) -> Vec<AccountMeta> {
      vec![
         AccountMeta::new_readonly(self.program_id, false),
         AccountMeta::new_readonly(self.config, false),
         AccountMeta::new_readonly(self.event_state(&market.event_id), false),
         AccountMeta::new_readonly(self.market_data(market), false),
      ]
   }

   pub fn parlay_proxy_prefix(&self) -> Vec<AccountMeta> {
      vec![
         AccountMeta::new_readonly(self.program_id, false),
         AccountMeta::new_readonly(self.config, false),
      ]
   }
}
