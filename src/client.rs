// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

use std::fmt;
use std::net::IpAddr;
use std::time::Duration;

use reqwest::Url;
use reqwest::header::{ACCEPT, AUTHORIZATION, CONTENT_TYPE, HeaderValue};

use crate::Page;
use crate::ebank::{
    Account, AccountRef, Balance, Cancellation, Decision, Deposit,
    DepositFilter, StatementEntry, StatementFilter, Transfer, TransferFilter,
    TransferQuery, TransferRequest,
};
use crate::error::Error;
use crate::facility::{AccountOwner, Address, Identity, Image, NationalCard};
use crate::gateway::{
    Merchant, Payment, PaymentRequest, PolPayRefund, RefundQuery, Verified,
};
use crate::platform::{
    NewSubMerchant, QueuedSettlement, Refund, RefundFilter, RefundInquiry,
    RefundOutcome, RefundRequest, Settlement, SettlementFilter,
    SettlementInquiry, SettlementQuery, SubMerchant, SubMerchantEdit,
    SubMerchantRef, Transaction, TransactionFilter, Wallet,
};
use crate::wire::{
    self, API_URL, Call, GATEWAY_URL, Host, MAX_RESPONSE_BYTES, Method,
};

/// Whole-request timeout used when the client builds its own HTTP client.
pub const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);

/// Connect timeout used when the client builds its own HTTP client.
pub const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

const USER_AGENT: &str = concat!("zibal/", env!("CARGO_PKG_VERSION"));

/// A Zibal client.  Gateway calls take the [`Merchant`] they are for, so
/// one client serves any number of gateways.  The access token, needed by
/// everything else, is the client's.
///
/// Cheap to clone; clones share the connection pool.
#[derive(Clone)]
pub struct Client {
    http: reqwest::Client,
    gateway: Url,
    api: Url,
    auth: Option<HeaderValue>,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client")
            .field("gateway_url", &self.gateway.as_str())
            .field("api_url", &self.api.as_str())
            .field("has_token", &self.auth.is_some())
            .finish_non_exhaustive()
    }
}

impl Client {
    /// Creates a client for Zibal's production hosts with default
    /// settings and no access token: enough for the gateway.
    pub fn new() -> Result<Self, Error> {
        Self::builder().build()
    }

    /// Starts configuring a client.
    pub fn builder() -> ClientBuilder {
        ClientBuilder {
            gateway_url: GATEWAY_URL.to_owned(),
            api_url: API_URL.to_owned(),
            token: None,
            timeout: DEFAULT_TIMEOUT,
            connect_timeout: DEFAULT_CONNECT_TIMEOUT,
            http: None,
        }
    }

    /// The base URL of the gateway.
    pub fn gateway_url(&self) -> &str {
        self.gateway.as_str()
    }

    /// The base URL of the API.
    pub fn api_url(&self) -> &str {
        self.api.as_str()
    }

    // ---- The gateway. ----

    /// `POST /v1/request`: asks for a `trackId` to take `req.amount` rial
    /// through `merchant`'s gateway.
    pub async fn payment_request(
        &self,
        merchant: &Merchant,
        req: &PaymentRequest,
    ) -> Result<u64, Error> {
        self.send(&wire::payment_request(merchant, req)?).await
    }

    /// `POST /request/lazy`: as [`payment_request`](Self::payment_request),
    /// for a payment verified with [`lazy_verify`](Self::lazy_verify).
    pub async fn lazy_payment_request(
        &self,
        merchant: &Merchant,
        req: &PaymentRequest,
    ) -> Result<u64, Error> {
        self.send(&wire::lazy_payment_request(merchant, req)?).await
    }

    /// The payment page for `track_id`, to send the customer's browser
    /// to.  See [`wire::start_url`] on the `Referer` it needs.
    pub fn start_url(&self, track_id: u64) -> String {
        wire::start_url(self.gateway.as_str(), track_id)
    }

    /// `POST /v1/verify`: settles payment `track_id`, or says it was
    /// settled before.
    pub async fn verify(
        &self,
        merchant: &Merchant,
        track_id: u64,
    ) -> Result<Verified, Error> {
        self.send(&wire::verify(merchant, track_id)?).await
    }

    /// `POST /verify`: settles lazy payment `track_id`, or says it was
    /// settled before.
    pub async fn lazy_verify(
        &self,
        merchant: &Merchant,
        track_id: u64,
    ) -> Result<Verified, Error> {
        self.send(&wire::lazy_verify(merchant, track_id)?).await
    }

    /// `POST /v1/inquiry`: reports on payment `track_id`.
    pub async fn inquiry(
        &self,
        merchant: &Merchant,
        track_id: u64,
    ) -> Result<Payment, Error> {
        self.send(&wire::inquiry(merchant, track_id)?).await
    }

    /// `POST /v1/polpay/refund`: refunds `amount` rial of PolPay payment
    /// `track_id` to the paying account, or all that is left if `None`.
    /// The money doesn't come from Zibal's wallet.  A refund under review
    /// ([`Pending`](crate::gateway::PolPayRefundStatus::Pending)) blocks
    /// others of the payment until it ends.
    pub async fn polpay_refund(
        &self,
        track_id: u64,
        amount: Option<u64>,
    ) -> Result<PolPayRefund, Error> {
        self.send(&wire::polpay_refund(track_id, amount)?).await
    }

    /// `POST /v1/polpay/refund/inquiry`: one PolPay refund, or a payment's.
    pub async fn polpay_refund_inquiry(
        &self,
        query: RefundQuery,
    ) -> Result<Vec<PolPayRefund>, Error> {
        self.send(&wire::polpay_refund_inquiry(query)?).await
    }

    // ---- The platform. ----

    /// `GET /v1/wallet/list`: the wallets and their balances.
    pub async fn wallets(&self) -> Result<Vec<Wallet>, Error> {
        self.send(&wire::wallets()).await
    }

    /// `POST /v1/wallet/balance`: wallet `id` and its balance.
    pub async fn wallet_balance(&self, id: u64) -> Result<Wallet, Error> {
        self.send(&wire::wallet_balance(id)?).await
    }

    /// `POST /v1/account/refund`: refunds or reverses a gateway payment.
    pub async fn refund(
        &self,
        req: &RefundRequest,
    ) -> Result<RefundOutcome, Error> {
        self.send(&wire::refund(req)?).await
    }

    /// `POST /v1/account/refund/inquiry`: one refund, or a payment's.
    pub async fn refund_inquiry(
        &self,
        query: RefundQuery,
    ) -> Result<RefundInquiry, Error> {
        self.send(&wire::refund_inquiry(query)?).await
    }

    /// `POST /v1/account/refund/list`: a page of refunds.
    pub async fn refunds(
        &self,
        filter: &RefundFilter,
    ) -> Result<Page<Refund>, Error> {
        self.send(&wire::refunds(filter)?).await
    }

    /// `POST /v1/report/checkout`: a page of settlements.
    pub async fn settlements(
        &self,
        filter: &SettlementFilter,
    ) -> Result<Page<Settlement>, Error> {
        self.send(&wire::settlements(filter)?).await
    }

    /// `POST /v1/report/checkout/queue`: settlements not yet sent to the
    /// bank, to `sub_merchants` only if any are given.
    pub async fn settlement_queue(
        &self,
        sub_merchants: &[SubMerchantRef],
        verbose: bool,
    ) -> Result<Vec<QueuedSettlement>, Error> {
        self.send(&wire::settlement_queue(sub_merchants, verbose)?)
            .await
    }

    /// `POST /v1/report/checkout/inquire`: one settlement from wallet
    /// `wallet_id`.
    pub async fn settlement_inquiry(
        &self,
        wallet_id: u64,
        query: &SettlementQuery,
    ) -> Result<SettlementInquiry, Error> {
        self.send(&wire::settlement_inquiry(wallet_id, query)?)
            .await
    }

    /// `POST /v1/gateway/report/transaction`: a page of a gateway's
    /// payments.
    pub async fn transactions(
        &self,
        filter: &TransactionFilter,
    ) -> Result<Page<Transaction>, Error> {
        self.send(&wire::transactions(filter)?).await
    }

    /// `POST /v1/subMerchant/create`: defines a sub-merchant, for Zibal
    /// to review.  Zibal enables this per token, on request.
    pub async fn create_sub_merchant(
        &self,
        new: &NewSubMerchant,
    ) -> Result<SubMerchant, Error> {
        self.send(&wire::create_sub_merchant(new)?).await
    }

    /// `POST /v1/subMerchant/list`: a page of sub-merchants, or the one
    /// `filter` names.  Zibal enables this per token, on request.
    pub async fn sub_merchants(
        &self,
        filter: Option<&SubMerchantRef>,
        page: Option<u32>,
        size: Option<u32>,
    ) -> Result<Page<SubMerchant>, Error> {
        self.send(&wire::sub_merchants(filter, page, size)?).await
    }

    /// `POST /v1/subMerchant/edit`: changes an inactive sub-merchant.
    /// Zibal enables this per token, on request.
    pub async fn edit_sub_merchant(
        &self,
        edit: &SubMerchantEdit,
    ) -> Result<SubMerchant, Error> {
        self.send(&wire::edit_sub_merchant(edit)?).await
    }

    // ---- Corporate banking. ----

    /// `POST /ebank/v1/account/checkout/create/`: transfers money out of
    /// a linked account.
    pub async fn transfer(
        &self,
        req: &TransferRequest,
    ) -> Result<Transfer, Error> {
        self.send(&wire::transfer(req)?).await
    }

    /// `GET /ebank/v1/account/checkout/inquire/`: one transfer, looked for
    /// among one account's if `account_number` is given.
    pub async fn transfer_inquiry(
        &self,
        query: &TransferQuery,
        account_number: Option<&str>,
    ) -> Result<Transfer, Error> {
        self.send(&wire::transfer_inquiry(query, account_number))
            .await
    }

    /// `GET /ebank/v1/account/checkout/list/`: a page of transfers.
    pub async fn transfers(
        &self,
        filter: &TransferFilter,
    ) -> Result<Page<Transfer>, Error> {
        self.send(&wire::transfers(filter)).await
    }

    /// `POST /ebank/v1/account/checkout/cancel/`: cancels transfer parts
    /// that have not gone to the bank.
    pub async fn cancel_transfers(
        &self,
        account: &AccountRef,
        ids: &[String],
    ) -> Result<Cancellation, Error> {
        self.send(&wire::cancel_transfers(account, ids)?).await
    }

    /// `GET /ebank/v1/account/statement/list/`: a page of an account's
    /// statement.
    pub async fn statement(
        &self,
        filter: &StatementFilter,
    ) -> Result<Page<StatementEntry>, Error> {
        self.send(&wire::statement(filter)).await
    }

    /// `GET /ebank/v1/account/balance/`: an account's balance, fetched
    /// from the bank afresh if `update`.
    pub async fn balance(
        &self,
        account: &AccountRef,
        update: bool,
    ) -> Result<Balance, Error> {
        self.send(&wire::balance(account, update)).await
    }

    /// `GET /ebank/v1/account/list/`: the linked accounts, active or
    /// inactive only if `active` says.
    pub async fn accounts(
        &self,
        active: Option<bool>,
    ) -> Result<Vec<Account>, Error> {
        self.send(&wire::accounts(active)).await
    }

    /// `GET /ebank/v1/account/identified-payment/list/`: a page of
    /// identified deposits.
    pub async fn deposits(
        &self,
        filter: &DepositFilter,
    ) -> Result<Page<Deposit>, Error> {
        self.send(&wire::deposits(filter)).await
    }

    /// `POST /ebank/v1/account/identified-payment/change-status/`:
    /// accepts or refuses an identified deposit.  Refusing returns the
    /// money; the answer is then the return's tracker id.
    pub async fn decide_deposit(
        &self,
        account: &AccountRef,
        transaction_id: &str,
        decision: Decision,
    ) -> Result<Option<String>, Error> {
        self.send(&wire::decide_deposit(account, transaction_id, decision)?)
            .await
    }

    /// `GET /ebank/v1/account/identified-payment/inquire/`: one identified
    /// deposit.
    pub async fn deposit_inquiry(
        &self,
        account: &AccountRef,
        transaction_id: &str,
    ) -> Result<Vec<Deposit>, Error> {
        self.send(&wire::deposit_inquiry(account, transaction_id))
            .await
    }

    // ---- Enquiries. ----

    /// `POST /v1/facility/ibanInquiry`: the holder of an IBAN, with first
    /// and last names apart if `separated`.
    pub async fn iban_inquiry(
        &self,
        iban: &str,
        separated: bool,
    ) -> Result<AccountOwner, Error> {
        self.send(&wire::iban_inquiry(iban, separated)?).await
    }

    /// `POST /v1/facility/nationalIdentityInquiry`: the person with this
    /// national code and birth date, and their gender if `gender`.
    pub async fn national_identity(
        &self,
        national_code: &str,
        birth_date: &str,
        gender: bool,
    ) -> Result<Identity, Error> {
        self.send(&wire::national_identity(national_code, birth_date, gender)?)
            .await
    }

    /// `POST /v1/facility/cardToIban`: a card's IBAN and holder.
    pub async fn card_to_iban(
        &self,
        card_number: &str,
    ) -> Result<AccountOwner, Error> {
        self.send(&wire::card_to_iban(card_number)?).await
    }

    /// `POST /v1/facility/cardInquiry`: a card's holder.
    pub async fn card_inquiry(
        &self,
        card_number: &str,
    ) -> Result<AccountOwner, Error> {
        self.send(&wire::card_inquiry(card_number)?).await
    }

    /// `POST /v1/facility/cardToAccount`: a card's account number and
    /// holder.
    pub async fn card_to_account(
        &self,
        card_number: &str,
    ) -> Result<AccountOwner, Error> {
        self.send(&wire::card_to_account(card_number)?).await
    }

    /// `POST /v1/facility/accountToIban`: the IBAN of an account at the
    /// bank with code `bank_code`; see
    /// [`bank_code`](crate::facility::bank_code).
    pub async fn account_to_iban(
        &self,
        account: &str,
        bank_code: &str,
    ) -> Result<String, Error> {
        self.send(&wire::account_to_iban(account, bank_code)?).await
    }

    /// `POST /v1/facility/postalCodeInquiry`: the address at a postal
    /// code.
    pub async fn postal_code(&self, code: &str) -> Result<Address, Error> {
        self.send(&wire::postal_code(code)?).await
    }

    /// `POST /v1/facility/shahkarInquiry`: whether the mobile number
    /// belongs to the national code.
    pub async fn shahkar(
        &self,
        mobile: &str,
        national_code: &str,
    ) -> Result<bool, Error> {
        self.send(&wire::shahkar(mobile, national_code)?).await
    }

    /// `POST /v1/facility/checkCardWithName`: whether the card belongs to
    /// the person with this full name.
    pub async fn check_card_with_name(
        &self,
        card_number: &str,
        name: &str,
    ) -> Result<bool, Error> {
        self.send(&wire::check_card_with_name(card_number, name)?)
            .await
    }

    /// `POST /v1/facility/checkCardWithNationalCode`: whether the card
    /// belongs to the national code.  The birth date is required but, the
    /// guide warns, not checked.
    pub async fn check_card_with_national_code(
        &self,
        national_code: &str,
        birth_date: &str,
        card_number: &str,
    ) -> Result<bool, Error> {
        self.send(&wire::check_card_with_national_code(
            national_code,
            birth_date,
            card_number,
        )?)
        .await
    }

    /// `POST /v1/facility/checkIbanWithNationalCode`: whether the IBAN
    /// belongs to the national code.  The birth date is required but, the
    /// guide warns, not checked.
    pub async fn check_iban_with_national_code(
        &self,
        national_code: &str,
        birth_date: &str,
        iban: &str,
    ) -> Result<bool, Error> {
        self.send(&wire::check_iban_with_national_code(
            national_code,
            birth_date,
            iban,
        )?)
        .await
    }

    /// `POST /v1/facility/nationalCardImage`: the photo on a national
    /// card, in Base64.
    pub async fn national_card_image(
        &self,
        national_code: &str,
        birth_date: &str,
    ) -> Result<String, Error> {
        self.send(&wire::national_card_image(national_code, birth_date)?)
            .await
    }

    /// `POST /v1/facility/nationalCardOcr`: reads a national card from a
    /// photo of its front, its back, or both.
    pub async fn national_card_ocr(
        &self,
        front: Option<&Image>,
        back: Option<&Image>,
    ) -> Result<NationalCard, Error> {
        self.send(&wire::national_card_ocr(front, back)?).await
    }

    /// `POST /v1/facility/persianToFinglish`: a Persian name in Latin
    /// letters.
    pub async fn persian_to_finglish(
        &self,
        text: &str,
    ) -> Result<String, Error> {
        self.send(&wire::persian_to_finglish(text)?).await
    }

    // ---- Transport. ----

    /// Sends one call and reads at most [`MAX_RESPONSE_BYTES`] of the
    /// answer.
    async fn send<Resp>(&self, call: &Call<Resp>) -> Result<Resp, Error> {
        let url = self.url(call)?;
        let mut req = match call.method() {
            Method::Get => self.http.get(url),
            Method::Post => self.http.post(url),
        }
        .header(ACCEPT, "application/json");
        if call.needs_token() {
            let Some(auth) = &self.auth else {
                return Err(Error::InvalidArgument(
                    "this call needs an access token",
                ));
            };
            req = req.header(AUTHORIZATION, auth.clone());
        }
        if let (Some(body), Some(kind)) = (call.body(), call.content_type()) {
            req = req.header(CONTENT_TYPE, kind).body(body.to_vec());
        }
        let mut resp = req.send().await.map_err(Error::Transport)?;
        let status = resp.status().as_u16();
        let mut body = Vec::new();
        while let Some(chunk) = resp.chunk().await.map_err(Error::Transport)? {
            if body.len() + chunk.len() > MAX_RESPONSE_BYTES {
                return Err(Error::ResponseTooLarge);
            }
            body.extend_from_slice(&chunk);
        }
        call.decode(status, &body)
    }

    /// The call's host base URL, with its path's segments appended and
    /// its query set.
    fn url<Resp>(&self, call: &Call<Resp>) -> Result<Url, Error> {
        let mut url = match call.host() {
            Host::Gateway => self.gateway.clone(),
            Host::Api => self.api.clone(),
        };
        let path = call.path();
        // Cannot fail: build() rejects cannot-be-a-base URLs.  A trailing
        // slash, which the corporate banking paths have, survives as an
        // empty last segment.
        url.path_segments_mut()
            .map_err(|()| {
                Error::InvalidArgument("base URL cannot have a path")
            })?
            .pop_if_empty()
            .extend(path.strip_prefix('/').unwrap_or(path).split('/'));
        if let Some((_, query)) = call.target().split_once('?') {
            url.set_query(Some(query));
        }
        Ok(url)
    }
}

/// Configures a [`Client`].
pub struct ClientBuilder {
    gateway_url: String,
    api_url: String,
    token: Option<String>,
    timeout: Duration,
    connect_timeout: Duration,
    http: Option<reqwest::Client>,
}

impl fmt::Debug for ClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ClientBuilder")
            .field("gateway_url", &self.gateway_url)
            .field("api_url", &self.api_url)
            .field("has_token", &self.token.is_some())
            .field("timeout", &self.timeout)
            .field("connect_timeout", &self.connect_timeout)
            .field("http", &self.http)
            .finish()
    }
}

impl ClientBuilder {
    /// The access token from Zibal's panel, for the platform, corporate
    /// banking and PolPay refunds.  Each token has its own permissions and
    /// IP restrictions, set in the panel.
    pub fn access_token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Sends gateway requests, and customers, somewhere other than
    /// [`GATEWAY_URL`].  Must be `https`, except for loopback hosts.
    pub fn gateway_url(mut self, url: impl Into<String>) -> Self {
        self.gateway_url = url.into();
        self
    }

    /// Sends API requests somewhere other than [`API_URL`].  Must be
    /// `https`, except for loopback hosts.
    pub fn api_url(mut self, url: impl Into<String>) -> Self {
        self.api_url = url.into();
        self
    }

    /// Whole-request timeout.  Ignored if [`http_client`](Self::http_client)
    /// is set.
    pub fn timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Connect timeout.  Ignored if [`http_client`](Self::http_client) is
    /// set.
    pub fn connect_timeout(mut self, timeout: Duration) -> Self {
        self.connect_timeout = timeout;
        self
    }

    /// Uses a preconfigured HTTP client, e.g. to set a proxy or share a
    /// connection pool.  Its timeouts apply instead of this builder's.
    pub fn http_client(mut self, client: reqwest::Client) -> Self {
        self.http = Some(client);
        self
    }

    /// Validates the settings and creates the client.
    pub fn build(self) -> Result<Client, Error> {
        let gateway = base(&self.gateway_url)?;
        let api = base(&self.api_url)?;
        let auth = match &self.token {
            None => None,
            Some(t) => {
                let mut v = HeaderValue::try_from(wire::authorization(t)?)
                    .map_err(|_| {
                        Error::InvalidArgument(
                            "access token is not a valid header value",
                        )
                    })?;
                v.set_sensitive(true);
                Some(v)
            }
        };
        let http = match self.http {
            Some(http) => http,
            None => reqwest::Client::builder()
                .user_agent(USER_AGENT)
                .timeout(self.timeout)
                .connect_timeout(self.connect_timeout)
                .build()
                .map_err(Error::Transport)?,
        };
        Ok(Client {
            http,
            gateway,
            api,
            auth,
        })
    }
}

/// Parses a base URL: plain `scheme://host[/path]`, `https` except on
/// loopback, since the merchant key and the token travel in every request.
fn base(url: &str) -> Result<Url, Error> {
    let base = Url::parse(url)
        .map_err(|_| Error::InvalidArgument("base URL does not parse"))?;
    if base.cannot_be_a_base()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err(Error::InvalidArgument(
            "base URL must be a plain scheme://host[/path]",
        ));
    }
    match base.scheme() {
        "https" => Ok(base),
        "http" if is_loopback(&base) => Ok(base),
        _ => Err(Error::InvalidArgument("base URL must use https")),
    }
}

fn is_loopback(url: &Url) -> bool {
    match url.host_str() {
        Some("localhost") => true,
        Some(h) => h
            .trim_start_matches('[')
            .trim_end_matches(']')
            .parse::<IpAddr>()
            .is_ok_and(|ip| ip.is_loopback()),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builder_checks() {
        let bad = |url: &str| {
            matches!(
                Client::builder().gateway_url(url).build(),
                Err(Error::InvalidArgument(_))
            ) && matches!(
                Client::builder().api_url(url).build(),
                Err(Error::InvalidArgument(_))
            )
        };
        assert!(bad("http://gateway.zibal.ir"));
        assert!(bad("ftp://gateway.zibal.ir"));
        assert!(bad("https://gateway.zibal.ir/?x=1"));
        assert!(bad("https://gateway.zibal.ir/#x"));
        assert!(bad("mailto:x@y"));
        assert!(bad("not a url"));
        for ok in [
            "http://127.0.0.1:8080",
            "http://[::1]:1",
            "http://localhost",
        ] {
            assert!(Client::builder().api_url(ok).build().is_ok(), "{ok}");
        }
        for token in ["", "a\nb", "é"] {
            assert!(
                matches!(
                    Client::builder().access_token(token).build(),
                    Err(Error::InvalidArgument(_))
                ),
                "{token:?}"
            );
        }
    }

    #[test]
    fn token_is_not_printed() {
        let c = Client::builder()
            .access_token("secret-token")
            .build()
            .unwrap();
        let shown = format!("{c:?}");
        assert!(!shown.contains("secret"), "{shown}");
        assert!(shown.contains("has_token: true"), "{shown}");
        let b = format!("{:?}", Client::builder().access_token("secret-token"));
        assert!(!b.contains("secret"), "{b}");
    }

    #[test]
    fn urls() {
        let c = Client::builder()
            .gateway_url("https://example.test/gw/")
            .api_url("https://example.test/api")
            .build()
            .unwrap();
        let acct = AccountRef::Number("751-810-3658308-1".into());
        let u = c.url(&wire::balance(&acct, true)).unwrap();
        assert_eq!(
            u.as_str(),
            "https://example.test/api/ebank/v1/account/balance/\
             ?accountNumber=751-810-3658308-1&update=true"
        );
        let u = c.url(&wire::wallets()).unwrap();
        assert_eq!(u.as_str(), "https://example.test/api/v1/wallet/list");
        assert_eq!(c.start_url(42), "https://example.test/gw/start/42");
        assert_eq!(
            Client::new().unwrap().start_url(42),
            "https://gateway.zibal.ir/start/42"
        );
    }
}
