// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! Unofficial client for [Zibal](https://zibal.ir): the payment gateway
//! (card payments, lazy verification and PolPay account payments), the
//! payment platform (wallets, refunds, settlement and transaction reports,
//! sub-merchants), corporate banking (transfers, statements, balances,
//! identified deposits) and enquiries (IBAN, card and identity checks,
//! Shahkar, postal codes, the national card).  Not affiliated with or
//! endorsed by Zibal.
//!
//! ```no_run
//! # #[cfg(feature = "client")]
//! # async fn f(query: &str) -> Result<(), Box<dyn std::error::Error>> {
//! use zibal::gateway::{Merchant, PaymentRequest};
//! use zibal::{Callback, Client};
//!
//! let merchant = Merchant::new(std::env::var("ZIBAL_MERCHANT")?)?;
//! let client = Client::new()?;
//!
//! // Ask for a trackId, and send the customer's browser to the payment
//! // page.
//! let mut req = PaymentRequest::new(250_000, "https://shop.example/back");
//! req.order_id = Some("1001".into());
//! let track_id = client.payment_request(&merchant, &req).await?;
//! let page = client.start_url(track_id);
//!
//! // The browser comes back with a GET to the callback URL.  That is only
//! // the browser's word: verify with Zibal before acting on it.
//! let back = Callback::from_query(query)?;
//! if back.claims_success() && back.track_id == Some(track_id) {
//!     let verified = client.verify(&merchant, track_id).await?;
//!     assert!(verified.matches(Some("1001"), 250_000));
//! }
//! # Ok(())
//! # }
//! ```
//!
//! The calls follow Zibal's published API documentation at
//! <https://help.zibal.ir>: the IPG, PolPay, platform, corporate banking
//! (EBank) and enquiry (facility) guides, as of December 2026.
//!
//! # Semantics
//!
//! - Amounts are rial, as integers.
//! - The gateway authenticates by the gateway's [`Merchant`] key, which
//!   each gateway call takes.  The platform, corporate banking, enquiries
//!   and PolPay refunds authenticate by an access token from Zibal's
//!   panel, which the client holds; calls that need it fail with
//!   [`Error::InvalidArgument`] if it has none.  Neither is ever printed.
//! - A gateway call returns `Ok` only if the HTTP status is 2xx and
//!   `result` is 100 (or 201, for a verify of a payment verified before).
//!   A call to `api.zibal.ir`, or a PolPay refund, returns `Ok` only if
//!   the status is 2xx and `result` is 1, except for the few answers that
//!   carry no `result`.  Any other answer is [`Error::Api`], with Zibal's
//!   code and message.
//! - The customer's return to `callbackUrl` is a GET from their browser,
//!   or a POST for a lazy payment, which anyone can forge.  [`Callback`]
//!   reads it, but only a verify says whether the customer paid.
//! - A verify answered with 100 settles the payment, and one answered with
//!   201 says it was settled before: both are `Ok`, told apart by
//!   [`Verified::status`].  Check the amount and order with
//!   [`Verified::matches`] before delivering.  An answer of 201 carries
//!   neither, so check one with an [`inquiry`](Client::inquiry) instead.
//!   A lazy payment not verified within 20 minutes goes back to the card.
//!   For a verify, only `Ok` and [`Error::Api`] are answers: after any
//!   other error, ask again.
//! - Zibal answers only from IP addresses registered in its panel.
//! - Transfers out of a corporate banking account move real money.  Give
//!   each a [`unique_code`](ebank::TransferRequest::unique_code): Zibal
//!   refuses a second transfer with the same code, so one whose answer was
//!   lost can be sent again without paying twice.
//! - Webhooks (a transfer's `callbackUrl`) are unauthenticated: treat one
//!   as the cue to inquire, never as proof.
//! - Dates are strings, as Zibal writes and takes them.
//! - Nothing is retried.  Requests time out after [`DEFAULT_TIMEOUT`]
//!   unless configured otherwise, and response bodies are capped at
//!   [`MAX_RESPONSE_BYTES`].
//!
//! # Features and TLS
//!
//! [`Client`] is the `client` feature, on by default through `rustls`,
//! which uses reqwest's rustls stack.  Disable default features and enable
//! `native-tls` to use the platform library instead (OpenSSL on FreeBSD).
//! The client needs one of the two; a build with `client` and neither
//! fails to compile.
//!
//! With no features at all the crate is the types and [`wire`]: hosts,
//! paths, request bodies and response decoding, for a caller that sends
//! requests through an HTTP client of its own.  Nothing then depends on
//! reqwest or tokio.
//!
//! [`Merchant`]: gateway::Merchant
//! [`Verified::status`]: gateway::Verified::status
//! [`Verified::matches`]: gateway::Verified::matches

#![forbid(unsafe_code)]
#![warn(missing_docs)]

// build() only accepts https outside loopback, so without TLS the client
// could never reach Zibal.
#[cfg(all(
    feature = "client",
    not(any(feature = "rustls", feature = "native-tls"))
))]
compile_error!(
    "zibal's client needs a TLS backend: enable the `rustls` (default) or \
     `native-tls` feature"
);

/// An integer-coded enum that keeps values it does not know.
macro_rules! int_enum {
    (
        $(#[$meta:meta])*
        $name:ident {
            $( $(#[$vmeta:meta])* $variant:ident = $value:literal, )*
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[non_exhaustive]
        pub enum $name {
            $( $(#[$vmeta])* $variant, )*
            /// A value not known to this version of the crate.
            Other(i64),
        }

        impl $name {
            /// Maps a wire value.
            pub fn from_code(code: i64) -> Self {
                match code {
                    $( $value => $name::$variant, )*
                    n => $name::Other(n),
                }
            }

            /// The wire value.
            pub fn code(self) -> i64 {
                match self {
                    $( $name::$variant => $value, )*
                    $name::Other(n) => n,
                }
            }
        }

        impl crate::de::Code for $name {
            fn from_code(code: i64) -> Self {
                $name::from_code(code)
            }
        }
    };
}

mod callback;
#[cfg(feature = "client")]
mod client;
mod de;
mod error;

pub mod ebank;
pub mod facility;
pub mod gateway;
pub mod platform;
pub mod wire;

pub use callback::{Callback, InvalidCallback};
#[cfg(feature = "client")]
pub use client::{
    Client, ClientBuilder, DEFAULT_CONNECT_TIMEOUT, DEFAULT_TIMEOUT,
};
pub use error::{ApiError, Error, ResultCode};
#[cfg(feature = "client")]
pub use reqwest;
pub use wire::{API_URL, GATEWAY_URL, MAX_RESPONSE_BYTES};

/// One page of a report or list, with whatever paging Zibal sent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct Page<T> {
    /// `data`: the entries.
    pub items: Vec<T>,
    /// `total`: how many entries match in all.
    pub total: Option<u64>,
    /// `hasMore`: whether later pages have more.
    pub has_more: Option<bool>,
    /// `sum`: the total amount, in rial (transaction reports).
    pub sum: Option<u64>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gateway::{PaymentStatus, VerifyCode};

    #[test]
    fn int_enum_keeps_unknown_values() {
        assert_eq!(VerifyCode::from_code(201), VerifyCode::AlreadyVerified);
        assert_eq!(VerifyCode::from_code(7), VerifyCode::Other(7));
        for n in [i64::MIN, -2, -1, 0, 1, 100, 201, 7, i64::MAX] {
            assert_eq!(VerifyCode::from_code(n).code(), n);
            assert_eq!(PaymentStatus::from_code(n).code(), n);
            assert_eq!(ResultCode::from_code(n).code(), n);
        }
    }
}
