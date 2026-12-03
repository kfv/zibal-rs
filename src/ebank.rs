// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! Corporate banking (بانکداری شرکتی) on `api.zibal.ir`: transfers out of
//! the merchant's linked bank accounts, statements, balances, and
//! identified deposits into them.

use serde::Deserialize;

use crate::callback::InvalidCallback;
use crate::de::{list, opt_code, opt_flag, opt_int, opt_text};

/// One of the merchant's linked bank accounts, as Zibal's panel shows it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AccountRef {
    /// `accountId`: Zibal's id for the account.
    Id(String),
    /// `accountNumber`: the account number, exactly as the panel shows
    /// it.
    Number(String),
}

/// A transfer out of a linked account, as
/// [`Client::transfer`](crate::Client::transfer) sends it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransferRequest {
    /// `amount`, in rial.
    pub amount: u64,
    /// `iban`: the destination, `IR` and 24 digits.
    pub iban: String,
    /// `accountId` or `accountNumber`: the account to pay from.  If
    /// `None`, Zibal picks one by the transfer strategy set in its panel.
    pub account: Option<AccountRef>,
    /// `reasonCode`: the purpose reported to the bank.  Required for
    /// transfers from Saman and Pasargad; Zibal sends
    /// [`TransferReason::DebtPayment`] for other banks if `None`.
    pub reason: Option<TransferReason>,
    /// `delay`, in minutes: -1 sends the transfer to the bank at once
    /// (Zibal's default), 0 in the next cycle, and up to 10,080 (seven
    /// days) delays it.
    pub delay_minutes: Option<i32>,
    /// `uniqueCode`: the merchant's id for the transfer.  Zibal refuses a
    /// second transfer from the same account with the same code, so a
    /// transfer whose answer was lost can be sent again under it safely.
    pub unique_code: Option<String>,
    /// `description`.
    pub description: Option<String>,
    /// `paymentNumber`: the payment id (شناسه واریز).
    pub payment_number: Option<String>,
    /// `callbackUrl`: where Zibal POSTs the transfer when its state
    /// changes; see [`transfer_webhook`].
    pub callback_url: Option<String>,
    /// `split`: whether Zibal may split an amount over the account's
    /// per-transaction cap into several transfers (its default).  If
    /// `false`, such a transfer is refused with result 48 and nothing is
    /// charged.
    pub split: Option<bool>,
}

impl TransferRequest {
    /// `amount` rial to `iban`.
    pub fn new(amount: u64, iban: impl Into<String>) -> Self {
        TransferRequest {
            amount,
            iban: iban.into(),
            account: None,
            reason: None,
            delay_minutes: None,
            unique_code: None,
            description: None,
            payment_number: None,
            callback_url: None,
            split: None,
        }
    }
}

int_enum! {
    /// The purpose of a transfer (`reasonCode`), per the guide's table.
    TransferReason {
        /// `1`: depositing collateral.
        Collateral = 1,
        /// `2`: customs duties.
        Customs = 2,
        /// `3`: donations and charity.
        Charity = 3,
        /// `4`: paying debts.
        DebtPayment = 4,
        /// `5`: foreign exchange.
        ForeignExchange = 5,
        /// `6`: other government services.
        Government = 6,
        /// `7`: general and day-to-day expenses.
        Expenses = 7,
        /// `8`: medical.
        Medical = 8,
        /// `9`: real estate.
        RealEstate = 9,
        /// `10`: insurance.
        Insurance = 10,
        /// `11`: investment and the stock exchange.
        Investment = 11,
        /// `12`: liquidity management, between the payer's own accounts
        /// only.
        Liquidity = 12,
        /// `13`: repaying a loan.
        LoanRepayment = 13,
        /// `14`: movable property.
        MovableProperty = 14,
        /// `15`: salaries.
        Salary = 15,
        /// `16`: pensions.
        Pension = 16,
        /// `17`: taxes.
        Tax = 17,
        /// `18`: buying goods.
        Goods = 18,
        /// `19`: buying services.
        Services = 19,
    }
}

int_enum! {
    /// A transfer's state (`status` of each part).
    TransferStatus {
        /// `-1`: created, not processed yet.
        Created = -1,
        /// `0`: queued.
        Pending = 0,
        /// `3`: done.
        Succeeded = 3,
        /// `4`: came back to the source account.
        Returned = 4,
        /// `5`: cancelled; see [`TransferPart::fail_reason`].
        Failed = 5,
        /// `20`: held for reconciliation.
        Locked = 20,
    }
}

int_enum! {
    /// Why a transfer failed (`failReason`).
    FailReason {
        /// `-1`: unknown.
        Unknown = -1,
        /// `1`: insufficient funds.
        InsufficientFunds = 1,
        /// `2`: over the account's withdrawal limit.
        WithdrawalLimit = 2,
        /// `3`: a legal hold on the source account.
        LegalHold = 3,
        /// `4`: the destination can't receive it.
        DestinationRefused = 4,
        /// `5`: cancelled.
        Cancelled = 5,
    }
}

int_enum! {
    /// What a transfer's destination is (`destinationType`).
    DestinationType {
        /// `1`: an IBAN.
        Iban = 1,
        /// `2`: a card.
        Card = 2,
        /// `3`: an account number.
        Account = 3,
    }
}

/// The payee of a transfer (`subMerchant`).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct TransferPayee {
    /// `id`.
    #[serde(deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `name`.
    #[serde(deserialize_with = "opt_text")]
    pub name: Option<String>,
    /// `iban`.
    #[serde(deserialize_with = "opt_text")]
    pub iban: Option<String>,
}

/// A transfer: what [`Client::transfer`](crate::Client::transfer) and the
/// inquiries return.  Every field is as Zibal sent it, if it did.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Transfer {
    /// `trackerId`: Zibal's id for the transfer.
    #[serde(alias = "tracker_id", deserialize_with = "opt_text")]
    pub tracker_id: Option<String>,
    /// `uniqueCode`: the merchant's id for it.
    #[serde(alias = "unique_code", deserialize_with = "opt_text")]
    pub unique_code: Option<String>,
    /// `totalAmount`, in rial.
    #[serde(alias = "total_amount", deserialize_with = "opt_int")]
    pub total_amount: Option<u64>,
    /// `totalWage`: Zibal's fee, in rial.
    #[serde(alias = "total_wage", deserialize_with = "opt_int")]
    pub total_wage: Option<u64>,
    /// `destination`.
    #[serde(deserialize_with = "opt_text")]
    pub destination: Option<String>,
    /// `destinationType`.
    #[serde(alias = "destination_type", deserialize_with = "opt_code")]
    pub destination_type: Option<DestinationType>,
    /// `receipt`: a link to Zibal's receipt.
    #[serde(deserialize_with = "opt_text")]
    pub receipt: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `paymentNumber`.
    #[serde(alias = "payment_number", deserialize_with = "opt_text")]
    pub payment_number: Option<String>,
    /// `createdAt`, as Zibal wrote it.
    #[serde(alias = "created_at", deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `jalaliCreatedAt`.
    #[serde(alias = "jalali_created_at", deserialize_with = "opt_text")]
    pub jalali_created_at: Option<String>,
    /// `subMerchant`: the payee.
    #[serde(rename = "subMerchant", alias = "sub_merchant")]
    pub payee: Option<TransferPayee>,
    /// `checkouts`: the bank transactions the transfer went out as; more
    /// than one if it was split.
    #[serde(rename = "checkouts", deserialize_with = "list")]
    pub parts: Vec<TransferPart>,
}

/// One bank transaction of a transfer (a `checkouts` entry).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct TransferPart {
    /// `id`: what [`Client::cancel_transfers`] takes.
    ///
    /// [`Client::cancel_transfers`]: crate::Client::cancel_transfers
    #[serde(deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<TransferStatus>,
    /// `failReason`.
    #[serde(alias = "fail_reason", deserialize_with = "opt_code")]
    pub fail_reason: Option<FailReason>,
    /// `wage`: Zibal's fee, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub wage: Option<u64>,
    /// `isCancellable`.
    #[serde(
        rename = "isCancellable",
        alias = "is_cancellable",
        deserialize_with = "opt_flag"
    )]
    pub cancellable: Option<bool>,
    /// `refCode`: the bank's reference; none until processed.
    #[serde(alias = "ref_code", deserialize_with = "opt_text")]
    pub ref_code: Option<String>,
    /// `transactionType`: `paya`, `satna`, `internal` or `pol`.
    #[serde(alias = "transaction_type", deserialize_with = "opt_text")]
    pub transaction_type: Option<String>,
    /// `statementTrackId`.
    #[serde(alias = "statement_track_id", deserialize_with = "opt_text")]
    pub statement_track_id: Option<String>,
    /// `sentToBankAt`, as Zibal wrote it.
    #[serde(alias = "sent_to_bank_at", deserialize_with = "opt_text")]
    pub sent_to_bank_at: Option<String>,
    /// `jalaliSentToBankAt`.
    #[serde(alias = "jalali_sent_to_bank_at", deserialize_with = "opt_text")]
    pub jalali_sent_to_bank_at: Option<String>,
    /// `settledAt`: when the money reached the destination.
    #[serde(alias = "settled_at", deserialize_with = "opt_text")]
    pub settled_at: Option<String>,
    /// `jalaliSettledAt`.
    #[serde(alias = "jalali_settled_at", deserialize_with = "opt_text")]
    pub jalali_settled_at: Option<String>,
    /// `predictedSettledAt`, while not processed.
    #[serde(alias = "predicted_settled_at", deserialize_with = "opt_text")]
    pub predicted_settled_at: Option<String>,
    /// `jalaliPredictedSettledAt`.
    #[serde(
        alias = "jalali_predicted_settled_at",
        deserialize_with = "opt_text"
    )]
    pub jalali_predicted_settled_at: Option<String>,
}

/// Which transfer an inquiry is about.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum TransferQuery {
    /// `uniqueCode`: the merchant's id.
    UniqueCode(String),
    /// `trackerId`: Zibal's id.
    TrackerId(String),
}

/// Transfers from one account between two dates, as
/// [`Client::transfers`](crate::Client::transfers) asks for them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct TransferFilter {
    /// The account.
    pub account: AccountRef,
    /// `fromDate`: ISO 8601, as Zibal takes it.
    pub from_date: String,
    /// `toDate`: ISO 8601.
    pub to_date: String,
    /// `status`.
    pub status: Option<TransferStatus>,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

impl TransferFilter {
    /// Everything from `account` between the two dates.
    pub fn new(
        account: AccountRef,
        from_date: impl Into<String>,
        to_date: impl Into<String>,
    ) -> Self {
        TransferFilter {
            account,
            from_date: from_date.into(),
            to_date: to_date.into(),
            status: None,
            page: None,
            size: None,
        }
    }
}

/// The answer to [`Client::cancel_transfers`](crate::Client::cancel_transfers).
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
#[non_exhaustive]
pub struct Cancellation {
    /// `cancelled_checkouts`: the ids cancelled.
    #[serde(rename = "cancelled_checkouts", deserialize_with = "list")]
    pub cancelled: Vec<String>,
    /// `uncancellable_checkouts`: the ids that could not be.
    #[serde(rename = "uncancellable_checkouts", deserialize_with = "list")]
    pub uncancellable: Vec<String>,
}

/// An account's statement between two dates, as
/// [`Client::statement`](crate::Client::statement) asks for it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct StatementFilter {
    /// The account.
    pub account: AccountRef,
    /// `fromDate`: ISO 8601.
    pub from_date: String,
    /// `toDate`: ISO 8601.
    pub to_date: String,
    /// `update`: fetch it from the bank afresh.
    pub update: bool,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

impl StatementFilter {
    /// `account`'s statement between the two dates.
    pub fn new(
        account: AccountRef,
        from_date: impl Into<String>,
        to_date: impl Into<String>,
    ) -> Self {
        StatementFilter {
            account,
            from_date: from_date.into(),
            to_date: to_date.into(),
            update: false,
            page: None,
            size: None,
        }
    }
}

int_enum! {
    /// Which way a statement entry moved money (`side`).
    Side {
        /// `0`: a withdrawal.
        Debit = 0,
        /// `1`: a deposit.
        Credit = 1,
    }
}

int_enum! {
    /// What a statement entry is (`type`), per the guide's table.
    EntryType {
        /// `1`: Paya transfer.
        Paya = 1,
        /// `2`: Paya fee.
        PayaFee = 2,
        /// `3`: Satna transfer.
        Satna = 3,
        /// `4`: Satna fee.
        SatnaFee = 4,
        /// `5`: a Satna transfer returned.
        SatnaReturned = 5,
        /// `6`: transfer within the bank.
        Internal = 6,
        /// `7`: interest.
        Interest = 7,
        /// `8`: a Paya transfer returned.
        PayaReturned = 8,
        /// `9`: payment facilitator deposit.
        PayFacDeposit = 9,
        /// `10`: Paya deposit.
        PayaDeposit = 10,
        /// `11`: refund.
        Refund = 11,
        /// `12`: refund fee.
        RefundFee = 12,
        /// `13`: Shaparak reconciliation (direct gateways and card
        /// readers).
        ShaparakReconciliation = 13,
        /// `14`: unknown.
        Unknown = 14,
        /// `15`: a banking operation, usually at a branch.
        Branch = 15,
        /// `16`: Shaparak transfer (direct gateways and card readers).
        Shaparak = 16,
        /// `17`: fee for returned Paya transfers.
        PayaReturnFee = 17,
        /// `18`: Pol transfer.
        Pol = 18,
        /// `19`: a Pol deposit returned.
        PolReturned = 19,
        /// `20`: Shaparak fee (card readers).
        ShaparakFee = 20,
        /// `21`: account-to-account deposit.
        AccountDeposit = 21,
        /// `22`: Satna deposit.
        SatnaDeposit = 22,
        /// `23`: account block.
        Block = 23,
        /// `24`: card reader purchase.
        CardReader = 24,
        /// `25`: cheque deposit.
        Cheque = 25,
        /// `26`: Pol deposit.
        PolDeposit = 26,
        /// `27`: card-to-account deposit.
        CardDeposit = 27,
        /// `28`: card-to-card transaction correction.
        CardToCardCorrection = 28,
        /// `29`: card-to-card deposit correction.
        CardDepositCorrection = 29,
    }
}

/// One entry of an account statement.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct StatementEntry {
    /// `recordNumber`: the entry's unique id.
    #[serde(deserialize_with = "opt_text")]
    pub record_number: Option<String>,
    /// `side`.
    #[serde(deserialize_with = "opt_code")]
    pub side: Option<Side>,
    /// `type`.
    #[serde(rename = "type", deserialize_with = "opt_code")]
    pub kind: Option<EntryType>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `balance` after the entry, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub balance: Option<i64>,
    /// `date`, Iran time, as Zibal wrote it.
    #[serde(deserialize_with = "opt_text")]
    pub date: Option<String>,
    /// `jalaliDate`.
    #[serde(deserialize_with = "opt_text")]
    pub jalali_date: Option<String>,
    /// `relatedIban`.
    #[serde(deserialize_with = "opt_text")]
    pub related_iban: Option<String>,
    /// `relatedCard`.
    #[serde(deserialize_with = "opt_text")]
    pub related_card: Option<String>,
    /// `paymentId`: the payment id (شناسه واریز).
    #[serde(deserialize_with = "opt_text")]
    pub payment_id: Option<String>,
    /// `rawDescription`: the bank's own text.
    #[serde(deserialize_with = "opt_text")]
    pub raw_description: Option<String>,
    /// `optionalInformation`: usually the reference number.
    #[serde(deserialize_with = "opt_text")]
    pub optional_information: Option<String>,
    /// `optionalInformation1`.
    #[serde(rename = "optionalInformation1", deserialize_with = "opt_text")]
    pub optional_information1: Option<String>,
}

/// An account's balance.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Balance {
    /// `balance`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub balance: Option<i64>,
    /// `balanceUpdatedAt`: when Zibal last had it from the bank.
    #[serde(deserialize_with = "opt_text")]
    pub balance_updated_at: Option<String>,
    /// `jalaliBalanceUpdatedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub jalali_balance_updated_at: Option<String>,
}

int_enum! {
    /// A linked account's state (`status`).
    AccountStatus {
        /// `1`: created.
        Created = 1,
        /// `2`: awaiting activation.
        AwaitingActivation = 2,
        /// `3`: refused.
        Refused = 3,
        /// `4`: active.
        Active = 4,
    }
}

/// A bank account linked to corporate banking.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Account {
    /// `accountId`.
    #[serde(deserialize_with = "opt_text")]
    pub account_id: Option<String>,
    /// `accountName`.
    #[serde(deserialize_with = "opt_text")]
    pub account_name: Option<String>,
    /// `accountNumber`.
    #[serde(deserialize_with = "opt_text")]
    pub account_number: Option<String>,
    /// `accountIban`.
    #[serde(deserialize_with = "opt_text")]
    pub account_iban: Option<String>,
    /// `status`.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<AccountStatus>,
}

int_enum! {
    /// Whether an identified deposit was accepted (`verifyStatus`, and
    /// the list's `status` filter).
    DepositStatus {
        /// `0`: awaiting a decision.
        Pending = 0,
        /// `2`: accepted.
        Accepted = 2,
        /// `3`: refused.
        Refused = 3,
        /// `4`: refused, and not returned.
        RefusedKept = 4,
        /// `5`: returned.
        Returned = 5,
    }
}

/// A deposit into a linked account under a payment id.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Deposit {
    /// `id`: what [`Client::decide_deposit`] takes.
    ///
    /// [`Client::decide_deposit`]: crate::Client::decide_deposit
    #[serde(deserialize_with = "opt_text")]
    pub id: Option<String>,
    /// `verifyStatus`.
    #[serde(deserialize_with = "opt_code")]
    pub verify_status: Option<DepositStatus>,
    /// `amount`, in rial.
    #[serde(deserialize_with = "opt_int")]
    pub amount: Option<u64>,
    /// `paymentId`.
    #[serde(deserialize_with = "opt_text")]
    pub payment_id: Option<String>,
    /// `sourceIban`.
    #[serde(deserialize_with = "opt_text")]
    pub source_iban: Option<String>,
    /// `sourceCard`.
    #[serde(deserialize_with = "opt_text")]
    pub source_card: Option<String>,
    /// `sourceName`.
    #[serde(deserialize_with = "opt_text")]
    pub source_name: Option<String>,
    /// `refCode`: the bank's reference.
    #[serde(deserialize_with = "opt_text")]
    pub ref_code: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
    /// `createdAt`.
    #[serde(deserialize_with = "opt_text")]
    pub created_at: Option<String>,
    /// `jalaliCreatedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub jalali_created_at: Option<String>,
    /// `verifiedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub verified_at: Option<String>,
    /// `jalaliVerifiedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub jalali_verified_at: Option<String>,
    /// `rejectedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub rejected_at: Option<String>,
    /// `jalaliRejectedAt`.
    #[serde(deserialize_with = "opt_text")]
    pub jalali_rejected_at: Option<String>,
}

/// Deposits into one account between two dates, as
/// [`Client::deposits`](crate::Client::deposits) asks for them.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct DepositFilter {
    /// The account.
    pub account: AccountRef,
    /// `fromDate`: ISO 8601.
    pub from_date: String,
    /// `toDate`: ISO 8601.
    pub to_date: String,
    /// `status`.
    pub status: Option<DepositStatus>,
    /// `page`, from 1.
    pub page: Option<u32>,
    /// `size`: entries per page.
    pub size: Option<u32>,
}

impl DepositFilter {
    /// Everything into `account` between the two dates.
    pub fn new(
        account: AccountRef,
        from_date: impl Into<String>,
        to_date: impl Into<String>,
    ) -> Self {
        DepositFilter {
            account,
            from_date: from_date.into(),
            to_date: to_date.into(),
            status: None,
            page: None,
            size: None,
        }
    }
}

/// What to do with an identified deposit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Decision {
    /// `2`: accept it.
    Accept,
    /// `3`: refuse it, returning the money to its source.
    Refuse,
}

impl Decision {
    pub(crate) fn code(self) -> u8 {
        match self {
            Decision::Accept => 2,
            Decision::Refuse => 3,
        }
    }
}

/// Reads the body Zibal POSTs to a transfer's `callbackUrl` when its
/// state changes: `{"data": <transfer>}`.
///
/// Anyone can send it.  Use it as the cue to look the transfer up with
/// [`Client::transfer_inquiry`](crate::Client::transfer_inquiry), not as
/// proof that money moved.  The guide's sample names the fields in
/// `snake_case` and says the body is like the inquiry's answer, which
/// names them in `camelCase`: either is read.
pub fn transfer_webhook(body: &[u8]) -> Result<Transfer, InvalidCallback> {
    #[derive(Deserialize)]
    struct Hook {
        data: Option<Transfer>,
    }
    let hook: Hook = serde_json::from_slice(body)
        .map_err(|_| InvalidCallback("not the documented JSON"))?;
    hook.data.ok_or(InvalidCallback("no data"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_webhook_either_way() {
        let snake = br#"{"data":{"total_amount":10000,
            "destination":"IR060170000000333610257000","destination_type":1,
            "total_wage":0,"tracker_id":"155","unique_code":"17",
            "payment_number":"121655478","jalali_created_at":"1405/01/22",
            "sub_merchant":{"id":"Q4VabQ","name":"x",
                            "iban":"IR060170000000333610258000"},
            "checkouts":[{"id":"69da","amount":10000,"status":0,"wage":0,
                "is_cancellable":true,"fail_reason":null,
                "statement_track_id":"_110381551_","ref_code":null,
                "predicted_settled_at":"2026-04-12T18:45:00.444375"}]}}"#;
        let t = transfer_webhook(snake).unwrap();
        assert_eq!(t.total_amount, Some(10000));
        assert_eq!(t.tracker_id.as_deref(), Some("155"));
        assert_eq!(t.unique_code.as_deref(), Some("17"));
        assert_eq!(t.payee.as_ref().unwrap().id.as_deref(), Some("Q4VabQ"));
        let part = &t.parts[0];
        assert_eq!(part.status, Some(TransferStatus::Pending));
        assert_eq!(part.cancellable, Some(true));
        assert_eq!(part.statement_track_id.as_deref(), Some("_110381551_"));

        let camel = br#"{"data":{"totalAmount":5,"trackerId":"9",
            "checkouts":[{"status":3,"refCode":"140333"}]}}"#;
        let t = transfer_webhook(camel).unwrap();
        assert_eq!(t.total_amount, Some(5));
        assert_eq!(t.parts[0].ref_code.as_deref(), Some("140333"));
        assert!(transfer_webhook(b"{}").is_err());
    }
}
