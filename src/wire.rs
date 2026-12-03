// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! The wire format, without a transport: for callers that send requests
//! through an HTTP client of their own.
//!
//! Each call is a function here returning a [`Call`]: which host, the
//! method, path and query, the body if any, whether it needs the
//! access token, and how to read the answer.  [`Client`](crate::Client)
//! sends through the same code, so the two can't drift apart.  To send one
//! yourself:
//!
//! 1. Send [`Call::method`] to the base URL of [`Call::host`] followed by
//!    [`Call::target`], with `Accept: application/json`.  If there is a
//!    [`Call::body`], send it with `Content-Type: `[`Call::content_type`].
//!    If [`Call::needs_token`], add
//!    `Authorization: `[`authorization`]`(token)`.
//! 2. Read at most [`MAX_RESPONSE_BYTES`] of the response.
//! 3. Hand the status and body to [`Call::decode`], which applies the
//!    rules described at the crate root.
//!
//! ```
//! use zibal::gateway::{Merchant, PaymentRequest};
//! use zibal::wire;
//!
//! let merchant = Merchant::sandbox();
//! let req = PaymentRequest::new(160_000, "https://shop.example/back");
//! let call = wire::payment_request(&merchant, &req)?;
//! assert_eq!(call.host(), wire::Host::Gateway);
//! assert_eq!(call.target(), "/v1/request");
//! // ... send it, then:
//! let reply = br#"{"trackId":15966442233311,"result":100}"#;
//! let track_id = call.decode(200, reply)?;
//! assert_eq!(
//!     wire::start_url(wire::GATEWAY_URL, track_id),
//!     "https://gateway.zibal.ir/start/15966442233311"
//! );
//! # Ok::<(), zibal::Error>(())
//! ```

use std::fmt;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::Page;
use crate::de::{list, opt_flag, opt_int, opt_text};
use crate::ebank::{
    Account, AccountRef, Balance, Cancellation, Decision, Deposit,
    DepositFilter, StatementEntry, StatementFilter, Transfer, TransferFilter,
    TransferQuery, TransferRequest,
};
use crate::error::{ApiError, Error};
use crate::facility::{AccountOwner, Address, Identity, Image, NationalCard};
use crate::gateway::{
    Fee, Merchant, Payee, Payment, PaymentRequest, PolPayRefund, RefundQuery,
    Split, Verified, VerifyStatus,
};
use crate::platform::{
    NewSubMerchant, QueuedSettlement, Refund, RefundFilter, RefundInquiry,
    RefundOutcome, RefundRequest, Reversal, Settlement, SettlementFilter,
    SettlementInquiry, SettlementQuery, SubMerchant, SubMerchantEdit,
    SubMerchantRef, Transaction, TransactionFilter, Wallet,
};

/// The gateway's host: card and PolPay payments, and PolPay refunds.  It
/// also serves the payment page.
pub const GATEWAY_URL: &str = "https://gateway.zibal.ir";

/// The API host: the platform and corporate banking.
pub const API_URL: &str = "https://api.zibal.ir";

/// Upper bound on a response body.  Reports and statements come a page at
/// a time; a page of a hundred entries is well under this.
pub const MAX_RESPONSE_BYTES: usize = 4 << 20;

/// The largest number Zibal's `long` fields hold.
const LONG_MAX: u64 = i64::MAX as u64;

/// Which of Zibal's hosts a call goes to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Host {
    /// [`GATEWAY_URL`].
    Gateway,
    /// [`API_URL`].
    Api,
}

/// A call's HTTP method.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Method {
    /// `GET`.
    Get,
    /// `POST`.
    Post,
}

impl Method {
    /// The method's name.
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Get => "GET",
            Method::Post => "POST",
        }
    }
}

type Decoder<Resp> =
    Box<dyn Fn(u16, &[u8]) -> Result<Resp, Error> + Send + Sync>;

/// One call, ready to send.  See the [module docs](self).
pub struct Call<Resp> {
    host: Host,
    method: Method,
    path: &'static str,
    query: Vec<(&'static str, String)>,
    /// The content type and the bytes.
    body: Option<(String, Vec<u8>)>,
    token: bool,
    decode: Decoder<Resp>,
}

impl<Resp> Call<Resp> {
    /// The host to send it to.
    pub fn host(&self) -> Host {
        self.host
    }

    /// The HTTP method.
    pub fn method(&self) -> Method {
        self.method
    }

    /// The path, to append to the host's base URL.
    pub fn path(&self) -> &'static str {
        self.path
    }

    /// The query parameters, not yet encoded.
    pub fn query(&self) -> &[(&'static str, String)] {
        &self.query
    }

    /// The path followed by the encoded query, if any.
    pub fn target(&self) -> String {
        let mut t = String::from(self.path);
        for (i, (k, v)) in self.query.iter().enumerate() {
            t.push(if i == 0 { '?' } else { '&' });
            escape_into(&mut t, k);
            t.push('=');
            escape_into(&mut t, v);
        }
        t
    }

    /// The body, if the call has one: JSON, or a multipart form for the
    /// national card OCR.  On the gateway it carries the merchant key.
    pub fn body(&self) -> Option<&[u8]> {
        self.body.as_ref().map(|(_, b)| b.as_slice())
    }

    /// The body's `Content-Type`, if the call has a body.
    pub fn content_type(&self) -> Option<&str> {
        self.body.as_ref().map(|(t, _)| t.as_str())
    }

    /// Whether the call is authenticated by the access token, rather than
    /// by a merchant key in the body.
    pub fn needs_token(&self) -> bool {
        self.token
    }

    /// The response, classified as the crate root describes.
    pub fn decode(&self, status: u16, body: &[u8]) -> Result<Resp, Error> {
        (self.decode)(status, body)
    }
}

impl<Resp> fmt::Debug for Call<Resp> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Call")
            .field("host", &self.host)
            .field("method", &self.method)
            .field("path", &self.path)
            .finish_non_exhaustive()
    }
}

/// The `Authorization` header value for an access token.  Refuses a token
/// that can't be a header value, so it never splits a request.
///
/// The value carries the token: mark the header sensitive in your HTTP
/// client, and keep it out of logs and error messages.
pub fn authorization(token: &str) -> Result<String, Error> {
    if token.is_empty() {
        return Err(Error::InvalidArgument("access token is empty"));
    }
    if !token
        .bytes()
        .all(|b| b == b'\t' || (b' '..=b'~').contains(&b))
    {
        return Err(Error::InvalidArgument(
            "access token is not a valid header value",
        ));
    }
    Ok(format!("Bearer {token}"))
}

/// The payment page for `track_id`, on the gateway at `base_url`: where
/// the customer's browser goes next, by a plain GET.
///
/// Zibal only opens it with a `Referer` on the gateway's registered
/// website.  A browser sent there from that website sends one; an app or a
/// bot must set it.
pub fn start_url(base_url: &str, track_id: u64) -> String {
    format!("{}/start/{track_id}", base_url.trim_end_matches('/'))
}

fn post<B: Serialize, Resp>(
    host: Host,
    path: &'static str,
    token: bool,
    body: &B,
    decode: Decoder<Resp>,
) -> Result<Call<Resp>, Error> {
    let body = serde_json::to_vec(body)
        .map_err(|_| Error::InvalidArgument("cannot encode the request"))?;
    Ok(Call {
        host,
        method: Method::Post,
        path,
        query: Vec::new(),
        body: Some(("application/json".to_owned(), body)),
        token,
        decode,
    })
}

fn get<Resp>(
    path: &'static str,
    query: Vec<(&'static str, String)>,
    decode: Decoder<Resp>,
) -> Call<Resp> {
    Call {
        host: Host::Api,
        method: Method::Get,
        path,
        query,
        body: None,
        token: true,
        decode,
    }
}

// ---- The gateway. ----

/// `POST /v1/request`: asks for a `trackId` to pay `req.amount` rial, as
/// [`Client::payment_request`](crate::Client::payment_request).
///
/// Refused before sending: an amount or share beyond Zibal's `long`; an
/// empty `callbackUrl` or one over 5,000 characters; a national code that
/// isn't ten digits; an allowed card that isn't 16 digits; an IBAN that
/// isn't `IR` and 24 digits; amount shares that don't add up to the
/// amount; and PolPay without a mobile number, with a split, or with the
/// fee taken from the payment.
pub fn payment_request(
    merchant: &Merchant,
    req: &PaymentRequest,
) -> Result<Call<u64>, Error> {
    let body = request_body(merchant, req)?;
    post(
        Host::Gateway,
        "/v1/request",
        false,
        &body,
        Box::new(track_id),
    )
}

/// `POST /request/lazy`: as [`payment_request`], but the payment is
/// verified with [`lazy_verify`], and Zibal POSTs the callback as JSON.
/// PolPay can't be lazy.
pub fn lazy_payment_request(
    merchant: &Merchant,
    req: &PaymentRequest,
) -> Result<Call<u64>, Error> {
    if req.polpay {
        return Err(Error::InvalidArgument("PolPay can't be lazy"));
    }
    let body = request_body(merchant, req)?;
    post(
        Host::Gateway,
        "/request/lazy",
        false,
        &body,
        Box::new(track_id),
    )
}

/// `POST /v1/verify`: settles payment `track_id`, as
/// [`Client::verify`](crate::Client::verify).
pub fn verify(
    merchant: &Merchant,
    track_id: u64,
) -> Result<Call<Verified>, Error> {
    let body = TrackBody::new(merchant, track_id)?;
    post(
        Host::Gateway,
        "/v1/verify",
        false,
        &body,
        Box::new(verified),
    )
}

/// `POST /verify`: settles lazy payment `track_id`, as
/// [`Client::lazy_verify`](crate::Client::lazy_verify).
pub fn lazy_verify(
    merchant: &Merchant,
    track_id: u64,
) -> Result<Call<Verified>, Error> {
    let body = TrackBody::new(merchant, track_id)?;
    post(Host::Gateway, "/verify", false, &body, Box::new(verified))
}

/// `POST /v1/inquiry`: reports on payment `track_id`, as
/// [`Client::inquiry`](crate::Client::inquiry).
pub fn inquiry(
    merchant: &Merchant,
    track_id: u64,
) -> Result<Call<Payment>, Error> {
    let body = TrackBody::new(merchant, track_id)?;
    let decode = |status: u16, body: &[u8]| {
        let h = head(status, body)?;
        if !ok(status) || h.result != Some(100) {
            return Err(refused(status, h));
        }
        payload(status, body)
    };
    post(Host::Gateway, "/v1/inquiry", false, &body, Box::new(decode))
}

/// `POST /v1/polpay/refund`: refunds `amount` rial of PolPay payment
/// `track_id`, or all that is left if `None`, as
/// [`Client::polpay_refund`](crate::Client::polpay_refund).
pub fn polpay_refund(
    track_id: u64,
    amount: Option<u64>,
) -> Result<Call<PolPayRefund>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body {
        track_id: u64,
        #[serde(skip_serializing_if = "Option::is_none")]
        amount: Option<u64>,
    }
    long(track_id)?;
    long(amount.unwrap_or(0))?;
    let body = Body { track_id, amount };
    post(
        Host::Gateway,
        "/v1/polpay/refund",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `POST /v1/polpay/refund/inquiry`: reports on PolPay refunds, as
/// [`Client::polpay_refund_inquiry`](crate::Client::polpay_refund_inquiry).
/// Zibal lists at most 50 refunds of a payment, newest first.
pub fn polpay_refund_inquiry(
    query: RefundQuery,
) -> Result<Call<Vec<PolPayRefund>>, Error> {
    let body = match query {
        RefundQuery::Refund(id) => serde_json::json!({ "refundId": long(id)? }),
        RefundQuery::Payment(id) => serde_json::json!({ "trackId": long(id)? }),
    };
    let decode = |status: u16, body: &[u8]| {
        let OneOrMany(v) = api_data(status, body)?;
        Ok(v)
    };
    post(
        Host::Gateway,
        "/v1/polpay/refund/inquiry",
        true,
        &body,
        Box::new(decode),
    )
}

// ---- The platform. ----

/// `GET /v1/wallet/list`, as [`Client::wallets`](crate::Client::wallets).
pub fn wallets() -> Call<Vec<Wallet>> {
    get(
        "/v1/wallet/list",
        Vec::new(),
        Box::new(|s, b| Ok(api_page(s, b)?.items)),
    )
}

/// `POST /v1/wallet/balance`, as
/// [`Client::wallet_balance`](crate::Client::wallet_balance).  The answer
/// is a list; the call returns the entry for `id`.
pub fn wallet_balance(id: u64) -> Result<Call<Wallet>, Error> {
    long(id)?;
    let decode = move |status: u16, body: &[u8]| {
        let page: Page<Wallet> = api_page(status, body)?;
        page.items.into_iter().find(|w| w.id == Some(id)).ok_or(
            Error::UnexpectedValue {
                status,
                what: "no such wallet in the answer",
            },
        )
    };
    post(
        Host::Api,
        "/v1/wallet/balance",
        true,
        &serde_json::json!({ "id": id }),
        Box::new(decode),
    )
}

/// `POST /v1/account/refund`, as [`Client::refund`](crate::Client::refund).
pub fn refund(req: &RefundRequest) -> Result<Call<RefundOutcome>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        track_id: u64,
        account_id: &'a str,
        try_reverse: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        amount: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        card_number: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<&'a str>,
    }
    long(req.track_id)?;
    long(req.amount.unwrap_or(0))?;
    if let Some(c) = &req.card_number
        && !digits(c, 16)
    {
        return Err(Error::InvalidArgument("card number must be 16 digits"));
    }
    let body = Body {
        track_id: req.track_id,
        account_id: &req.account_id,
        try_reverse: req.try_reverse,
        amount: req.amount,
        card_number: req.card_number.as_deref(),
        description: req.description.as_deref(),
    };
    post(
        Host::Api,
        "/v1/account/refund",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `POST /v1/account/refund/inquiry`, as
/// [`Client::refund_inquiry`](crate::Client::refund_inquiry).
///
/// The guide shows a reversal's answer both as `data` and bare; either is
/// read.
pub fn refund_inquiry(
    query: RefundQuery,
) -> Result<Call<RefundInquiry>, Error> {
    let body = match query {
        RefundQuery::Refund(id) => serde_json::json!({ "refundId": long(id)? }),
        RefundQuery::Payment(id) => {
            serde_json::json!({ "transactionTrackId": long(id)? })
        }
    };
    post(
        Host::Api,
        "/v1/account/refund/inquiry",
        true,
        &body,
        Box::new(refund_answer),
    )
}

/// `POST /v1/account/refund/list`, as
/// [`Client::refunds`](crate::Client::refunds).
pub fn refunds(filter: &RefundFilter) -> Result<Call<Page<Refund>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        status: Vec<i64>,
        #[serde(rename = "type", skip_serializing_if = "Option::is_none")]
        kind: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        from_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
    }
    let body = Body {
        status: filter.statuses.iter().map(|s| s.code()).collect(),
        kind: filter.kind.map(|k| k.code()),
        from_date: filter.from_date.as_deref(),
        to_date: filter.to_date.as_deref(),
        page: filter.page,
        size: filter.size,
    };
    post(
        Host::Api,
        "/v1/account/refund/list",
        true,
        &body,
        Box::new(api_page),
    )
}

/// `POST /v1/report/checkout`, as
/// [`Client::settlements`](crate::Client::settlements).
pub fn settlements(
    filter: &SettlementFilter,
) -> Result<Call<Page<Settlement>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        from_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        #[serde(skip_serializing_if = "Vec::is_empty")]
        sub_merchants: Vec<SubMerchantBody<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        transaction_track_id: Option<u64>,
        verbose: bool,
    }
    if let Some(t) = filter.transaction_track_id {
        long(t)?;
    }
    let body = Body {
        from_date: filter.from_date.as_deref(),
        to_date: filter.to_date.as_deref(),
        page: filter.page,
        size: filter.size,
        sub_merchants: filter.sub_merchants.iter().map(sub_merchant).collect(),
        transaction_track_id: filter.transaction_track_id,
        verbose: filter.verbose,
    };
    post(
        Host::Api,
        "/v1/report/checkout",
        true,
        &body,
        Box::new(api_page),
    )
}

/// `POST /v1/report/checkout/queue`, as
/// [`Client::settlement_queue`](crate::Client::settlement_queue): queued
/// settlements, to `sub_merchants` only if any are given.
pub fn settlement_queue(
    sub_merchants: &[SubMerchantRef],
    verbose: bool,
) -> Result<Call<Vec<QueuedSettlement>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Vec::is_empty")]
        sub_merchants: Vec<SubMerchantBody<'a>>,
        verbose: bool,
    }
    let body = Body {
        sub_merchants: sub_merchants.iter().map(sub_merchant).collect(),
        verbose,
    };
    post(
        Host::Api,
        "/v1/report/checkout/queue",
        true,
        &body,
        Box::new(|s, b| Ok(api_page(s, b)?.items)),
    )
}

/// `POST /v1/report/checkout/inquire`, as
/// [`Client::settlement_inquiry`](crate::Client::settlement_inquiry): a
/// settlement from wallet `wallet_id`.
pub fn settlement_inquiry(
    wallet_id: u64,
    query: &SettlementQuery,
) -> Result<Call<SettlementInquiry>, Error> {
    let mut body = serde_json::json!({ "walletId": wallet_id.to_string() });
    let (k, v) = match query {
        SettlementQuery::RequestId(v) => ("checkoutRequestId", v),
        SettlementQuery::UniqueCode(v) => ("uniqueCode", v),
    };
    body[k] = v.as_str().into();
    post(
        Host::Api,
        "/v1/report/checkout/inquire",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `POST /v1/gateway/report/transaction`, as
/// [`Client::transactions`](crate::Client::transactions).
pub fn transactions(
    filter: &TransactionFilter,
) -> Result<Call<Page<Transaction>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        merchant_id: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        from_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        to_date: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
        verbose: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        track_id: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        status: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        order_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        mobile: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        amount: Option<u64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        card_number: Option<&'a str>,
    }
    long(filter.track_id.unwrap_or(0))?;
    long(filter.amount.unwrap_or(0))?;
    let body = Body {
        merchant_id: filter.merchant.as_str(),
        from_date: filter.from_date.as_deref(),
        to_date: filter.to_date.as_deref(),
        page: filter.page,
        size: filter.size,
        verbose: filter.verbose,
        track_id: filter.track_id,
        status: filter.status.map(|s| s.code()),
        order_id: filter.order_id.as_deref(),
        mobile: filter.mobile.as_deref(),
        amount: filter.amount,
        card_number: filter.card_number.as_deref(),
    };
    post(
        Host::Api,
        "/v1/gateway/report/transaction",
        true,
        &body,
        Box::new(api_page),
    )
}

/// `POST /v1/subMerchant/create`, as
/// [`Client::create_sub_merchant`](crate::Client::create_sub_merchant).
pub fn create_sub_merchant(
    new: &NewSubMerchant,
) -> Result<Call<SubMerchant>, Error> {
    iban(&new.bank_account)?;
    if new.name.trim().is_empty() {
        return Err(Error::InvalidArgument("sub-merchant name is empty"));
    }
    https(new.callback_url.as_deref())?;
    let body = SubMerchantChange {
        id: None,
        bank_account: Some(&new.bank_account),
        name: Some(&new.name),
        callback_url: new.callback_url.as_deref(),
    };
    post(
        Host::Api,
        "/v1/subMerchant/create",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `POST /v1/subMerchant/list`, as
/// [`Client::sub_merchants`](crate::Client::sub_merchants): every
/// sub-merchant, or only the one `filter` names.
pub fn sub_merchants(
    filter: Option<&SubMerchantRef>,
    page: Option<u32>,
    size: Option<u32>,
) -> Result<Call<Page<SubMerchant>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        sub_merchant: Option<SubMerchantBody<'a>>,
        #[serde(skip_serializing_if = "Option::is_none")]
        page: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        size: Option<u32>,
    }
    let body = Body {
        sub_merchant: filter.map(sub_merchant),
        page,
        size,
    };
    post(
        Host::Api,
        "/v1/subMerchant/list",
        true,
        &body,
        Box::new(api_page),
    )
}

/// `POST /v1/subMerchant/edit`, as
/// [`Client::edit_sub_merchant`](crate::Client::edit_sub_merchant).
pub fn edit_sub_merchant(
    edit: &SubMerchantEdit,
) -> Result<Call<SubMerchant>, Error> {
    if edit.bank_account.is_none() && edit.name.is_none() {
        return Err(Error::InvalidArgument("an edit needs a new IBAN or name"));
    }
    if let Some(i) = &edit.bank_account {
        iban(i)?;
    }
    https(edit.callback_url.as_deref())?;
    let body = SubMerchantChange {
        id: Some(&edit.id),
        bank_account: edit.bank_account.as_deref(),
        name: edit.name.as_deref(),
        callback_url: edit.callback_url.as_deref(),
    };
    post(
        Host::Api,
        "/v1/subMerchant/edit",
        true,
        &body,
        Box::new(api_data),
    )
}

// ---- Corporate banking. ----

/// `POST /ebank/v1/account/checkout/create/`, as
/// [`Client::transfer`](crate::Client::transfer).
///
/// Refused before sending: an amount beyond Zibal's `long`, an IBAN that
/// isn't `IR` and 24 digits, and a delay outside -1 to 10,080 minutes.
pub fn transfer(req: &TransferRequest) -> Result<Call<Transfer>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        amount: u64,
        iban: &'a str,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_number: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        reason_code: Option<i64>,
        #[serde(skip_serializing_if = "Option::is_none")]
        delay: Option<i32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        unique_code: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        description: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        payment_number: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        callback_url: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        split: Option<bool>,
    }
    long(req.amount)?;
    iban(&req.iban)?;
    if req
        .delay_minutes
        .is_some_and(|d| !(-1..=10_080).contains(&d))
    {
        return Err(Error::InvalidArgument(
            "delay must be -1 to 10080 minutes",
        ));
    }
    let (account_id, account_number) = account_fields(req.account.as_ref());
    let body = Body {
        amount: req.amount,
        iban: &req.iban,
        account_id,
        account_number,
        reason_code: req.reason.map(|r| r.code()),
        delay: req.delay_minutes,
        unique_code: req.unique_code.as_deref(),
        description: req.description.as_deref(),
        payment_number: req.payment_number.as_deref(),
        callback_url: req.callback_url.as_deref(),
        split: req.split,
    };
    post(
        Host::Api,
        "/ebank/v1/account/checkout/create/",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `GET /ebank/v1/account/checkout/inquire/`, as
/// [`Client::transfer_inquiry`](crate::Client::transfer_inquiry): looks
/// among one account's transfers if `account_number` is given.
pub fn transfer_inquiry(
    query: &TransferQuery,
    account_number: Option<&str>,
) -> Call<Transfer> {
    let mut q = vec![match query {
        TransferQuery::UniqueCode(c) => ("uniqueCode", c.clone()),
        TransferQuery::TrackerId(t) => ("trackerId", t.clone()),
    }];
    if let Some(n) = account_number {
        q.push(("accountNumber", n.to_owned()));
    }
    get("/ebank/v1/account/checkout/inquire/", q, Box::new(api_data))
}

/// `GET /ebank/v1/account/checkout/list/`, as
/// [`Client::transfers`](crate::Client::transfers).
pub fn transfers(filter: &TransferFilter) -> Call<Page<Transfer>> {
    let mut q = vec![
        account_param(&filter.account),
        ("fromDate", filter.from_date.clone()),
        ("toDate", filter.to_date.clone()),
    ];
    push(&mut q, "status", filter.status.map(|s| s.code()));
    push(&mut q, "size", filter.size);
    push(&mut q, "page", filter.page);
    get("/ebank/v1/account/checkout/list/", q, Box::new(api_page))
}

/// `POST /ebank/v1/account/checkout/cancel/`, as
/// [`Client::cancel_transfers`](crate::Client::cancel_transfers): the
/// transfer parts `ids`, from `account`.
pub fn cancel_transfers(
    account: &AccountRef,
    ids: &[String],
) -> Result<Call<Cancellation>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        account_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_number: Option<&'a str>,
        checkout_ids: &'a [String],
    }
    if ids.is_empty() {
        return Err(Error::InvalidArgument("no transfers to cancel"));
    }
    let (account_id, account_number) = account_fields(Some(account));
    let body = Body {
        account_id,
        account_number,
        checkout_ids: ids,
    };
    post(
        Host::Api,
        "/ebank/v1/account/checkout/cancel/",
        true,
        &body,
        Box::new(api_data),
    )
}

/// `GET /ebank/v1/account/statement/list/`, as
/// [`Client::statement`](crate::Client::statement).
pub fn statement(filter: &StatementFilter) -> Call<Page<StatementEntry>> {
    let mut q = vec![
        account_param(&filter.account),
        ("fromDate", filter.from_date.clone()),
        ("toDate", filter.to_date.clone()),
    ];
    if filter.update {
        q.push(("update", "true".to_owned()));
    }
    push(&mut q, "size", filter.size);
    push(&mut q, "page", filter.page);
    get("/ebank/v1/account/statement/list/", q, Box::new(api_page))
}

/// `GET /ebank/v1/account/balance/`, as
/// [`Client::balance`](crate::Client::balance): fetched from the bank
/// afresh if `update`.
pub fn balance(account: &AccountRef, update: bool) -> Call<Balance> {
    let mut q = vec![account_param(account)];
    if update {
        q.push(("update", "true".to_owned()));
    }
    get("/ebank/v1/account/balance/", q, Box::new(bare))
}

/// `GET /ebank/v1/account/list/`, as
/// [`Client::accounts`](crate::Client::accounts): the active accounts, the
/// inactive ones, or all if `active` is `None`.
pub fn accounts(active: Option<bool>) -> Call<Vec<Account>> {
    let mut q = Vec::new();
    push(&mut q, "activeAccounts", active);
    let decode = |status: u16, body: &[u8]| {
        let h = head(status, body)?;
        if !ok(status) || h.result.is_some_and(|r| r != 1) {
            return Err(refused(status, h));
        }
        let p: PageBody<Account> = payload(status, body)?;
        Ok(p.data)
    };
    get("/ebank/v1/account/list/", q, Box::new(decode))
}

/// `GET /ebank/v1/account/identified-payment/list/`, as
/// [`Client::deposits`](crate::Client::deposits).
pub fn deposits(filter: &DepositFilter) -> Call<Page<Deposit>> {
    let mut q = vec![
        account_param(&filter.account),
        ("fromDate", filter.from_date.clone()),
        ("toDate", filter.to_date.clone()),
    ];
    push(&mut q, "status", filter.status.map(|s| s.code()));
    push(&mut q, "size", filter.size);
    push(&mut q, "page", filter.page);
    get(
        "/ebank/v1/account/identified-payment/list/",
        q,
        Box::new(api_page),
    )
}

/// `POST /ebank/v1/account/identified-payment/change-status/`, as
/// [`Client::decide_deposit`](crate::Client::decide_deposit).  Returns the
/// tracker id of the return to the depositor, if Zibal gave one.
pub fn decide_deposit(
    account: &AccountRef,
    transaction_id: &str,
    decision: Decision,
) -> Result<Call<Option<String>>, Error> {
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct Body<'a> {
        #[serde(skip_serializing_if = "Option::is_none")]
        account_id: Option<&'a str>,
        #[serde(skip_serializing_if = "Option::is_none")]
        account_number: Option<&'a str>,
        transaction_id: &'a str,
        status: u8,
    }
    #[derive(Deserialize, Default)]
    #[serde(rename_all = "camelCase", default)]
    struct Data {
        #[serde(deserialize_with = "opt_text")]
        refund_request_tracker_id: Option<String>,
    }
    #[derive(Deserialize)]
    struct Answer {
        data: Option<Data>,
    }
    let (account_id, account_number) = account_fields(Some(account));
    let body = Body {
        account_id,
        account_number,
        transaction_id,
        status: decision.code(),
    };
    let decode = |status: u16, body: &[u8]| {
        let h = head(status, body)?;
        if !ok(status) || h.success != Some(true) {
            return Err(refused(status, h));
        }
        let a: Answer = payload(status, body)?;
        Ok(a.data.and_then(|d| d.refund_request_tracker_id))
    };
    post(
        Host::Api,
        "/ebank/v1/account/identified-payment/change-status/",
        true,
        &body,
        Box::new(decode),
    )
}

/// `GET /ebank/v1/account/identified-payment/inquire/`, as
/// [`Client::deposit_inquiry`](crate::Client::deposit_inquiry).
pub fn deposit_inquiry(
    account: &AccountRef,
    transaction_id: &str,
) -> Call<Vec<Deposit>> {
    let q = vec![
        account_param(account),
        ("transactionId", transaction_id.to_owned()),
    ];
    get(
        "/ebank/v1/account/identified-payment/inquire/",
        q,
        Box::new(|s, b| Ok(api_page(s, b)?.items)),
    )
}

// ---- Enquiries. ----

/// `POST /v1/facility/ibanInquiry`: the holder of `iban`, with first and
/// last names apart if `separated`, as
/// [`Client::iban_inquiry`](crate::Client::iban_inquiry).
pub fn iban_inquiry(
    account_iban: &str,
    separated: bool,
) -> Result<Call<AccountOwner>, Error> {
    let mut body = serde_json::json!({ "IBAN": iban(account_iban)? });
    if separated {
        body["separated"] = true.into();
    }
    enquiry("/v1/facility/ibanInquiry", &body, Box::new(api_data))
}

/// `POST /v1/facility/nationalIdentityInquiry`: the person with this
/// national code and birth date (Persian calendar, `1374/11/23`), and
/// their gender if `gender`, as
/// [`Client::national_identity`](crate::Client::national_identity).
pub fn national_identity(
    national_code: &str,
    birth_date: &str,
    gender: bool,
) -> Result<Call<Identity>, Error> {
    let mut body = serde_json::json!({
        "nationalCode": national(national_code)?,
        "birthDate": birth_date,
    });
    if gender {
        body["genderInquiry"] = true.into();
    }
    enquiry(
        "/v1/facility/nationalIdentityInquiry",
        &body,
        Box::new(api_data),
    )
}

/// `POST /v1/facility/cardToIban`: the IBAN and holder of a card, as
/// [`Client::card_to_iban`](crate::Client::card_to_iban).
pub fn card_to_iban(card_number: &str) -> Result<Call<AccountOwner>, Error> {
    let body = serde_json::json!({ "cardNumber": card(card_number)? });
    enquiry("/v1/facility/cardToIban", &body, Box::new(api_data))
}

/// `POST /v1/facility/cardInquiry`: the holder of a card, as
/// [`Client::card_inquiry`](crate::Client::card_inquiry).
pub fn card_inquiry(card_number: &str) -> Result<Call<AccountOwner>, Error> {
    let body = serde_json::json!({ "cardNumber": card(card_number)? });
    enquiry("/v1/facility/cardInquiry", &body, Box::new(api_data))
}

/// `POST /v1/facility/cardToAccount`: the account number and holder of a
/// card, as [`Client::card_to_account`](crate::Client::card_to_account).
pub fn card_to_account(card_number: &str) -> Result<Call<AccountOwner>, Error> {
    let body = serde_json::json!({ "cardNumber": card(card_number)? });
    enquiry("/v1/facility/cardToAccount", &body, Box::new(api_data))
}

/// `POST /v1/facility/accountToIban`: the IBAN of account `account` at the
/// bank with code `bank_code` (three digits; see
/// [`bank_code`](crate::facility::bank_code)), as
/// [`Client::account_to_iban`](crate::Client::account_to_iban).
pub fn account_to_iban(
    account: &str,
    bank_code: &str,
) -> Result<Call<String>, Error> {
    #[derive(Deserialize)]
    struct Data {
        #[serde(
            rename = "IBAN",
            alias = "iban",
            default,
            deserialize_with = "opt_text"
        )]
        iban: Option<String>,
    }
    if account.trim().is_empty() {
        return Err(Error::InvalidArgument("account number is empty"));
    }
    if !digits(bank_code, 3) {
        return Err(Error::InvalidArgument("bank code must be three digits"));
    }
    let body = serde_json::json!({
        "bankAccount": account,
        "bankCode": bank_code,
    });
    let decode = |status: u16, body: &[u8]| {
        let d: Data = api_data(status, body)?;
        d.iban.ok_or(Error::UnexpectedValue {
            status,
            what: "no IBAN with result 1",
        })
    };
    enquiry("/v1/facility/accountToIban", &body, Box::new(decode))
}

/// `POST /v1/facility/postalCodeInquiry`: the address at a postal code,
/// as [`Client::postal_code`](crate::Client::postal_code).
pub fn postal_code(code: &str) -> Result<Call<Address>, Error> {
    #[derive(Deserialize)]
    struct Data {
        address: Option<Address>,
    }
    if code.trim().is_empty() {
        return Err(Error::InvalidArgument("postal code is empty"));
    }
    let decode = |status: u16, body: &[u8]| {
        let d: Data = api_data(status, body)?;
        d.address.ok_or(Error::UnexpectedValue {
            status,
            what: "no address with result 1",
        })
    };
    enquiry(
        "/v1/facility/postalCodeInquiry",
        &serde_json::json!({ "postalCode": code }),
        Box::new(decode),
    )
}

/// `POST /v1/facility/shahkarInquiry`: whether the mobile number belongs
/// to the national code, as [`Client::shahkar`](crate::Client::shahkar).
pub fn shahkar(mobile: &str, national_code: &str) -> Result<Call<bool>, Error> {
    if mobile.trim().is_empty() {
        return Err(Error::InvalidArgument("mobile number is empty"));
    }
    let body = serde_json::json!({
        "mobile": mobile,
        "nationalCode": national(national_code)?,
    });
    enquiry("/v1/facility/shahkarInquiry", &body, Box::new(matched))
}

/// `POST /v1/facility/checkCardWithName`: whether the card belongs to the
/// person with this full name, as
/// [`Client::check_card_with_name`](crate::Client::check_card_with_name).
pub fn check_card_with_name(
    card_number: &str,
    name: &str,
) -> Result<Call<bool>, Error> {
    if name.trim().is_empty() {
        return Err(Error::InvalidArgument("name is empty"));
    }
    let body = serde_json::json!({
        "cardNumber": card(card_number)?,
        "name": name,
    });
    enquiry("/v1/facility/checkCardWithName", &body, Box::new(matched))
}

/// `POST /v1/facility/checkCardWithNationalCode`: whether the card
/// belongs to the national code, as
/// [`Client::check_card_with_national_code`](crate::Client::check_card_with_national_code).
/// The guide warns that the birth date is required but not checked.
pub fn check_card_with_national_code(
    national_code: &str,
    birth_date: &str,
    card_number: &str,
) -> Result<Call<bool>, Error> {
    let body = serde_json::json!({
        "nationalCode": national(national_code)?,
        "birthDate": birth_date,
        "cardNumber": card(card_number)?,
    });
    enquiry(
        "/v1/facility/checkCardWithNationalCode",
        &body,
        Box::new(matched),
    )
}

/// `POST /v1/facility/checkIbanWithNationalCode`: whether the IBAN
/// belongs to the national code, as
/// [`Client::check_iban_with_national_code`](crate::Client::check_iban_with_national_code).
/// The guide warns that the birth date is required but not checked.
pub fn check_iban_with_national_code(
    national_code: &str,
    birth_date: &str,
    account_iban: &str,
) -> Result<Call<bool>, Error> {
    let body = serde_json::json!({
        "nationalCode": national(national_code)?,
        "birthDate": birth_date,
        "IBAN": iban(account_iban)?,
    });
    enquiry(
        "/v1/facility/checkIbanWithNationalCode",
        &body,
        Box::new(matched),
    )
}

/// `POST /v1/facility/nationalCardImage`: the photo on the national card
/// of this national code and birth date, in Base64, as
/// [`Client::national_card_image`](crate::Client::national_card_image).
pub fn national_card_image(
    national_code: &str,
    birth_date: &str,
) -> Result<Call<String>, Error> {
    #[derive(Deserialize)]
    struct Data {
        #[serde(default, deserialize_with = "opt_text")]
        image: Option<String>,
    }
    let body = serde_json::json!({
        "nationalCode": national(national_code)?,
        "birthDate": birth_date,
    });
    let decode = |status: u16, body: &[u8]| {
        let d: Data = api_data(status, body)?;
        d.image.ok_or(Error::UnexpectedValue {
            status,
            what: "no image with result 1",
        })
    };
    enquiry("/v1/facility/nationalCardImage", &body, Box::new(decode))
}

/// `POST /v1/facility/nationalCardOcr`: reads a national card from a
/// photo of its front, its back, or both, as
/// [`Client::national_card_ocr`](crate::Client::national_card_ocr).  The
/// body is a `multipart/form-data` form.
pub fn national_card_ocr(
    front: Option<&Image>,
    back: Option<&Image>,
) -> Result<Call<NationalCard>, Error> {
    let mut parts = Vec::new();
    if let Some(b) = back {
        parts.push(("nationalCardBack", b));
    }
    if let Some(f) = front {
        parts.push(("nationalCardFront", f));
    }
    if parts.is_empty() {
        return Err(Error::InvalidArgument("no side of the card to read"));
    }
    let (content_type, body) = form(&parts);
    Ok(Call {
        host: Host::Api,
        method: Method::Post,
        path: "/v1/facility/nationalCardOcr",
        query: Vec::new(),
        body: Some((content_type, body)),
        token: true,
        decode: Box::new(api_data),
    })
}

/// `POST /v1/facility/persianToFinglish`: a Persian name in Latin
/// letters, as
/// [`Client::persian_to_finglish`](crate::Client::persian_to_finglish).
pub fn persian_to_finglish(text: &str) -> Result<Call<String>, Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Data {
        #[serde(default, deserialize_with = "opt_text")]
        finglish_text: Option<String>,
    }
    if text.trim().is_empty() {
        return Err(Error::InvalidArgument("text is empty"));
    }
    let decode = |status: u16, body: &[u8]| {
        let d: Data = api_data(status, body)?;
        d.finglish_text.ok_or(Error::UnexpectedValue {
            status,
            what: "no text with result 1",
        })
    };
    enquiry(
        "/v1/facility/persianToFinglish",
        &serde_json::json!({ "persianText": text }),
        Box::new(decode),
    )
}

fn enquiry<Resp>(
    path: &'static str,
    body: &serde_json::Value,
    decode: Decoder<Resp>,
) -> Result<Call<Resp>, Error> {
    post(Host::Api, path, true, body, decode)
}

/// A match enquiry's answer: `data.matched`, which must be there.
fn matched(status: u16, body: &[u8]) -> Result<bool, Error> {
    #[derive(Deserialize)]
    struct Data {
        #[serde(default, deserialize_with = "opt_flag")]
        matched: Option<bool>,
    }
    let d: Data = api_data(status, body)?;
    d.matched.ok_or(Error::UnexpectedValue {
        status,
        what: "no match result with result 1",
    })
}

/// Encodes a `multipart/form-data` form of files, under a boundary none
/// of them contains.  Returns the content type and the body.
fn form(parts: &[(&str, &Image)]) -> (String, Vec<u8>) {
    let boundary = (0u64..)
        .map(|n| format!("zibal-form-{n:016x}"))
        .find(|b| !parts.iter().any(|(_, i)| contains(i.bytes(), b.as_bytes())))
        .unwrap_or_default();
    let mut body = Vec::new();
    for (name, image) in parts {
        body.extend_from_slice(
            format!(
                "--{boundary}\r\nContent-Disposition: form-data; \
                 name=\"{name}\"; filename=\"{}\"\r\n\
                 Content-Type: {}\r\n\r\n",
                image.file_name(),
                image.content_type()
            )
            .as_bytes(),
        );
        body.extend_from_slice(image.bytes());
        body.extend_from_slice(b"\r\n");
    }
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    (format!("multipart/form-data; boundary={boundary}"), body)
}

fn contains(haystack: &[u8], needle: &[u8]) -> bool {
    haystack.windows(needle.len()).any(|w| w == needle)
}

/// Refuses a national code that isn't ten digits.
fn national(code: &str) -> Result<&str, Error> {
    if !digits(code, 10) {
        return Err(Error::InvalidArgument("national code must be ten digits"));
    }
    Ok(code)
}

/// Refuses a card number that isn't 16 digits.
fn card(number: &str) -> Result<&str, Error> {
    if !digits(number, 16) {
        return Err(Error::InvalidArgument("card number must be 16 digits"));
    }
    Ok(number)
}

// ---- Encoding. ----

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RequestBody<'a> {
    merchant: &'a str,
    amount: u64,
    callback_url: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    description: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    order_id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    mobile: Option<&'a str>,
    #[serde(skip_serializing_if = "<[_]>::is_empty")]
    allowed_cards: &'a [String],
    #[serde(skip_serializing_if = "Option::is_none")]
    national_code: Option<&'a str>,
    #[serde(skip_serializing_if = "is_false")]
    check_mobile_with_card: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    percent_mode: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    fee_mode: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    multiplexing_infos: Option<Vec<ShareBody<'a>>>,
    #[serde(skip_serializing_if = "is_false")]
    apsp: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ShareBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    bank_account: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    sub_merchant_id: Option<&'a str>,
    amount: u64,
    #[serde(skip_serializing_if = "is_false")]
    wage_payer: bool,
}

fn is_false(b: &bool) -> bool {
    !b
}

fn request_body<'a>(
    merchant: &'a Merchant,
    req: &'a PaymentRequest,
) -> Result<RequestBody<'a>, Error> {
    long(req.amount)?;
    if req.callback_url.trim().is_empty() {
        return Err(Error::InvalidArgument("callback URL is empty"));
    }
    if req.callback_url.chars().count() > 5000 {
        return Err(Error::InvalidArgument(
            "callback URL is over 5000 characters",
        ));
    }
    if let Some(c) = &req.national_code
        && !digits(c, 10)
    {
        return Err(Error::InvalidArgument("national code must be ten digits"));
    }
    if !req.allowed_cards.iter().all(|c| digits(c, 16)) {
        return Err(Error::InvalidArgument("allowed cards must be 16 digits"));
    }
    if req.polpay {
        if req.mobile.as_deref().is_none_or(|m| m.trim().is_empty()) {
            return Err(Error::InvalidArgument("PolPay needs a mobile number"));
        }
        if req.multiplexing.is_some() {
            return Err(Error::InvalidArgument("PolPay can't be split"));
        }
        if req.fee == Some(Fee::FromPayment) {
            return Err(Error::InvalidArgument(
                "PolPay takes its fee from the wallet",
            ));
        }
    }
    let (percent_mode, shares) = match &req.multiplexing {
        None => (None, None),
        Some(m) => {
            let mut rows = Vec::with_capacity(m.shares.len());
            let mut sum = 0u64;
            for s in &m.shares {
                let (bank_account, sub_merchant_id) = match &s.payee {
                    Payee::Iban(i) => (Some(iban(i)?), None),
                    Payee::SubMerchant(id) => (None, Some(id.as_str())),
                    Payee::Main => (None, Some("self")),
                };
                long(s.value)?;
                sum = sum.saturating_add(s.value);
                rows.push(ShareBody {
                    bank_account,
                    sub_merchant_id,
                    amount: s.value,
                    wage_payer: s.pays_fee,
                });
            }
            if m.split == Split::Amount && sum != req.amount {
                return Err(Error::InvalidArgument(
                    "amount shares must add up to the amount",
                ));
            }
            let mode = match m.split {
                Split::Amount => 0,
                Split::Percentage => 1,
            };
            (Some(mode), Some(rows))
        }
    };
    Ok(RequestBody {
        merchant: merchant.as_str(),
        amount: req.amount,
        callback_url: &req.callback_url,
        description: req.description.as_deref(),
        order_id: req.order_id.as_deref(),
        mobile: req.mobile.as_deref(),
        allowed_cards: &req.allowed_cards,
        national_code: req.national_code.as_deref(),
        check_mobile_with_card: req.check_mobile_with_card,
        percent_mode,
        fee_mode: req.fee.map(Fee::code),
        multiplexing_infos: shares,
        apsp: req.polpay,
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct TrackBody<'a> {
    merchant: &'a str,
    track_id: u64,
}

impl<'a> TrackBody<'a> {
    fn new(merchant: &'a Merchant, track_id: u64) -> Result<Self, Error> {
        Ok(TrackBody {
            merchant: merchant.as_str(),
            track_id: long(track_id)?,
        })
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SubMerchantBody<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bank_account: Option<&'a str>,
}

fn sub_merchant(r: &SubMerchantRef) -> SubMerchantBody<'_> {
    match r {
        SubMerchantRef::Id(id) => SubMerchantBody {
            id: Some(id),
            bank_account: None,
        },
        SubMerchantRef::Iban(i) => SubMerchantBody {
            id: None,
            bank_account: Some(i),
        },
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SubMerchantChange<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    id: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    bank_account: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    callback_url: Option<&'a str>,
}

fn account_fields(a: Option<&AccountRef>) -> (Option<&str>, Option<&str>) {
    match a {
        None => (None, None),
        Some(AccountRef::Id(id)) => (Some(id), None),
        Some(AccountRef::Number(n)) => (None, Some(n)),
    }
}

fn account_param(a: &AccountRef) -> (&'static str, String) {
    match a {
        AccountRef::Id(id) => ("accountId", id.clone()),
        AccountRef::Number(n) => ("accountNumber", n.clone()),
    }
}

fn push<T: ToString>(
    q: &mut Vec<(&'static str, String)>,
    key: &'static str,
    value: Option<T>,
) {
    if let Some(v) = value {
        q.push((key, v.to_string()));
    }
}

/// Refuses a number beyond Zibal's `long`.
fn long(n: u64) -> Result<u64, Error> {
    if n > LONG_MAX {
        return Err(Error::InvalidArgument("number too large"));
    }
    Ok(n)
}

fn digits(s: &str, n: usize) -> bool {
    s.len() == n && s.bytes().all(|b| b.is_ascii_digit())
}

/// Refuses an IBAN that isn't `IR` and 24 digits.
fn iban(s: &str) -> Result<&str, Error> {
    match s.strip_prefix("IR") {
        Some(d) if digits(d, 24) => Ok(s),
        _ => Err(Error::InvalidArgument("IBAN must be IR and 24 digits")),
    }
}

/// Refuses a callback URL that isn't `https`, as Zibal does for
/// sub-merchants.
fn https(url: Option<&str>) -> Result<(), Error> {
    match url {
        Some(u) if !u.starts_with("https://") => {
            Err(Error::InvalidArgument("callback URL must be https"))
        }
        _ => Ok(()),
    }
}

/// Percent-encodes a query component: everything but RFC 3986's
/// unreserved characters.
fn escape_into(out: &mut String, s: &str) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    for &b in s.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(b));
        } else {
            out.push('%');
            out.push(char::from(HEX[usize::from(b >> 4)]));
            out.push(char::from(HEX[usize::from(b & 15)]));
        }
    }
}

// ---- Decoding. ----

/// What every answer may carry.
#[derive(Deserialize)]
struct Head {
    #[serde(default, deserialize_with = "opt_int")]
    result: Option<i64>,
    #[serde(default, deserialize_with = "opt_text")]
    message: Option<String>,
    #[serde(default, deserialize_with = "opt_flag")]
    success: Option<bool>,
}

fn ok(status: u16) -> bool {
    (200..300).contains(&status)
}

/// Reads an answer's head.  A body that isn't a JSON object is a decode
/// error when the status says success, and a plain API error when it
/// doesn't.
fn head(status: u16, body: &[u8]) -> Result<Head, Error> {
    serde_json::from_slice(body).map_err(|source| {
        if ok(status) {
            Error::Decode { status, source }
        } else {
            Error::Api(ApiError {
                status,
                result: None,
                message: None,
            })
        }
    })
}

fn refused(status: u16, h: Head) -> Error {
    Error::Api(ApiError {
        status,
        result: h.result,
        message: h.message,
    })
}

fn payload<T: DeserializeOwned>(status: u16, body: &[u8]) -> Result<T, Error> {
    serde_json::from_slice(body)
        .map_err(|source| Error::Decode { status, source })
}

/// A payment request's answer: `result` 100 with a `trackId`.
fn track_id(status: u16, body: &[u8]) -> Result<u64, Error> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Answer {
        #[serde(default, deserialize_with = "opt_int")]
        track_id: Option<u64>,
    }
    let h = head(status, body)?;
    if !ok(status) || h.result != Some(100) {
        return Err(refused(status, h));
    }
    let a: Answer = payload(status, body)?;
    a.track_id.ok_or(Error::UnexpectedValue {
        status,
        what: "no trackId with result 100",
    })
}

/// A verify's answer: `result` 100, or 201 for verified before.
fn verified(status: u16, body: &[u8]) -> Result<Verified, Error> {
    let h = head(status, body)?;
    let verify_status = match h.result {
        _ if !ok(status) => None,
        Some(100) => Some(VerifyStatus::Verified),
        Some(201) => Some(VerifyStatus::AlreadyVerified),
        _ => None,
    };
    let Some(verify_status) = verify_status else {
        return Err(refused(status, h));
    };
    let mut v: Verified = payload(status, body)?;
    v.status = verify_status;
    Ok(v)
}

/// The `api.zibal.ir` rule: a 2xx status with `result` 1.
fn api_ok(status: u16, body: &[u8]) -> Result<(), Error> {
    let h = head(status, body)?;
    if !ok(status) || h.result != Some(1) {
        return Err(refused(status, h));
    }
    Ok(())
}

/// A successful answer's `data`, which must be there.
fn api_data<T: DeserializeOwned>(status: u16, body: &[u8]) -> Result<T, Error> {
    #[derive(Deserialize)]
    #[serde(bound = "T: DeserializeOwned")]
    struct Answer<T> {
        data: Option<T>,
    }
    api_ok(status, body)?;
    let a: Answer<T> = payload(status, body)?;
    a.data.ok_or(Error::UnexpectedValue {
        status,
        what: "no data with result 1",
    })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", bound = "T: DeserializeOwned")]
struct PageBody<T> {
    #[serde(default, deserialize_with = "list")]
    data: Vec<T>,
    #[serde(default, deserialize_with = "opt_int")]
    total: Option<u64>,
    #[serde(default, deserialize_with = "opt_flag")]
    has_more: Option<bool>,
    #[serde(default, deserialize_with = "opt_int")]
    sum: Option<u64>,
}

/// A successful answer's list, with whatever paging Zibal sent.
fn api_page<T: DeserializeOwned>(
    status: u16,
    body: &[u8],
) -> Result<Page<T>, Error> {
    api_ok(status, body)?;
    let p: PageBody<T> = payload(status, body)?;
    Ok(Page {
        items: p.data,
        total: p.total,
        has_more: p.has_more,
        sum: p.sum,
    })
}

/// An answer with no envelope: a 2xx status, and no `result` but 1.
fn bare<T: DeserializeOwned>(status: u16, body: &[u8]) -> Result<T, Error> {
    let h = head(status, body)?;
    if !ok(status) || h.result.is_some_and(|r| r != 1) {
        return Err(refused(status, h));
    }
    payload(status, body)
}

/// One entry or a list of them.
#[derive(Deserialize)]
#[serde(bound = "T: DeserializeOwned")]
struct OneOrMany<T>(#[serde(deserialize_with = "one_or_many")] Vec<T>);

fn one_or_many<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: DeserializeOwned,
{
    #[derive(Deserialize)]
    #[serde(untagged, bound = "T: DeserializeOwned")]
    enum Either<T> {
        Many(Vec<T>),
        One(T),
    }
    Ok(match Either::<T>::deserialize(d)? {
        Either::Many(v) => v,
        Either::One(t) => vec![t],
    })
}

fn refund_answer(status: u16, body: &[u8]) -> Result<RefundInquiry, Error> {
    #[derive(Deserialize)]
    struct Probe {
        reversed: Option<serde_json::Value>,
    }
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Data {
        Refunds(Vec<Refund>),
        Reversed(Reversal),
    }
    let h = head(status, body)?;
    if ok(status) && h.result.is_none() {
        let p: Probe = payload(status, body)?;
        if p.reversed.is_some() {
            return Ok(RefundInquiry::Reversed(payload(status, body)?));
        }
    }
    Ok(match api_data(status, body)? {
        Data::Refunds(r) => RefundInquiry::Refunds(r),
        Data::Reversed(r) => RefundInquiry::Reversed(r),
    })
}

#[cfg(test)]
mod tests {
    use serde_json::{Value, json};

    use super::*;
    use crate::ebank::{
        Decision, DepositStatus, TransferReason, TransferStatus,
    };
    use crate::gateway::{
        Multiplexing, PaymentStatus, PolPayRefundStatus, Share,
    };
    use crate::platform::RefundStatus;

    fn json_of<R>(call: &Call<R>) -> Value {
        serde_json::from_slice(call.body().unwrap()).unwrap()
    }

    fn api(r: Result<impl fmt::Debug, Error>) -> (u16, Option<i64>) {
        match r {
            Err(Error::Api(e)) => (e.status, e.result),
            other => panic!("{other:?}"),
        }
    }

    fn sandbox() -> Merchant {
        Merchant::sandbox()
    }

    #[test]
    fn the_least_request() {
        let req = PaymentRequest::new(160_000, "https://x.example/cb");
        let call = payment_request(&sandbox(), &req).unwrap();
        assert_eq!(call.host(), Host::Gateway);
        assert_eq!(call.method(), Method::Post);
        assert_eq!(call.target(), "/v1/request");
        assert!(!call.needs_token());
        assert_eq!(
            std::str::from_utf8(call.body().unwrap()).unwrap(),
            r#"{"merchant":"zibal","amount":160000,"#.to_owned()
                + r#""callbackUrl":"https://x.example/cb"}"#
        );
        assert!(!format!("{call:?}").contains("zibal\""));
    }

    #[test]
    fn every_field() {
        let mut req = PaymentRequest::new(3000, "https://zibal.ir/callback");
        req.description = Some("Hello World !".into());
        req.order_id = Some("231".into());
        req.mobile = Some("09123456789".into());
        req.allowed_cards = vec!["6037991122334455".into()];
        req.national_code = Some("0012345678".into());
        req.check_mobile_with_card = true;
        req.fee = Some(Fee::FromPayment);
        let mut fee_share =
            Share::new(Payee::SubMerchant("x48mBx".into()), 500);
        fee_share.pays_fee = true;
        req.multiplexing = Some(Multiplexing::new(
            Split::Amount,
            vec![
                Share::new(
                    Payee::Iban("IR540560004120002717448001".into()),
                    2000,
                ),
                fee_share,
                Share::new(Payee::Main, 500),
            ],
        ));
        let call = payment_request(&sandbox(), &req).unwrap();
        assert_eq!(
            json_of(&call),
            json!({
                "merchant": "zibal",
                "amount": 3000,
                "callbackUrl": "https://zibal.ir/callback",
                "description": "Hello World !",
                "orderId": "231",
                "mobile": "09123456789",
                "allowedCards": ["6037991122334455"],
                "nationalCode": "0012345678",
                "checkMobileWithCard": true,
                "percentMode": 0,
                "feeMode": 0,
                "multiplexingInfos": [
                    {"bankAccount": "IR540560004120002717448001",
                     "amount": 2000},
                    {"subMerchantId": "x48mBx", "amount": 500,
                     "wagePayer": true},
                    {"subMerchantId": "self", "amount": 500},
                ],
            })
        );

        req.multiplexing = Some(Multiplexing::new(
            Split::Percentage,
            vec![Share::new(Payee::Main, 100)],
        ));
        let got = json_of(&payment_request(&sandbox(), &req).unwrap());
        assert_eq!(got["percentMode"], 1);

        let call = lazy_payment_request(&sandbox(), &req).unwrap();
        assert_eq!(call.target(), "/request/lazy");
    }

    #[test]
    fn polpay() {
        let req = PaymentRequest::polpay(160_000, "https://x.example/", "0912");
        let call = payment_request(&sandbox(), &req).unwrap();
        let got = json_of(&call);
        assert_eq!(got["apsp"], true);
        assert_eq!(got["mobile"], "0912");
        assert!(got.get("feeMode").is_none());
        assert!(matches!(
            lazy_payment_request(&sandbox(), &req),
            Err(Error::InvalidArgument(_))
        ));
        let mut wallet = req.clone();
        wallet.fee = Some(Fee::FromWallet);
        assert_eq!(
            json_of(&payment_request(&sandbox(), &wallet).unwrap())["feeMode"],
            1
        );
    }

    #[test]
    fn refusals() {
        let base = PaymentRequest::new(1000, "https://x.example/");
        let cases: Vec<fn(&mut PaymentRequest)> = vec![
            |r| r.amount = LONG_MAX + 1,
            |r| r.callback_url = " ".into(),
            |r| r.callback_url = "h".repeat(5001),
            |r| r.national_code = Some("123456789".into()),
            |r| r.national_code = Some("012345678x".into()),
            |r| r.allowed_cards = vec!["603799112233445".into()],
            |r| {
                r.multiplexing = Some(Multiplexing::new(
                    Split::Amount,
                    vec![Share::new(Payee::Main, 999)],
                ))
            },
            |r| {
                r.multiplexing = Some(Multiplexing::new(
                    Split::Amount,
                    vec![Share::new(
                        Payee::Iban("IR54056000412000271744800".into()),
                        1000,
                    )],
                ))
            },
            |r| {
                r.multiplexing = Some(Multiplexing::new(
                    Split::Amount,
                    vec![
                        Share::new(Payee::Main, u64::MAX),
                        Share::new(Payee::Main, 1001),
                    ],
                ))
            },
            |r| r.polpay = true,
            |r| {
                r.polpay = true;
                r.mobile = Some("0912".into());
                r.fee = Some(Fee::FromPayment);
            },
            |r| {
                r.polpay = true;
                r.mobile = Some("0912".into());
                r.multiplexing = Some(Multiplexing::new(
                    Split::Amount,
                    vec![Share::new(Payee::Main, 1000)],
                ));
            },
        ];
        for (i, f) in cases.iter().enumerate() {
            let mut r = base.clone();
            f(&mut r);
            assert!(
                matches!(
                    payment_request(&sandbox(), &r),
                    Err(Error::InvalidArgument(_))
                ),
                "case {i}"
            );
        }
        let mut r = base.clone();
        r.amount = LONG_MAX;
        r.callback_url = "h".repeat(5000);
        assert!(payment_request(&sandbox(), &r).is_ok());
        assert!(verify(&sandbox(), LONG_MAX + 1).is_err());
    }

    #[test]
    fn track_bodies() {
        for (call, target) in [
            (
                verify(&sandbox(), 15_966_442_233_311).unwrap(),
                "/v1/verify",
            ),
            (
                lazy_verify(&sandbox(), 15_966_442_233_311).unwrap(),
                "/verify",
            ),
        ] {
            assert_eq!(call.target(), target);
            assert_eq!(
                json_of(&call),
                json!({"merchant": "zibal", "trackId": 15_966_442_233_311u64})
            );
        }
        let call = inquiry(&sandbox(), 1).unwrap();
        assert_eq!(call.target(), "/v1/inquiry");
        assert!(!call.needs_token());
    }

    #[test]
    fn request_answers() {
        let d = |status, body: &str| track_id(status, body.as_bytes());
        assert_eq!(
            d(
                200,
                r#"{"trackId":15966442233311,"result":100,"message":"success"}"#
            )
            .unwrap(),
            15_966_442_233_311
        );
        assert_eq!(d(200, r#"{"trackId":"9","result":"100"}"#).unwrap(), 9);
        assert_eq!(
            api(d(200, r#"{"result":102,"message":"x"}"#)),
            (200, Some(102))
        );
        // A failing status wins over a result of 100.
        assert_eq!(
            api(d(500, r#"{"trackId":1,"result":100}"#)),
            (500, Some(100))
        );
        assert_eq!(api(d(502, "<html>")), (502, None));
        assert!(matches!(
            d(200, "<html>"),
            Err(Error::Decode { status: 200, .. })
        ));
        assert!(matches!(
            d(200, r#"{"result":100}"#),
            Err(Error::UnexpectedValue { status: 200, .. })
        ));
    }

    #[test]
    fn verify_answers() {
        let v = verified(
            200,
            br#"{"paidAt":"2018-03-25T23:43:01.053000","amount":1600,
                 "result":100,"status":1,"refNumber":12312,
                 "description":"Hello World!","cardNumber":"62741****44",
                 "orderId":"2211","message":"success",
                 "multiplexingInfos":[{"amount":900,
                     "bankAccount":"IR540560004120002717448001"}]}"#,
        )
        .unwrap();
        assert_eq!(v.status, VerifyStatus::Verified);
        assert_eq!(v.payment_status, Some(PaymentStatus::Verified));
        assert!(v.matches(Some("2211"), 1600));
        assert_eq!(v.ref_number.as_deref(), Some("12312"));
        assert_eq!(v.card_number.as_deref(), Some("62741****44"));
        assert_eq!(v.shares[0].amount, Some(900));

        // PolPay's answer: a text reference and a masked IBAN.
        let p = verified(
            200,
            br#"{"result":100,"status":1,"amount":160000,
                 "refNumber":"TRX-1K2M3N4P-A7F3E9B2-C4D5",
                 "iban":"IR540560************448001"}"#,
        )
        .unwrap();
        assert_eq!(p.ref_number.as_deref(), Some("TRX-1K2M3N4P-A7F3E9B2-C4D5"));
        assert_eq!(p.iban.as_deref(), Some("IR540560************448001"));

        let again = verified(200, br#"{"result":201,"message":"x"}"#).unwrap();
        assert_eq!(again.status, VerifyStatus::AlreadyVerified);
        assert!(!again.matches(None, 0));

        for (status, body, code) in [
            (200, &br#"{"result":202}"#[..], Some(202)),
            (200, br#"{"result":-1}"#, Some(-1)),
            (200, br#"{}"#, None),
            (500, br#"{"result":100}"#, Some(100)),
        ] {
            assert_eq!(api(verified(status, body)), (status, code));
        }
        assert!(matches!(
            verified(200, br#"{"result":100,"amount":-5}"#),
            Err(Error::Decode { .. })
        ));
    }

    #[test]
    fn inquiry_answers() {
        let call = inquiry(&sandbox(), 1).unwrap();
        let p = call
            .decode(
                200,
                br#"{"message":"success","result":100,"refNumber":12312,
                     "paidAt":"2022-07-06T14:18:21.742000",
                     "verifiedAt":"2022-07-06T14:18:21.742000","status":1,
                     "amount":10000,"orderId":"231","description":"x",
                     "cardNumber":"62741****44","multiplexingInfos":[
                       {"bankAccount":"IR123412341234123412341234",
                        "amount":10000,"walletID":null}],
                     "wage":0,"createdAt":"2022-07-06T14:17:52.918000"}"#,
            )
            .unwrap();
        assert_eq!(p.status, Some(PaymentStatus::Verified));
        assert_eq!(p.wage, Some(0));
        assert_eq!(p.shares[0].wallet_id, None);
        assert_eq!(
            api(call.decode(200, br#"{"result":203}"#)),
            (200, Some(203))
        );
    }

    #[test]
    fn polpay_refunds() {
        let call = polpay_refund(15_966_442_233_311, Some(50_000)).unwrap();
        assert_eq!(
            (call.host(), call.target()),
            (Host::Gateway, "/v1/polpay/refund".into())
        );
        assert!(call.needs_token());
        assert_eq!(
            json_of(&call),
            json!({"trackId": 15_966_442_233_311u64, "amount": 50000})
        );
        assert_eq!(
            json_of(&polpay_refund(1, None).unwrap()),
            json!({"trackId": 1})
        );
        let r = call
            .decode(
                200,
                r#"{"result":1,"message":"موفق","data":{"refundId":1021,
                    "trackId":15966442233311,"amount":160000,"status":1,
                    "statusEn":"PAID","referenceId":"RFR-1",
                    "createdAt":"2026-12-01T10:41:52.918000",
                    "paidAt":null,"remaining":0}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(r.refund_id, Some(1021));
        assert_eq!(r.status, Some(PolPayRefundStatus::Paid));
        assert_eq!(r.paid_at, None);
        assert_eq!(r.remaining, Some(0));
        assert_eq!(
            api(call.decode(400, br#"{"result":5,"message":"x"}"#)),
            (400, Some(5))
        );

        let call = polpay_refund_inquiry(RefundQuery::Refund(1021)).unwrap();
        assert_eq!(json_of(&call), json!({"refundId": 1021}));
        let one = call
            .decode(200, br#"{"result":1,"data":{"refundId":1021,"status":0}}"#)
            .unwrap();
        assert_eq!(one.len(), 1);
        assert_eq!(one[0].status, Some(PolPayRefundStatus::Pending));
        let call = polpay_refund_inquiry(RefundQuery::Payment(7)).unwrap();
        assert_eq!(json_of(&call), json!({"trackId": 7}));
        let many = call
            .decode(
                200,
                br#"{"result":1,"data":[{"refundId":1},{"refundId":2}]}"#,
            )
            .unwrap();
        assert_eq!(many.len(), 2);
    }

    #[test]
    fn api_answers() {
        let call = wallets();
        assert_eq!((call.host(), call.method()), (Host::Api, Method::Get));
        assert!(call.needs_token() && call.body().is_none());
        let w = call
            .decode(
                200,
                r#"{"message":"موفق","result":1,"data":[{"name":"اصلی",
                    "withdrawableBalance":105000,"balance":185000,
                    "id":1010101}]}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(w[0].balance, Some(185_000));
        assert_eq!(
            api(call.decode(400, br#"{"result":3,"message":"x"}"#)),
            (400, Some(3))
        );
        assert_eq!(api(call.decode(200, br#"{"result":7}"#)), (200, Some(7)));

        let call = wallet_balance(1010101).unwrap();
        assert_eq!(json_of(&call), json!({"id": 1010101}));
        let one = br#"{"result":1,"data":[{"id":1010101,"balance":5}]}"#;
        assert_eq!(call.decode(200, one).unwrap().balance, Some(5));
        let other = br#"{"result":1,"data":[{"id":2,"balance":5}]}"#;
        assert!(matches!(
            call.decode(200, other),
            Err(Error::UnexpectedValue { .. })
        ));

        let call = create_sub_merchant(&NewSubMerchant::new(
            "IR120620000000246388553648",
            "x",
        ))
        .unwrap();
        assert!(matches!(
            call.decode(200, br#"{"result":1}"#),
            Err(Error::UnexpectedValue { .. })
        ));
    }

    #[test]
    fn platform_bodies() {
        let mut r =
            RefundRequest::new(2_808_993_485, "677b99b16f38030013011ed7");
        r.amount = Some(30_000);
        let call = refund(&r).unwrap();
        assert_eq!(call.target(), "/v1/account/refund");
        assert_eq!(
            json_of(&call),
            json!({"trackId": 2_808_993_485u64,
                   "accountId": "677b99b16f38030013011ed7",
                   "tryReverse": false, "amount": 30000})
        );
        let out = call
            .decode(
                200,
                br#"{"status":true,"result":1,"message":"x","data":{
                     "reversed":false,"remaining":49950000,"split":[
                     {"wageAmount":0,"amount":30000,
                      "predictedTime":"2025-05-13T10:45:00.898717",
                      "refundId":"184787"}]}}"#,
            )
            .unwrap();
        assert_eq!(out.reversed, Some(false));
        assert_eq!(out.parts[0].refund_id.as_deref(), Some("184787"));
        r.card_number = Some("6037".into());
        assert!(refund(&r).is_err());

        let f = RefundFilter {
            statuses: vec![RefundStatus::Pending, RefundStatus::Failed],
            kind: Some(crate::platform::RefundKind::CorporateBanking),
            page: Some(1),
            ..RefundFilter::default()
        };
        assert_eq!(
            json_of(&refunds(&f).unwrap()),
            json!({"status": [0, 3], "type": 4, "page": 1})
        );

        let f = SettlementFilter {
            sub_merchants: vec![
                SubMerchantRef::Id("sjUEMh".into()),
                SubMerchantRef::Iban("IR110011001100110011001100".into()),
            ],
            to_date: Some("1547079300000".into()),
            verbose: true,
            ..SettlementFilter::default()
        };
        assert_eq!(
            json_of(&settlements(&f).unwrap()),
            json!({"toDate": "1547079300000", "verbose": true,
                   "subMerchants": [{"id": "sjUEMh"},
                       {"bankAccount": "IR110011001100110011001100"}]})
        );
        assert_eq!(
            json_of(&settlement_queue(&[], false).unwrap()),
            json!({"verbose": false})
        );
        assert_eq!(
            json_of(
                &settlement_inquiry(
                    1234,
                    &SettlementQuery::RequestId("1".into())
                )
                .unwrap()
            ),
            json!({"walletId": "1234", "checkoutRequestId": "1"})
        );

        let mut t = TransactionFilter::new(
            Merchant::new("5b86d252f92ea1048015ae35").unwrap(),
        );
        t.status = Some(PaymentStatus::Unverified);
        t.size = Some(10);
        let call = transactions(&t).unwrap();
        assert_eq!(
            json_of(&call),
            json!({"merchantId": "5b86d252f92ea1048015ae35", "size": 10,
                   "verbose": false, "status": 2})
        );
        let p = call
            .decode(
                200,
                br#"{"total":1,"result":1,"sum":1000000,"message":"x",
                     "data":[{"amount":1000000,"trackId":3719987,
                     "orderId":"","status":1,
                     "paidAt":"2019-04-18T18:28:39.342000",
                     "refNumber":"12355070545"}]}"#,
            )
            .unwrap();
        assert_eq!(
            (p.total, p.sum, p.has_more),
            (Some(1), Some(1_000_000), None)
        );
        assert_eq!(p.items[0].order_id, None);
    }

    #[test]
    fn refund_inquiries() {
        let call = refund_inquiry(RefundQuery::Payment(3_038_512_507)).unwrap();
        assert_eq!(
            json_of(&call),
            json!({"transactionTrackId": 3_038_512_507u64})
        );
        let got = call
            .decode(
                200,
                br#"{"result":1,"data":[{"refundId":"188420","amount":30000,
                     "status":2,"statusEn":"PAID","wage":0,
                     "transactionDetail":{"type":"gateway","amount":806000,
                       "trackId":273650645,"status":15,"psp":"sadad"},
                     "checkoutDetail":{"amount":30000,
                       "subMerchant":{"bankAccount":"IR76","name":"x"},
                       "refNumber":"140403050622656531"}}]}"#,
            )
            .unwrap();
        let RefundInquiry::Refunds(r) = got else {
            panic!()
        };
        assert_eq!(r[0].status, Some(RefundStatus::Done));
        let t = r[0].transaction.as_ref().unwrap();
        assert_eq!(t.status, Some(PaymentStatus::Refunded));
        assert_eq!(t.psp.as_deref(), Some("sadad"));
        assert_eq!(r[0].settlement.as_ref().unwrap().amount, Some(30000));

        let rev = |body: &[u8]| match call.decode(200, body).unwrap() {
            RefundInquiry::Reversed(r) => r,
            other => panic!("{other:?}"),
        };
        let bare = br#"{"reversed":true,"reversedAt":"2025-05-26T12:51:03"}"#;
        assert_eq!(rev(bare).reversed, Some(true));
        let wrapped = br#"{"result":1,"data":{"reversed":true}}"#;
        assert_eq!(rev(wrapped).reversed, Some(true));
        assert!(matches!(
            call.decode(200, br#"{"result":1}"#),
            Err(Error::UnexpectedValue { .. })
        ));
    }

    #[test]
    fn sub_merchant_checks() {
        let iban = "IR120620000000246388553648";
        let mut n = NewSubMerchant::new(iban, "شرکت");
        n.callback_url = Some("https://x.example/sm".into());
        assert_eq!(
            json_of(&create_sub_merchant(&n).unwrap()),
            json!({"bankAccount": iban, "name": "شرکت",
                   "callbackUrl": "https://x.example/sm"})
        );
        n.callback_url = Some("http://x.example/sm".into());
        assert!(create_sub_merchant(&n).is_err());
        assert!(
            create_sub_merchant(&NewSubMerchant::new("IR12", "x")).is_err()
        );
        assert!(create_sub_merchant(&NewSubMerchant::new(iban, " ")).is_err());

        let mut e = SubMerchantEdit::new("TfZsw2");
        assert!(edit_sub_merchant(&e).is_err());
        e.name = Some("زیبال 2".into());
        assert_eq!(
            json_of(&edit_sub_merchant(&e).unwrap()),
            json!({"id": "TfZsw2", "name": "زیبال 2"})
        );
        assert_eq!(
            json_of(
                &sub_merchants(
                    Some(&SubMerchantRef::Iban(iban.into())),
                    None,
                    None
                )
                .unwrap()
            ),
            json!({"subMerchant": {"bankAccount": iban}})
        );
    }

    #[test]
    fn transfers_out() {
        let mut t = TransferRequest::new(10_000, "IR030170000005652765600012");
        t.account = Some(AccountRef::Id("acct".into()));
        t.reason = Some(TransferReason::Collateral);
        t.delay_minutes = Some(-1);
        t.unique_code = Some("12".into());
        t.split = Some(false);
        let call = transfer(&t).unwrap();
        assert_eq!(call.target(), "/ebank/v1/account/checkout/create/");
        assert_eq!(
            json_of(&call),
            json!({"amount": 10000, "iban": "IR030170000005652765600012",
                   "accountId": "acct", "reasonCode": 1, "delay": -1,
                   "uniqueCode": "12", "split": false})
        );
        let got = call
            .decode(
                200,
                r#"{"result":1,"message":"موفق","data":{"totalAmount":10000,
                    "destination":"IR03","destinationType":1,"totalWage":null,
                    "trackerId":"19","uniqueCode":"12","checkouts":[
                    {"amount":10000,"status":3,"wage":0,"refCode":"140333",
                     "transactionType":"paya","predictedSettledAt":null,
                     "id":"678f47e7348936b623de912b"}]}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(got.tracker_id.as_deref(), Some("19"));
        assert_eq!(got.parts[0].status, Some(TransferStatus::Succeeded));
        assert_eq!(api(call.decode(200, br#"{"result":48}"#)), (200, Some(48)));

        let cases: [fn(&mut TransferRequest); 5] = [
            |t| t.iban = "IR0301700000056527656000".into(),
            |t| t.iban = "DE030170000005652765600012".into(),
            |t| t.delay_minutes = Some(-2),
            |t| t.delay_minutes = Some(10_081),
            |t| t.amount = u64::MAX,
        ];
        for bad in cases {
            let mut t = t.clone();
            bad(&mut t);
            assert!(transfer(&t).is_err());
        }
        t.account = Some(AccountRef::Number("751-810".into()));
        let got = json_of(&transfer(&t).unwrap());
        assert_eq!(got["accountNumber"], "751-810");
        assert!(got.get("accountId").is_none());
    }

    #[test]
    fn ebank_queries() {
        let acct = AccountRef::Id("a b&c".into());
        let mut f = TransferFilter::new(
            acct.clone(),
            "2024-01-01T00:00:00.000Z",
            "2024-12-31T23:59:59.000Z",
        );
        f.status = Some(TransferStatus::Pending);
        f.size = Some(100);
        let call = transfers(&f);
        assert_eq!(call.method(), Method::Get);
        assert_eq!(
            call.target(),
            "/ebank/v1/account/checkout/list/?accountId=a%20b%26c\
             &fromDate=2024-01-01T00%3A00%3A00.000Z\
             &toDate=2024-12-31T23%3A59%3A59.000Z&status=0&size=100"
        );
        let p = call
            .decode(
                200,
                br#"{"result":1,"data":[{"trackerId":"1"}],"hasMore":true}"#,
            )
            .unwrap();
        assert_eq!((p.items.len(), p.has_more), (1, Some(true)));

        let call = transfer_inquiry(
            &TransferQuery::UniqueCode("12".into()),
            Some("n"),
        );
        assert_eq!(
            call.target(),
            "/ebank/v1/account/checkout/inquire/?uniqueCode=12&accountNumber=n"
        );
        let mut s =
            StatementFilter::new(AccountRef::Number("1".into()), "a", "b");
        s.update = true;
        assert_eq!(
            statement(&s).target(),
            "/ebank/v1/account/statement/list/?accountNumber=1\
             &fromDate=a&toDate=b&update=true"
        );
        let mut d = DepositFilter::new(acct.clone(), "a", "b");
        d.status = Some(DepositStatus::Refused);
        assert!(deposits(&d).target().ends_with("&status=3"));
        assert_eq!(
            deposit_inquiry(&AccountRef::Id("x".into()), "66235f").target(),
            "/ebank/v1/account/identified-payment/inquire/?accountId=x\
             &transactionId=66235f"
        );
        assert_eq!(accounts(None).target(), "/ebank/v1/account/list/");
        assert_eq!(
            accounts(Some(true)).target(),
            "/ebank/v1/account/list/?activeAccounts=true"
        );
    }

    #[test]
    fn bare_answers() {
        let call = balance(&AccountRef::Id("x".into()), false);
        assert_eq!(call.target(), "/ebank/v1/account/balance/?accountId=x");
        let b = call
            .decode(
                200,
                br#"{"balance":686404,"balanceUpdatedAt":"2024-12-29"}"#,
            )
            .unwrap();
        assert_eq!(b.balance, Some(686_404));
        assert_eq!(api(call.decode(400, br#"{"result":6}"#)), (400, Some(6)));
        assert_eq!(api(call.decode(200, br#"{"result":7}"#)), (200, Some(7)));

        let call = accounts(None);
        let a = call
            .decode(
                200,
                br#"{"data":[{"accountId":"6769","accountNumber":"751-810",
                     "status":4}],"total":1}"#,
            )
            .unwrap();
        assert_eq!(a[0].status, Some(crate::ebank::AccountStatus::Active));
    }

    #[test]
    fn deposits_and_cancels() {
        let acct = AccountRef::Id("66514fc0".into());
        let call = decide_deposit(&acct, "66235f3c", Decision::Refuse).unwrap();
        assert_eq!(
            json_of(&call),
            json!({"accountId": "66514fc0", "transactionId": "66235f3c",
                   "status": 3})
        );
        let ok = r#"{"success":true,"message":"x",
                     "data":{"refundRequestTrackerId":"5"}}"#;
        assert_eq!(
            call.decode(200, ok.as_bytes()).unwrap().as_deref(),
            Some("5")
        );
        assert_eq!(
            call.decode(200, br#"{"success":true,"data":{}}"#).unwrap(),
            None
        );
        assert_eq!(api(call.decode(200, br#"{"success":false}"#)), (200, None));

        assert!(cancel_transfers(&acct, &[]).is_err());
        let call = cancel_transfers(&acct, &["678f".into()]).unwrap();
        assert_eq!(
            json_of(&call),
            json!({"accountId": "66514fc0", "checkoutIds": ["678f"]})
        );
        let c = call
            .decode(
                200,
                br#"{"result":1,"data":{"cancelled_checkouts":["678f"],
                     "uncancellable_checkouts":[]}}"#,
            )
            .unwrap();
        assert_eq!(c.cancelled, vec!["678f".to_owned()]);
    }

    #[test]
    fn tokens_and_urls() {
        assert_eq!(authorization("t-1").unwrap(), "Bearer t-1");
        for bad in ["", "a\r\nb", "é"] {
            assert!(authorization(bad).is_err(), "{bad:?}");
        }
        assert_eq!(
            start_url("https://gateway.zibal.ir/", 9900),
            "https://gateway.zibal.ir/start/9900"
        );
    }
}

#[cfg(test)]
mod enquiry_tests {
    use serde_json::{Value, json};

    use super::*;

    const IBAN: &str = "IR120620000000246388553648";
    const CARD: &str = "6362141100119421";
    const CODE: &str = "0012345678";

    fn json_of<R>(call: &Call<R>) -> Value {
        assert_eq!(call.content_type(), Some("application/json"));
        assert!(call.needs_token());
        assert_eq!((call.host(), call.method()), (Host::Api, Method::Post));
        serde_json::from_slice(call.body().unwrap()).unwrap()
    }

    #[test]
    fn bodies() {
        let c = iban_inquiry(IBAN, false).unwrap();
        assert_eq!(c.target(), "/v1/facility/ibanInquiry");
        assert_eq!(json_of(&c), json!({"IBAN": IBAN}));
        assert_eq!(
            json_of(&iban_inquiry(IBAN, true).unwrap()),
            json!({"IBAN": IBAN, "separated": true})
        );
        assert_eq!(
            json_of(&national_identity(CODE, "1374/11/23", true).unwrap()),
            json!({"nationalCode": CODE, "birthDate": "1374/11/23",
                   "genderInquiry": true})
        );
        for (c, path) in [
            (card_to_iban(CARD).unwrap(), "/v1/facility/cardToIban"),
            (card_inquiry(CARD).unwrap(), "/v1/facility/cardInquiry"),
            (card_to_account(CARD).unwrap(), "/v1/facility/cardToAccount"),
        ] {
            assert_eq!(c.target(), path);
            assert_eq!(json_of(&c), json!({"cardNumber": CARD}));
        }
        assert_eq!(
            json_of(&account_to_iban("4600000123660", "062").unwrap()),
            json!({"bankAccount": "4600000123660", "bankCode": "062"})
        );
        assert_eq!(
            json_of(&postal_code("1234567890").unwrap()),
            json!({"postalCode": "1234567890"})
        );
        assert_eq!(
            json_of(&shahkar("09120000000", CODE).unwrap()),
            json!({"mobile": "09120000000", "nationalCode": CODE})
        );
        assert_eq!(
            json_of(&check_card_with_name(CARD, "علی رضایی").unwrap()),
            json!({"cardNumber": CARD, "name": "علی رضایی"})
        );
        assert_eq!(
            json_of(
                &check_card_with_national_code(CODE, "1377/07/19", CARD)
                    .unwrap()
            ),
            json!({"nationalCode": CODE, "birthDate": "1377/07/19",
                   "cardNumber": CARD})
        );
        assert_eq!(
            json_of(
                &check_iban_with_national_code(CODE, "1377/07/19", IBAN)
                    .unwrap()
            ),
            json!({"nationalCode": CODE, "birthDate": "1377/07/19",
                   "IBAN": IBAN})
        );
        assert_eq!(
            json_of(&national_card_image(CODE, "1374/11/23").unwrap()),
            json!({"nationalCode": CODE, "birthDate": "1374/11/23"})
        );
        assert_eq!(
            json_of(&persian_to_finglish("محمد نادری").unwrap()),
            json!({"persianText": "محمد نادری"})
        );
    }

    #[test]
    fn refusals() {
        assert!(iban_inquiry("IR12", false).is_err());
        assert!(national_identity("123", "x", false).is_err());
        assert!(card_to_iban("6362").is_err());
        assert!(card_inquiry("636214110011942x").is_err());
        assert!(account_to_iban("", "062").is_err());
        assert!(account_to_iban("4600", "62").is_err());
        assert!(postal_code(" ").is_err());
        assert!(shahkar("", CODE).is_err());
        assert!(check_card_with_name(CARD, " ").is_err());
        assert!(check_iban_with_national_code(CODE, "x", "IR1").is_err());
        assert!(persian_to_finglish("").is_err());
        assert!(national_card_ocr(None, None).is_err());
    }

    #[test]
    fn answers() {
        let id = national_identity(CODE, "1374/11/23", false)
            .unwrap()
            .decode(
                200,
                r#"{"result":1,"message":"موفق","data":{"matched":true,
                    "firstName":"امير","lastName":"صادقی بارانی",
                    "fatherName":"حميد","alive":true}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(id.matched, Some(true));
        assert_eq!(id.first_name.as_deref(), Some("امير"));
        assert_eq!(id.alive, Some(true));

        let o = card_to_iban(CARD)
            .unwrap()
            .decode(
                200,
                r#"{"result":1,"message":"موفق","data":{"name":"x",
                    "IBAN":"IR70","bankName":"بانک آینده"}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(o.iban.as_deref(), Some("IR70"));
        assert_eq!(o.bank_name.as_deref(), Some("بانک آینده"));

        let a = postal_code("1")
            .unwrap()
            .decode(
                200,
                r#"{"result":1,"data":{"address":{"province":"تهران",
                    "street2":"فرشی مقدم [16]","number":0,"floor":"همکف",
                    "sideFloor":"113 شرقی"}}}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(a.number.as_deref(), Some("0"));
        assert_eq!(a.street2.as_deref(), Some("فرشی مقدم [16]"));
        assert_eq!(a.side_floor.as_deref(), Some("113 شرقی"));

        let call = shahkar("0912", CODE).unwrap();
        let m = br#"{"message":"x","data":{"matched":false},"result":1}"#;
        assert!(!call.decode(200, m).unwrap());
        assert!(matches!(
            call.decode(200, br#"{"result":1,"data":{}}"#),
            Err(Error::UnexpectedValue { .. })
        ));
        match call.decode(403, br#"{"result":4,"message":"x"}"#) {
            Err(Error::Api(e)) => assert_eq!(e.result, Some(4)),
            other => panic!("{other:?}"),
        }

        let iban = account_to_iban("1", "062")
            .unwrap()
            .decode(200, br#"{"result":1,"data":{"IBAN":"IR70"}}"#)
            .unwrap();
        assert_eq!(iban, "IR70");
        let img = national_card_image(CODE, "x")
            .unwrap()
            .decode(200, br#"{"result":1,"data":{"image":"AAAA"}}"#)
            .unwrap();
        assert_eq!(img, "AAAA");
        let f = persian_to_finglish("x")
            .unwrap()
            .decode(
                200,
                br#"{"result":1,"data":{"finglishText":"mohammad naderi"}}"#,
            )
            .unwrap();
        assert_eq!(f, "mohammad naderi");
    }

    #[test]
    fn ocr_form() {
        let front =
            Image::new("front.jpg", "image/jpeg", b"FRONT".to_vec()).unwrap();
        // An image holding the first boundary makes the form pick another.
        let back = Image::new(
            "back.png",
            "image/png",
            b"..zibal-form-0000000000000000..".to_vec(),
        )
        .unwrap();
        let call = national_card_ocr(Some(&front), Some(&back)).unwrap();
        assert_eq!(call.target(), "/v1/facility/nationalCardOcr");
        assert!(call.needs_token());
        let b = "zibal-form-0000000000000001";
        assert_eq!(
            call.content_type(),
            Some(format!("multipart/form-data; boundary={b}").as_str())
        );
        let want = format!(
            "--{b}\r\nContent-Disposition: form-data; \
             name=\"nationalCardBack\"; filename=\"back.png\"\r\n\
             Content-Type: image/png\r\n\r\n\
             ..zibal-form-0000000000000000..\r\n\
             --{b}\r\nContent-Disposition: form-data; \
             name=\"nationalCardFront\"; filename=\"front.jpg\"\r\n\
             Content-Type: image/jpeg\r\n\r\nFRONT\r\n--{b}--\r\n"
        );
        assert_eq!(call.body().unwrap(), want.as_bytes());

        let only = national_card_ocr(None, Some(&back)).unwrap();
        let body = String::from_utf8_lossy(only.body().unwrap()).into_owned();
        assert!(!body.contains("nationalCardFront"));

        let card = call
            .decode(
                200,
                r#"{"result":1,"message":"موفق","data":{"result":true,
                    "serialCard":"3g35188796","nationalCode":"0370362063"},
                    "meta":null,"error":null}"#
                    .as_bytes(),
            )
            .unwrap();
        assert_eq!(card.read, Some(true));
        assert_eq!(card.serial_card.as_deref(), Some("3g35188796"));
    }
}
