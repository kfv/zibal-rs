// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! The payment platform on `api.zibal.ir`: wallets, refunds and reversals
//! of gateway payments, settlement and transaction reports, and
//! sub-merchants (ذی‌نفع).

use serde::Deserialize;

use crate::de::{list, opt_code, opt_flag, opt_int, opt_text};
use crate::gateway::{Merchant, PaidShare, PaymentStatus};

/// A wallet in Zibal.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Wallet {
    /// `id`, as the panel also shows it.
    #[serde(deserialize_with = "opt_int")]
    pub id: Option<u64>,
    /// `name`.
    #[serde(deserialize_with = "opt_text")]
    pub name: Option<String>,
    /// `balance`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub balance: Option<i64>,
    /// `withdrawableBalance`: what an instant settlement can take, in
    /// rial.
    #[serde(deserialize_with = "opt_int")]
    pub withdrawable_balance: Option<i64>,
}

/// A refund or reversal of a gateway payment, as
/// [`Client::refund`](crate::Client::refund) sends it.  Zibal needs
/// corporate banking enabled for refunds: the money comes from the linked
/// account.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct RefundRequest {
    /// `trackId`: the successful payment.
    pub track_id: u64,
    /// `accountId`: the linked corporate banking account to pay from.
    pub account_id: String,
    /// `tryReverse`: reverse the payment through Shaparak if possible,
    /// and refund it otherwise.  A reversal returns the whole amount, is
    /// usually possible for about an hour after payment, and only some
    /// PSPs support it; nothing then moves through the merchant's
    /// account.  A partial [`amount`](Self::amount) is always refunded.
    pub try_reverse: bool,
    /// `amount`, in rial; the whole payment if `None`.
    pub amount: Option<u64>,
    /// `cardNumber`: refund to this card instead of the one that paid.
    pub card_number: Option<String>,
    /// `description`.
    pub description: Option<String>,
}

impl RefundRequest {
    /// Refunds all of payment `track_id` from account `account_id`.
    pub fn new(track_id: u64, account_id: impl Into<String>) -> Self {
        RefundRequest {
            track_id,
            account_id: account_id.into(),
            try_reverse: false,
            amount: None,
            card_number: None,
            description: None,
        }
    }
}

/// The answer to a refund request.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct RefundOutcome {
    /// `reversed`: the payment was reversed rather than refunded.
    #[serde(deserialize_with = "opt_flag")]
    pub reversed: Option<bool>,
    /// `remaining`: what can still be refunded, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub remaining: Option<u64>,
    /// `split`: the refund's parts.
    #[serde(rename = "split", deserialize_with = "list")]
    pub parts: Vec<RefundPart>,
}

/// One part of a refund.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct RefundPart {
    /// `refundId`.
    #[serde(deserialize_with = "opt_text")]
    pub refund_id: Option<String>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `wageAmount`: the fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub wage_amount: Option<u64>,
    /// `predictedTime`: when the money is expected to arrive.
    #[serde(deserialize_with = "opt_text")]
    pub predicted_time: Option<String>,
}

int_enum! {
    /// A refund's state (`status`), per the platform guide's table.  The
    /// guide's own sample pairs 2 with `statusEn` `PAID`, where the
    /// table says `DONE`.
    RefundStatus {
        /// `0`: awaiting processing (`PENDING`).
        Pending = 0,
        /// `1`: processed, awaiting payment (`ALLOCATED`).
        Allocated = 1,
        /// `2`: done (`DONE`).
        Done = 2,
        /// `3`: failed (`FAILED`).
        Failed = 3,
    }
}

int_enum! {
    /// How a refund is paid (`type`).
    RefundKind {
        /// `1`: instant; retired.
        Instant = 1,
        /// `3`: through the PSP; retired.
        Psp = 3,
        /// `4`: from the corporate banking account.
        CorporateBanking = 4,
    }
}

/// A refund, as the inquiry and the report give it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Refund {
    /// `refundId`.
    #[serde(deserialize_with = "opt_text")]
    pub refund_id: Option<String>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `wage`: the fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub wage: Option<u64>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<RefundStatus>,
    /// `statusEn`.
    #[serde(deserialize_with = "opt_text")]
    pub status_en: Option<String>,
    /// `statusFa`.
    #[serde(deserialize_with = "opt_text")]
    pub status_fa: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `createdAt`.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `checkoutRequestId`.
    #[serde(deserialize_with = "opt_text")]
    pub checkout_request_id: Option<String>,
    /// `transactionDetail`: the payment refunded.
    #[serde(rename = "transactionDetail")]
    pub transaction: Option<Transaction>,
    /// `checkoutDetail`: the payout to the customer.
    #[serde(rename = "checkoutDetail")]
    pub settlement: Option<Settlement>,
}

/// A reversal, as the refund inquiry gives it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Reversal {
    /// `reversed`.
    #[serde(deserialize_with = "opt_flag")]
    pub reversed: Option<bool>,
    /// `reversedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub reversed_at: Option<String>,
    /// `reversedAtJalali`.
    #[serde(deserialize_with = "opt_text")]
    pub reversed_at_jalali: Option<String>,
}

/// The answer to a refund inquiry.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum RefundInquiry {
    /// The payment's refunds, or the one asked for.
    Refunds(Vec<Refund>),
    /// The payment was reversed.
    Reversed(Reversal),
}

/// Refunds to report on, as [`Client::refunds`](crate::Client::refunds)
/// asks for them.  Every field narrows the report.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct RefundFilter {
    /// `status`: any of these.
    pub statuses: Vec<RefundStatus>,
    /// `type`.
    pub kind: Option<RefundKind>,
    /// `fromDate`: ISO 8601.
    pub from_date: Option<String>,
    /// `toDate`: ISO 8601.
    pub to_date: Option<String>,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

/// A sub-merchant: an account payments can be split to and settled with.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SubMerchant {
    /// `id`.
    #[serde(deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `bankAccount`: the IBAN.
    #[serde(deserialize_with = "opt_text")]
    pub bank_account: Option<String>,
    /// `name`.
    #[serde(deserialize_with = "opt_text")]
    pub name: Option<String>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<SubMerchantStatus>,
}

int_enum! {
    /// A sub-merchant's state (`status`).
    SubMerchantStatus {
        /// `-1`: deleted.
        Deleted = -1,
        /// `0`: awaiting Zibal's review.
        Pending = 0,
        /// `1`: approved.
        Approved = 1,
        /// `2`: refused.
        Refused = 2,
    }
}

/// A sub-merchant, by id or by IBAN, to filter on.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SubMerchantRef {
    /// `id`.
    Id(String),
    /// `bankAccount`.
    Iban(String),
}

/// A new sub-merchant, as
/// [`Client::create_sub_merchant`](crate::Client::create_sub_merchant)
/// sends it.  Zibal reviews it, within eight hours outside working hours;
/// it stays inactive unless the IBAN is in its name.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct NewSubMerchant {
    /// `bankAccount`: the IBAN.
    pub bank_account: String,
    /// `name`: the account holder's name.
    pub name: String,
    /// `callbackUrl`: an `https` URL Zibal POSTs the sub-merchant's state
    /// changes to, perhaps more than once each.
    pub callback_url: Option<String>,
}

impl NewSubMerchant {
    /// `name`'s account `bank_account`.
    pub fn new(
        bank_account: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        NewSubMerchant {
            bank_account: bank_account.into(),
            name: name.into(),
            callback_url: None,
        }
    }
}

/// Changes to an inactive sub-merchant, as
/// [`Client::edit_sub_merchant`](crate::Client::edit_sub_merchant) sends
/// them.  At least one of the IBAN and the name must be given.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct SubMerchantEdit {
    /// `id`.
    pub id: String,
    /// `bankAccount`: the new IBAN.
    pub bank_account: Option<String>,
    /// `name`: the new name.
    pub name: Option<String>,
    /// `callbackUrl`: a new `https` URL for state changes.
    pub callback_url: Option<String>,
}

impl SubMerchantEdit {
    /// No changes yet to sub-merchant `id`.
    pub fn new(id: impl Into<String>) -> Self {
        SubMerchantEdit {
            id: id.into(),
            bank_account: None,
            name: None,
            callback_url: None,
        }
    }
}

int_enum! {
    /// A settlement's state (`status`).
    SettlementStatus {
        /// `0`: paid out.
        Settled = 0,
        /// `1`: came back to the account.
        Returned = 1,
        /// `2`: put back in the wallet.
        BackToWallet = 2,
    }
}

/// A settlement: money paid out to a bank account.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Settlement {
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<SettlementStatus>,
    /// `type`: 3 for a settlement to a bank account.
    #[serde(rename = "type", deserialize_with = "opt_int")]
    pub kind: Option<i64>,
    /// `refNumber`: the bank's reference.
    #[serde(deserialize_with = "opt_text")]
    pub ref_number: Option<String>,
    /// `settlementDate`.
    #[serde(deserialize_with = "opt_text")]
    pub settlement_date: Option<String>,
    /// `persianSettlementDate`.
    #[serde(deserialize_with = "opt_text")]
    pub persian_settlement_date: Option<String>,
    /// `subMerchant`: the payee; only its IBAN unless verbose.
    pub sub_merchant: Option<SubMerchant>,
    /// `details`: what was settled; only when verbose.
    #[serde(deserialize_with = "list")]
    pub details: Vec<SettlementDetail>,
}

/// One item of a settlement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SettlementDetail {
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `type`: 1 for a split gateway payment, 2 for a wallet settlement.
    #[serde(rename = "type", deserialize_with = "opt_int")]
    pub kind: Option<i64>,
    /// `createdAt`.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `transactionId`: the gateway payment's `trackId`.
    #[serde(deserialize_with = "opt_text")]
    pub transaction_id: Option<String>,
    /// `transactionOrderId`: the payment's `orderId`.
    #[serde(deserialize_with = "opt_text")]
    pub transaction_order_id: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `checkoutRequestId`.
    #[serde(deserialize_with = "opt_text")]
    pub checkout_request_id: Option<String>,
    /// `uniqueCode`.
    #[serde(deserialize_with = "opt_text")]
    pub unique_code: Option<String>,
    /// `subMerchant`.
    pub sub_merchant: Option<SubMerchant>,
}

/// Settlements to report on, as
/// [`Client::settlements`](crate::Client::settlements) asks for them.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
#[non_exhaustive]
pub struct SettlementFilter {
    /// `fromDate`: ISO 8601, or a Unix time in milliseconds.
    pub from_date: Option<String>,
    /// `toDate`: as `from_date`.
    pub to_date: Option<String>,
    /// `subMerchants`: only settlements to these.
    pub sub_merchants: Vec<SubMerchantRef>,
    /// `transactionTrackId`: only the settlement of this payment.
    pub transaction_track_id: Option<u64>,
    /// `verbose`: include each settlement's details.
    pub verbose: bool,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

/// A settlement waiting to go to the bank.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct QueuedSettlement {
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `wage`: the fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub wage: Option<u64>,
    /// `predictedCheckoutDate`, `YYYY/MM/DD`.
    #[serde(deserialize_with = "opt_text")]
    pub predicted_checkout_date: Option<String>,
    /// `persianPredictedCheckoutDate`.
    #[serde(deserialize_with = "opt_text")]
    pub persian_predicted_checkout_date: Option<String>,
    /// `subMerchant`: the payee; only its IBAN unless verbose.
    pub sub_merchant: Option<SubMerchant>,
    /// `details`: only when verbose.
    #[serde(deserialize_with = "list")]
    pub details: Vec<QueuedItem>,
}

/// One item of a queued settlement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct QueuedItem {
    /// `id`: the settlement's id.
    #[serde(deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `type`: 1 for a split gateway payment, 2 for a wallet settlement.
    #[serde(rename = "type", deserialize_with = "opt_int")]
    pub kind: Option<i64>,
    /// `createdAt`, in the Persian calendar.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `transactionId`: the gateway payment's `trackId`.
    #[serde(deserialize_with = "opt_text")]
    pub transaction_id: Option<String>,
    /// `transactionOrderId`.
    #[serde(deserialize_with = "opt_text")]
    pub transaction_order_id: Option<String>,
}

/// Which settlement an inquiry is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettlementQuery {
    /// `checkoutRequestId`.
    RequestId(String),
    /// `uniqueCode`.
    UniqueCode(String),
}

/// A settlement as the inquiry gives it.  The fields depend on its
/// state; [`kind`](Self::kind) is `checkout` once paid, `checkoutQueue`
/// while queued and `canceledCheckout` if cancelled, per the guide's
/// samples.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SettlementInquiry {
    /// `type`.
    #[serde(rename = "type", deserialize_with = "opt_text")]
    pub kind: Option<String>,
    /// `status`: the state in Persian.
    #[serde(deserialize_with = "opt_text")]
    pub status: Option<String>,
    /// `checkoutStatus`.
    #[serde(deserialize_with = "opt_code")]
    pub checkout_status: Option<SettlementStatus>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `bankAccount`.
    #[serde(deserialize_with = "opt_text")]
    pub bank_account: Option<String>,
    /// `subMerchantName`.
    #[serde(deserialize_with = "opt_text")]
    pub sub_merchant_name: Option<String>,
    /// `refCode`.
    #[serde(deserialize_with = "opt_text")]
    pub ref_code: Option<String>,
    /// `trackId`.
    #[serde(deserialize_with = "opt_text")]
    pub track_id: Option<String>,
    /// `checkoutWage`: the fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub checkout_wage: Option<u64>,
    /// `checkoutWageMode`.
    #[serde(deserialize_with = "opt_int")]
    pub checkout_wage_mode: Option<i64>,
    /// `settlementDate`.
    #[serde(deserialize_with = "opt_text")]
    pub settlement_date: Option<String>,
    /// `settlementDateJalali`.
    #[serde(deserialize_with = "opt_text")]
    pub settlement_date_jalali: Option<String>,
    /// `checkoutAt`: when a queued settlement goes out.
    #[serde(deserialize_with = "opt_text")]
    pub checkout_at: Option<String>,
    /// `checkoutAtJalali`.
    #[serde(deserialize_with = "opt_text")]
    pub checkout_at_jalali: Option<String>,
    /// `canceledAtJalali`.
    #[serde(deserialize_with = "opt_text")]
    pub canceled_at_jalali: Option<String>,
    /// `details`.
    #[serde(deserialize_with = "list")]
    pub details: Vec<SettlementInquiryDetail>,
}

/// One item of a settlement inquiry's answer.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct SettlementInquiryDetail {
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `checkoutWage`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub checkout_wage: Option<u64>,
    /// `checkoutWageMode`.
    #[serde(deserialize_with = "opt_int")]
    pub checkout_wage_mode: Option<i64>,
    /// `checkoutRequestId`.
    #[serde(deserialize_with = "opt_text")]
    pub checkout_request_id: Option<String>,
}

/// A gateway payment, as the reports give it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Transaction {
    /// `trackId`.
    #[serde(deserialize_with = "opt_int")]
    pub track_id: Option<u64>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `orderId`.
    #[serde(deserialize_with = "opt_text")]
    pub order_id: Option<String>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<PaymentStatus>,
    /// `paidAt`.
    #[serde(deserialize_with = "opt_text")]
    pub paid_at: Option<String>,
    /// `refNumber`.
    #[serde(deserialize_with = "opt_text")]
    pub ref_number: Option<String>,
    /// `description`; only when verbose.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `mobile`; only when verbose.
    #[serde(deserialize_with = "opt_text")]
    pub mobile: Option<String>,
    /// `cardNumber`, masked; only when verbose.
    #[serde(deserialize_with = "opt_text")]
    pub card_number: Option<String>,
    /// `psp`.
    #[serde(deserialize_with = "opt_text")]
    pub psp: Option<String>,
    /// `multiplexingInfos`; only when verbose.
    #[serde(rename = "multiplexingInfos", deserialize_with = "list")]
    pub shares: Vec<PaidShare>,
}

/// A gateway's payments to report on, as
/// [`Client::transactions`](crate::Client::transactions) asks for them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransactionFilter {
    /// `merchantId`: the gateway.
    pub merchant: Merchant,
    /// `fromDate`: ISO 8601, or a Unix time in milliseconds.
    pub from_date: Option<String>,
    /// `toDate`: as `from_date`.
    pub to_date: Option<String>,
    /// `verbose`: include the card, mobile, description and split.
    pub verbose: bool,
    /// `trackId`.
    pub track_id: Option<u64>,
    /// `status`: [`PaymentStatus::Verified`] or
    /// [`PaymentStatus::Unverified`].
    pub status: Option<PaymentStatus>,
    /// `orderId`.
    pub order_id: Option<String>,
    /// `mobile`.
    pub mobile: Option<String>,
    /// `amount`, in rial.
    pub amount: Option<u64>,
    /// `cardNumber`, masked as Zibal shows it.
    pub card_number: Option<String>,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

impl TransactionFilter {
    /// Every payment to `merchant`'s gateway.
    pub fn new(merchant: Merchant) -> Self {
        TransactionFilter {
            merchant,
            from_date: None,
            to_date: None,
            verbose: false,
            track_id: None,
            status: None,
            order_id: None,
            mobile: None,
            amount: None,
            card_number: None,
            page: None,
            size: None,
        }
    }
}
