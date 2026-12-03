# zibal

Unofficial Rust client for [Zibal](https://zibal.ir):

- the payment gateway: card payments, lazy verification, PolPay account
  payments and PolPay refunds;
- the payment platform: wallets, refunds and reversals, settlement and
  transaction reports, and sub-merchants;
- corporate banking: transfers, statements, balances and identified
  deposits;
- enquiries: IBAN, card and account ownership and conversions, identity,
  Shahkar, postal codes, the national card and its OCR, and name
  transliteration.

Not affiliated with or endorsed by Zibal.

```toml
[dependencies]
zibal = "0.1"
```

```rust
use zibal::gateway::{Merchant, PaymentRequest};
use zibal::{Callback, Client};

let merchant = Merchant::new(merchant_key)?;
let client = Client::new()?;

// Ask for a trackId, and send the customer's browser to the payment page.
let mut req = PaymentRequest::new(amount_rial, callback_url);
req.order_id = Some(order_id.clone());
let track_id = client.payment_request(&merchant, &req).await?;
let page = client.start_url(track_id);

// The browser comes back with a GET to the callback URL.  Verify before
// believing it.
let back = Callback::from_query(&query)?;
if back.claims_success() && back.track_id == Some(track_id) {
    let verified = client.verify(&merchant, track_id).await?;
    if verified.matches(Some(&order_id), amount_rial) {
        // Paid.
    }
}
```

The platform, corporate banking and enquiries need an access token from
Zibal's panel:

```rust
let client = Client::builder().access_token(token).build()?;
let wallets = client.wallets().await?;
```

## Behaviour

- Amounts are rial.  Gateway calls take the gateway's `Merchant` key, so
  one client serves any number of gateways; the access token is the
  client's, and goes only to the calls that need it.  Neither is printed.
- A gateway call succeeds only with a 2xx status and `result` 100, or 201
  for a verify of a payment verified before.  A call to `api.zibal.ir`,
  or a PolPay refund, succeeds only with a 2xx status and `result` 1.
  Anything else is `Error::Api`, with Zibal's code and message.
- The return to `callbackUrl` is the browser's word, and a webhook is
  anyone's.  `Callback` reads the return; only a verify says whether the
  customer paid.  Check the amount and order with `Verified::matches`.
  A verify answered with 201 (verified before) carries neither, so check
  that payment with an inquiry instead.
- A transfer out of a corporate banking account should carry a
  `unique_code`: Zibal refuses a second transfer with the same code, so a
  transfer whose answer was lost can be sent again safely.
- Requests are checked before they are sent where Zibal documents a hard
  rule: IBANs, national codes, card numbers, split totals, PolPay's
  limits, transfer delays.
- Zibal answers only from IP addresses registered in its panel.
- Nothing is retried.  Requests time out after 30 seconds by default;
  responses are capped at 4 MiB.

## Features and TLS

The client is the `client` feature, on by default through `rustls`, which
uses reqwest's rustls stack.  For the platform library instead (OpenSSL on
FreeBSD):

```toml
zibal = { version = "0.1", default-features = false, features = ["native-tls"] }
```

The client needs a TLS backend; a build with `client` and neither fails to
compile.

## Your own HTTP client

With no features at all the crate is the request and response types plus
`zibal::wire`: each call's host, method, path and query, JSON body and
response decoding, under the same rules.  Nothing then depends on reqwest
or tokio.

```toml
zibal = { version = "0.1", default-features = false }
```

```rust
use zibal::wire;

let call = wire::payment_request(&merchant, &req)?;
// Send call.method() to the base URL of call.host() + call.target(), with
// call.body() as JSON and, if call.needs_token(), the Authorization
// header from wire::authorization(token).  Read at most
// wire::MAX_RESPONSE_BYTES, then:
let track_id = call.decode(status, &response_body)?;
```

## Supported Rust versions

The latest stable release and the two before it ("N-2").  `rust-version`
is currently 1.97, and is raised as new releases come out.

## API coverage

Everything in Zibal's five published API guides at
<https://help.zibal.ir>, as of December 2026:

- IPG: request, start, callback, verify, inquiry, and the lazy request,
  callback and verify;
- PolPay: the request with `apsp`, verify, inquiry, refund and refund
  inquiry;
- platform: wallets, wallet balance, refund, refund inquiry and report,
  settlement report, queue and inquiry, gateway transaction report, and
  sub-merchant create, list and edit;
- corporate banking: transfer create, inquiry, list and cancel, statement,
  balance, linked accounts, and identified deposit list, decision and
  inquiry, plus the transfer webhook;
- enquiries: IBAN, national identity, card to IBAN, card holder, card to
  account, account to IBAN, postal code, Shahkar, card against name,
  card and IBAN against national code, national card image and OCR, and
  Persian to Finglish.

The enquiry guide doesn't show the IBAN enquiry's answer; it is read as
the account holder object the guide defines, and any other fields are
kept as they came.  Nor does it say how `gender` is coded, so it stays a
number.

Where the guides contradict themselves, the client takes either reading:
numeric fields sent as strings and the reverse, `refNumber` as a number or
text, a reversal's inquiry answer bare or under `data`, and the transfer
webhook in `snake_case` or `camelCase`.  Dates are passed through as
Zibal writes and takes them.  The sub-merchant state webhook's body isn't
documented, so it isn't parsed.

## Licence

Licensed under BSD-2-Clause (see `LICENSE`).
