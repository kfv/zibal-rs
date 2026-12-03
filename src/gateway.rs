// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! The payment gateway on `gateway.zibal.ir`: card payments (IPG), their
//! lazy variant, PolPay account payments, and PolPay refunds.

use std::fmt;

use serde::Deserialize;

use crate::de::{list, opt_code, opt_int, opt_masked, opt_text};
use crate::error::Error;

/// A gateway's `merchant` key, from the gateway's page in Zibal's panel.
/// It authenticates the payment request, verify and inquiry.
///
/// Anyone with the key can start payments to the gateway and read their
/// outcome, so it is never printed.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Merchant(String);

impl Merchant {
    /// The key, which must not be empty.
    pub fn new(key: impl Into<String>) -> Result<Self, Error> {
        let key = key.into();
        if key.trim().is_empty() {
            return Err(Error::InvalidArgument("merchant key is empty"));
        }
        Ok(Merchant(key))
    }

    /// Zibal's test merchant, `zibal`, which accepts every call without a
    /// gateway of one's own.
    pub fn sandbox() -> Self {
        Merchant("zibal".to_owned())
    }

    /// The key.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for Merchant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Merchant(..)")
    }
}

/// A payment request, as [`Client::payment_request`] and
/// [`Client::lazy_payment_request`] send it.
///
/// Make one with [`PaymentRequest::new`] or [`PaymentRequest::polpay`],
/// then set what else applies.
///
/// [`Client::payment_request`]: crate::Client::payment_request
/// [`Client::lazy_payment_request`]: crate::Client::lazy_payment_request
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PaymentRequest {
    /// `amount`, in rial.
    pub amount: u64,
    /// `callbackUrl`: where Zibal sends the customer afterwards.  Its
    /// domain must belong to the gateway's registered website, and it is
    /// at most 5,000 characters.
    pub callback_url: String,
    /// `description`, shown in reports.
    pub description: Option<String>,
    /// `orderId`: the merchant's id for the order, shown in reports and
    /// echoed in the callback.
    pub order_id: Option<String>,
    /// `mobile`: the customer's mobile number.  The payment page then
    /// offers the cards saved under it.  Required for PolPay.
    pub mobile: Option<String>,
    /// `allowedCards`: the 16-digit cards the customer may pay with; any
    /// card if empty.
    pub allowed_cards: Vec<String>,
    /// `nationalCode`: refuse the payment unless the card belongs to this
    /// ten-digit national code.
    pub national_code: Option<String>,
    /// `checkMobileWithCard`: refuse the payment unless the card belongs
    /// to [`mobile`](Self::mobile).
    pub check_mobile_with_card: bool,
    /// `feeMode`: where Zibal's fee comes from.  Zibal's default if
    /// `None`.
    pub fee: Option<Fee>,
    /// `multiplexingInfos` and `percentMode`: how the amount is split
    /// between accounts.
    pub multiplexing: Option<Multiplexing>,
    /// `apsp`: pay through PolPay, from the customer's bank account,
    /// instead of by card.
    pub polpay: bool,
}

impl PaymentRequest {
    /// A card payment of `amount` rial, returning to `callback_url`.
    pub fn new(amount: u64, callback_url: impl Into<String>) -> Self {
        PaymentRequest {
            amount,
            callback_url: callback_url.into(),
            description: None,
            order_id: None,
            mobile: None,
            allowed_cards: Vec::new(),
            national_code: None,
            check_mobile_with_card: false,
            fee: None,
            multiplexing: None,
            polpay: false,
        }
    }

    /// A PolPay payment of `amount` rial from the account of the customer
    /// with mobile number `mobile`, returning to `callback_url`.  PolPay
    /// must be enabled for the gateway.
    pub fn polpay(
        amount: u64,
        callback_url: impl Into<String>,
        mobile: impl Into<String>,
    ) -> Self {
        let mut req = PaymentRequest::new(amount, callback_url);
        req.mobile = Some(mobile.into());
        req.polpay = true;
        req
    }
}

/// Where Zibal takes its fee from (`feeMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Fee {
    /// `0`: from the payment itself.  With a split, from the share marked
    /// [`pays_fee`](Share::pays_fee), or else from the main account's.
    FromPayment,
    /// `1`: from the wallet linked to the gateway.  The only mode PolPay
    /// allows.
    FromWallet,
}

impl Fee {
    pub(crate) fn code(self) -> u8 {
        match self {
            Fee::FromPayment => 0,
            Fee::FromWallet => 1,
        }
    }
}

/// Splitting a payment between accounts (`multiplexingInfos`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Multiplexing {
    /// `percentMode`: whether the shares are amounts or percentages.
    pub split: Split,
    /// One share per account.
    pub shares: Vec<Share>,
}

impl Multiplexing {
    /// A split of this kind into these shares.
    pub fn new(split: Split, shares: Vec<Share>) -> Self {
        Multiplexing { split, shares }
    }
}

/// How shares are given (`percentMode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Split {
    /// `0`: each share in rial.  They must add up to the payment's
    /// amount.
    Amount,
    /// `1`: each share in percent.
    Percentage,
}

/// One account's share (a `multiplexingInfos` entry).
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Share {
    /// Whose share it is.
    pub payee: Payee,
    /// `amount`: rial or percent, as [`Multiplexing::split`] says.
    pub value: u64,
    /// `wagePayer`: take Zibal's fee from this share.  Only with
    /// [`Fee::FromPayment`].
    pub pays_fee: bool,
}

impl Share {
    /// `value` to `payee`.
    pub fn new(payee: Payee, value: u64) -> Self {
        Share {
            payee,
            value,
            pays_fee: false,
        }
    }
}

/// The account a share goes to.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Payee {
    /// `bankAccount`: an IBAN (Sheba) in full, with its `IR`.
    Iban(String),
    /// `subMerchantId`: a sub-merchant defined in Zibal.
    SubMerchant(String),
    /// `subMerchantId: self`: the merchant's own main account.
    Main,
}

int_enum! {
    /// A payment's state (`status`), per the gateway guide's status table.
    /// PolPay uses -2 to 3 the same way, and 11 for an error at PolPay.
    PaymentStatus {
        /// `-1`: awaiting payment.
        Pending = -1,
        /// `-2`: internal error.
        InternalError = -2,
        /// `1`: paid and verified.
        Verified = 1,
        /// `2`: paid, not verified yet.
        Unverified = 2,
        /// `3`: cancelled by the customer.
        Cancelled = 3,
        /// `4`: invalid card number.
        InvalidCard = 4,
        /// `5`: insufficient funds.
        InsufficientFunds = 5,
        /// `6`: wrong PIN.
        WrongPin = 6,
        /// `7`: too many requests.
        TooManyRequests = 7,
        /// `8`: over the daily number of internet payments.
        DailyCountExceeded = 8,
        /// `9`: over the daily amount of internet payments.
        DailyAmountExceeded = 9,
        /// `10`: invalid card issuer.
        InvalidIssuer = 10,
        /// `11`: switch error; with PolPay, an error at PolPay.
        SwitchError = 11,
        /// `12`: the card is unavailable.
        CardUnavailable = 12,
        /// `15`: refunded.
        Refunded = 15,
        /// `16`: being refunded.
        Refunding = 16,
        /// `18`: reversed.
        Reversed = 18,
        /// `21`: invalid merchant.
        InvalidMerchant = 21,
    }
}

int_enum! {
    /// `result` from a payment request, lazy or not, per the gateway and
    /// PolPay guides.  Anything but `Success` is a refusal.
    RequestCode {
        /// `100`: accepted; the answer carries a `trackId`.
        Success = 100,
        /// `102`: no such merchant.
        MerchantNotFound = 102,
        /// `103`: the merchant is inactive, or its contract is unsigned.
        MerchantInactive = 103,
        /// `104`: invalid merchant.
        InvalidMerchant = 104,
        /// `105`: the amount is under the minimum: 1,000 rial, or 10,000
        /// with PolPay.
        AmountTooSmall = 105,
        /// `106`: invalid `callbackUrl`: it must be http(s) on the
        /// gateway's registered website.
        InvalidCallbackUrl = 106,
        /// `107`: invalid `percentMode`.
        InvalidPercentMode = 107,
        /// `108`: a payee in the split is invalid.
        InvalidPayee = 108,
        /// `109`: a payee in the split is inactive.
        InactivePayee = 109,
        /// `110`: with `feeMode` 0, no share pays the fee and the main
        /// account has none.
        NoFeePayer = 110,
        /// `111`: the shares don't add up to the amount.
        SharesMismatch = 111,
        /// `112`: the fee wallet does not hold the fee.
        FeeWalletShort = 112,
        /// `113`: the amount is over the cap: 4 billion rial, 500 million
        /// with PolPay, or less if set for the gateway.
        AmountOverLimit = 113,
        /// `114`: invalid national code.
        InvalidNationalCode = 114,
        /// `115`: the caller's IP address is not registered.
        IpNotRegistered = 115,
        /// `116`: invalid `feeMode`.
        InvalidFeeMode = 116,
        /// `117`: `callbackUrl` is over 5,000 characters.
        CallbackUrlTooLong = 117,
        /// `118`: a split entry has neither an IBAN nor a sub-merchant.
        InvalidMultiplexing = 118,
        /// `140`: no `callbackUrl`.
        NoCallbackUrl = 140,
        /// `141`: the share paying the fee is smaller than the fee.
        FeeOverShare = 141,
        /// `142`: PolPay needs a valid `mobile`.
        PolPayNeedsMobile = 142,
        /// `143`: PolPay only takes `feeMode` 1.
        PolPayFeeMode = 143,
        /// `144`: PolPay can't be split or lazy.
        PolPayNotSplit = 144,
    }
}

int_enum! {
    /// `result` from a verify, lazy or not, per the gateway and PolPay
    /// guides.
    VerifyCode {
        /// `-1`: another request for this payment is in progress (lazy
        /// verify).  Ask again shortly.
        InProgress = -1,
        /// `100`: verified.  The payment is settled.
        Verified = 100,
        /// `102`: no such merchant.
        MerchantNotFound = 102,
        /// `103`: the merchant is inactive.
        MerchantInactive = 103,
        /// `104`: invalid merchant.
        InvalidMerchant = 104,
        /// `115`: the caller's IP address is not registered.
        IpNotRegistered = 115,
        /// `201`: verified before.  The payment is settled.
        AlreadyVerified = 201,
        /// `202`: not paid, or the payment failed; [`PaymentStatus`] says
        /// how.
        NotPaid = 202,
        /// `203`: invalid `trackId`.
        InvalidTrackId = 203,
    }
}

int_enum! {
    /// `result` from an inquiry, per the gateway and PolPay guides.
    InquiryCode {
        /// `100`: the report was made.
        Success = 100,
        /// `102`: no such merchant.
        MerchantNotFound = 102,
        /// `103`: the merchant is inactive.
        MerchantInactive = 103,
        /// `104`: invalid merchant.
        InvalidMerchant = 104,
        /// `105`: the caller's IP address is not registered, per the
        /// PolPay guide.
        IpNotRegistered = 105,
        /// `203`: invalid `trackId`.
        InvalidTrackId = 203,
    }
}

/// Which of the two successful answers a verify got.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum VerifyStatus {
    /// `result` 100: this verify settled the payment.
    Verified,
    /// `result` 201: the payment was verified before.
    AlreadyVerified,
}

/// An account's part of a split payment, as the gateway reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct PaidShare {
    /// `bankAccount`: the IBAN.
    #[serde(deserialize_with = "opt_text")]
    pub bank_account: Option<String>,
    /// `id` or `subMerchantId`: the sub-merchant, or `self`.
    #[serde(alias = "subMerchantId", deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `walletID`.
    #[serde(rename = "walletID", deserialize_with = "opt_text")]
    pub wallet_id: Option<String>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
}

/// A verified payment: Zibal's answer to a verify that settled it now or
/// before.
///
/// Every field but [`status`](Self::status) is as Zibal sent it, if it
/// did.  An answer of 201 carries only a message, so its
/// [`matches`](Self::matches) is always `false`: to check the amount and
/// order of a payment verified before, use
/// [`Client::inquiry`](crate::Client::inquiry).
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct Verified {
    /// Settled by this verify, or by an earlier one.
    #[serde(skip, default = "verified")]
    pub status: VerifyStatus,
    /// `status`, the payment's state.
    #[serde(rename = "status", default, deserialize_with = "opt_code")]
    pub payment_status: Option<PaymentStatus>,
    /// `amount`, in rial.
    #[serde(default, deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `orderId`.
    #[serde(default, deserialize_with = "opt_text")]
    pub order_id: Option<String>,
    /// `refNumber`: the reference number, a number on card payments and
    /// text on PolPay's.
    #[serde(default, deserialize_with = "opt_text")]
    pub ref_number: Option<String>,
    /// `paidAt`, as Zibal wrote it.
    #[serde(default, deserialize_with = "opt_text")]
    pub paid_at: Option<String>,
    /// `cardNumber`: the card, masked.  Zibal's `-` for none is `None`.
    #[serde(default, deserialize_with = "opt_masked")]
    pub card_number: Option<String>,
    /// `iban`: the paying account, masked (PolPay).  `-` is `None`.
    #[serde(default, deserialize_with = "opt_masked")]
    pub iban: Option<String>,
    /// `description`.
    #[serde(default, deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `multiplexingInfos`: the split, if any.
    #[serde(default, rename = "multiplexingInfos", deserialize_with = "list")]
    pub shares: Vec<PaidShare>,
    /// `message`.
    #[serde(default, deserialize_with = "opt_text")]
    pub message: Option<String>,
}

fn verified() -> VerifyStatus {
    VerifyStatus::Verified
}

impl Verified {
    /// Whether Zibal's answer names this order and amount.  `false` if
    /// either is missing from it; `order_id` `None` matches an answer
    /// without one.
    pub fn matches(&self, order_id: Option<&str>, amount: u64) -> bool {
        self.order_id.as_deref() == order_id && self.amount == Some(amount)
    }
}

/// A payment as an inquiry reports it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Payment {
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<PaymentStatus>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `wage`: Zibal's fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub wage: Option<u64>,
    /// `orderId`.
    #[serde(deserialize_with = "opt_text")]
    pub order_id: Option<String>,
    /// `refNumber`.
    #[serde(deserialize_with = "opt_text")]
    pub ref_number: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `cardNumber`: the card, masked.  Zibal's `-` for none is `None`.
    #[serde(deserialize_with = "opt_masked")]
    pub card_number: Option<String>,
    /// `iban`: the paying account, masked (PolPay).  `-` is `None`.
    #[serde(deserialize_with = "opt_masked")]
    pub iban: Option<String>,
    /// `createdAt`, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `paidAt`, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub paid_at: Option<String>,
    /// `verifiedAt`, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub verified_at: Option<String>,
    /// `multiplexingInfos`: the split, if any.
    #[serde(rename = "multiplexingInfos", deserialize_with = "list")]
    pub shares: Vec<PaidShare>,
    /// `message`.
    #[serde(deserialize_with = "opt_text")]
    pub message: Option<String>,
}

/// Which refunds an inquiry is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RefundQuery {
    /// One refund, by its id.
    Refund(u64),
    /// Every refund of the payment with this `trackId`.
    Payment(u64),
}

int_enum! {
    /// A PolPay refund's state (`status`).
    PolPayRefundStatus {
        /// `0`: under review.  Inquire later.
        Pending = 0,
        /// `1`: paid back.
        Paid = 1,
        /// `2`: failed.  The amount can be refunded again.
        Failed = 2,
    }
}

int_enum! {
    /// `result` from the PolPay refund calls.  1 is success.
    PolPayRefundCode {
        /// `1`: success.
        Success = 1,
        /// `2`: no such payment.
        NoSuchPayment = 2,
        /// `3`: the payment was not made with PolPay.
        NotPolPay = 3,
        /// `4`: the payment did not succeed.
        NotPaid = 4,
        /// `5`: the amount is more than can still be refunded.
        OverRefundable = 5,
        /// `7`: another refund of the payment is in progress or under
        /// review.
        InProgress = 7,
        /// `8`: PolPay refused the refund.
        Refused = 8,
        /// `9`: PolPay can't refund this payment.
        NotRefundable = 9,
        /// `10`: PolPay is unavailable.
        Unavailable = 10,
        /// `11`: no such refund.
        NoSuchRefund = 11,
        /// `12`: invalid input.
        InvalidInput = 12,
    }
}

/// A PolPay refund.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct PolPayRefund {
    /// `refundId`.
    #[serde(deserialize_with = "opt_int")]
    pub refund_id: Option<u64>,
    /// `trackId`: the payment refunded.
    #[serde(deserialize_with = "opt_int")]
    pub track_id: Option<u64>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<PolPayRefundStatus>,
    /// `statusEn`: `PENDING`, `PAID` or `FAILED`.
    #[serde(deserialize_with = "opt_text")]
    pub status_en: Option<String>,
    /// `statusFa`: the state in Persian.
    #[serde(deserialize_with = "opt_text")]
    pub status_fa: Option<String>,
    /// `referenceId`: PolPay's reference.
    #[serde(deserialize_with = "opt_text")]
    pub reference_id: Option<String>,
    /// `createdAt`, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `paidAt`, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub paid_at: Option<String>,
    /// `remaining`: what can still be refunded, in rial.  Only in the
    /// answer to a refund.
    #[serde(deserialize_with = "opt_int")]
    pub remaining: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn merchant_keys() {
        assert!(Merchant::new(" ").is_err());
        let m = Merchant::new("5b86d252f92ea1048015ae35").unwrap();
        assert_eq!(m.as_str(), "5b86d252f92ea1048015ae35");
        assert_eq!(format!("{m:?}"), "Merchant(..)");
        assert_eq!(Merchant::sandbox().as_str(), "zibal");
    }

    #[test]
    fn polpay_requests() {
        let r = PaymentRequest::polpay(160_000, "https://x.example/", "0912");
        assert!(r.polpay);
        assert_eq!(r.mobile.as_deref(), Some("0912"));
    }

    #[test]
    fn matches_needs_both() {
        let v: Verified =
            serde_json::from_str(r#"{"amount":1600,"orderId":"2211"}"#)
                .unwrap();
        assert!(v.matches(Some("2211"), 1600));
        assert!(!v.matches(Some("2211"), 1601));
        assert!(!v.matches(None, 1600));
        let v: Verified = serde_json::from_str(r#"{"amount":5}"#).unwrap();
        assert!(v.matches(None, 5));
        let v: Verified = serde_json::from_str("{}").unwrap();
        assert!(!v.matches(None, 0));
    }

    #[test]
    fn placeholders_are_nothing() {
        // As the sandbox sends a card payment.
        let v: Verified = serde_json::from_str(
            r#"{"cardNumber":"-","iban":"-","result":100}"#,
        )
        .unwrap();
        assert_eq!((v.card_number, v.iban), (None, None));
        let p: Payment = serde_json::from_str(
            r#"{"cardNumber":"603799******1234","iban":" - "}"#,
        )
        .unwrap();
        assert_eq!(p.card_number.as_deref(), Some("603799******1234"));
        assert_eq!(p.iban, None);
    }
}
