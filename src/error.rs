// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

use std::fmt;

/// Errors returned by [`Client`](crate::Client) and by the calls in
/// [`wire`](crate::wire).
#[derive(Debug)]
#[non_exhaustive]
pub enum Error {
    /// Zibal answered, but not with a successful result.
    Api(ApiError),
    /// Zibal reported success without what success carries, e.g. a
    /// payment request with no `trackId`.
    UnexpectedValue {
        /// HTTP status of the response.
        status: u16,
        /// What was missing.
        what: &'static str,
    },
    /// The request never got a complete HTTP response: connection, TLS,
    /// timeout, or similar.  Zibal may still have acted on it.
    #[cfg(feature = "client")]
    Transport(reqwest::Error),
    /// A successful response's body was not the documented JSON.
    Decode {
        /// HTTP status of the response.
        status: u16,
        /// What failed to parse.
        source: serde_json::Error,
    },
    /// The response body was larger than
    /// [`MAX_RESPONSE_BYTES`](crate::MAX_RESPONSE_BYTES).
    ResponseTooLarge,
    /// A setting or argument was refused before anything was sent.
    InvalidArgument(&'static str),
}

// A cause is either returned by source() or written by Display, never both,
// or reporters that walk the chain print it twice.
impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Api(e) => e.fmt(f),
            Error::UnexpectedValue { status, what } => {
                write!(f, "unexpected zibal result (HTTP {status}): {what}")
            }
            #[cfg(feature = "client")]
            Error::Transport(_) => f.write_str("zibal request failed"),
            Error::Decode { status, .. } => {
                write!(f, "cannot decode zibal response (HTTP {status})")
            }
            Error::ResponseTooLarge => write!(
                f,
                "zibal response exceeds {} bytes",
                crate::MAX_RESPONSE_BYTES
            ),
            Error::InvalidArgument(what) => {
                write!(f, "invalid zibal argument: {what}")
            }
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            #[cfg(feature = "client")]
            Error::Transport(e) => Some(e),
            Error::Decode { source, .. } => Some(source),
            Error::Api(_)
            | Error::UnexpectedValue { .. }
            | Error::ResponseTooLarge
            | Error::InvalidArgument(_) => None,
        }
    }
}

/// An unsuccessful answer from Zibal: its HTTP status, and its `result`
/// and `message` if the body had them.
///
/// Each family of calls has its own codes: [`RequestCode`],
/// [`VerifyCode`] and [`InquiryCode`] on the gateway, [`PolPayRefundCode`]
/// for PolPay refunds, and [`ResultCode`] for the platform and
/// corporate banking.
///
/// [`RequestCode`]: crate::gateway::RequestCode
/// [`VerifyCode`]: crate::gateway::VerifyCode
/// [`InquiryCode`]: crate::gateway::InquiryCode
/// [`PolPayRefundCode`]: crate::gateway::PolPayRefundCode
/// [`ResultCode`]: crate::ResultCode
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct ApiError {
    /// HTTP status of the response.
    pub status: u16,
    /// `result`.
    pub result: Option<i64>,
    /// `message`, Zibal's text for the result, often in Persian.
    pub message: Option<String>,
}

impl ApiError {
    /// `result`, if the answer had one.
    pub fn result(&self) -> Option<i64> {
        self.result
    }
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "zibal API error: HTTP {}", self.status)?;
        if let Some(c) = self.result {
            write!(f, ", result {c}")?;
        }
        if let Some(m) = &self.message {
            write!(f, " ({m:?})")?;
        }
        Ok(())
    }
}

impl std::error::Error for ApiError {}

int_enum! {
    /// `result` from the platform and corporate banking APIs on
    /// `api.zibal.ir`, per the tables in their guides.  1 is success.
    ///
    /// The platform guide's refund table reuses 1 to 20 with other
    /// meanings; a refund's code is best read with its `message`.
    ResultCode {
        /// `1`: success.
        Success = 1,
        /// `2`: the API key (access token) was not sent properly.
        MissingToken = 2,
        /// `3`: the API key is wrong.
        WrongToken = 3,
        /// `4`: the token may not use this service.
        NotPermitted = 4,
        /// `5`: invalid `callbackUrl`.
        InvalidCallbackUrl = 5,
        /// `6`: an input is invalid.
        InvalidInput = 6,
        /// `7`: the sender's IP address is not allowed.
        WrongIp = 7,
        /// `8`: the API key is disabled.
        TokenDisabled = 8,
        /// `9`: the amount is under the minimum.
        AmountTooSmall = 9,
        /// `10`: no such wallet.
        NoSuchWallet = 10,
        /// `11`: the amount is more than the wallet holds.
        ExceedsWallet = 11,
        /// `12`: settlements start at 10,000 rial.
        SettlementTooSmall = 12,
        /// `13`: the settlement delay is shorter than the account allows.
        DelayTooShort = 13,
        /// `14`: no such settlement or transfer.
        NotFound = 14,
        /// `15`: this settlement delay is not allowed for the account.
        DelayNotAllowed = 15,
        /// `16`: the wallet may not make this kind of settlement.
        SettlementNotAllowed = 16,
        /// `17`: instant settlements are capped at a billion rial.
        InstantOverLimit = 17,
        /// `18`: no such gateway merchant, or it is disabled.
        NoSuchMerchant = 18,
        /// `20`: no name given.
        NoName = 20,
        /// `21`: invalid IBAN: `IR` and 24 digits, without dashes or
        /// spaces.
        InvalidIban = 21,
        /// `22`: the sub-merchant is already defined.
        SubMerchantExists = 22,
        /// `23`: invalid sub-merchant.
        InvalidSubMerchant = 23,
        /// `24`: the sub-merchant is disabled.
        SubMerchantDisabled = 24,
        /// `25`: an active sub-merchant cannot be edited.
        SubMerchantActive = 25,
        /// `26`: the account's IBAN enquiry credit is used up.
        NoInquiryCredit = 26,
        /// `29`: the fee wallet does not hold enough for this.
        FeeWalletShort = 29,
        /// `44`: no IBAN found for the details given.
        IbanNotFound = 44,
        /// `45`: the enquiry providers are unavailable.
        ProvidersUnavailable = 45,
        /// `48`: the amount is over the account's per-transaction cap and
        /// the transfer may not be split.
        OverTransactionCap = 48,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::error::Error as _;

    /// Walks the chain like an error reporter and checks no level repeats
    /// its cause's text.
    fn assert_no_repeats(e: &Error) {
        let mut cur: &dyn std::error::Error = e;
        while let Some(next) = cur.source() {
            let (outer, inner) = (cur.to_string(), next.to_string());
            assert!(!outer.contains(&inner), "{outer:?} repeats {inner:?}");
            cur = next;
        }
    }

    #[test]
    fn chain_has_no_repeats() {
        let source = serde_json::from_str::<u8>("x").unwrap_err();
        let decode = Error::Decode {
            status: 200,
            source,
        };
        assert!(decode.source().is_some());
        assert_no_repeats(&decode);

        let api = Error::Api(ApiError {
            status: 200,
            result: Some(203),
            message: Some("trackId نامعتبر".into()),
        });
        assert!(api.source().is_none());
        assert_eq!(
            api.to_string(),
            "zibal API error: HTTP 200, result 203 (\"trackId نامعتبر\")"
        );
        let bare = ApiError {
            status: 502,
            result: None,
            message: None,
        };
        assert_eq!(bare.to_string(), "zibal API error: HTTP 502");
    }
}
