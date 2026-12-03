// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! The customer's return to the merchant.

use std::fmt;

use serde::Deserialize;

use crate::de::{opt_code, opt_flag, opt_int, opt_text};
use crate::gateway::PaymentStatus;

/// What Zibal sends to `callbackUrl` when a payment's state changes.
///
/// For a card or PolPay payment it is the query string of a GET by the
/// customer's browser; for a lazy one, a JSON POST.  Either way anyone
/// can send it.  Use it to find the payment and to decide whether to
/// verify; only [`Client::verify`](crate::Client::verify) (or
/// [`lazy_verify`](crate::Client::lazy_verify)) says whether the customer
/// paid.  Every field is as sent, if it was.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Callback {
    /// `success`: whether the payment went through.
    #[serde(deserialize_with = "opt_flag")]
    pub success: Option<bool>,
    /// `trackId`.
    #[serde(deserialize_with = "opt_int")]
    pub track_id: Option<u64>,
    /// `orderId`, if the request had one.
    #[serde(deserialize_with = "opt_text")]
    pub order_id: Option<String>,
    /// `status`.  A lazy callback has none: the merchant decides.
    #[serde(deserialize_with = "opt_code")]
    pub status: Option<PaymentStatus>,
    /// `cardNumber`: the card, masked (lazy only).
    #[serde(deserialize_with = "opt_text")]
    pub card_number: Option<String>,
    /// `hashedCardNumber`: a hash of the card number (lazy only).
    #[serde(deserialize_with = "opt_text")]
    pub hashed_card_number: Option<String>,
}

impl Callback {
    /// Reads the query string of the GET to `callbackUrl`, with or
    /// without its `?`.  Names are matched without regard to case, an
    /// empty value is taken as absent, and other names are ignored.  A
    /// name given twice is refused: which one counts would be anyone's
    /// guess.
    pub fn from_query(query: &str) -> Result<Self, InvalidCallback> {
        let query = query.strip_prefix('?').unwrap_or(query);
        let mut pairs = Vec::new();
        for item in query.split('&').filter(|i| !i.is_empty()) {
            let (k, v) = item.split_once('=').unwrap_or((item, ""));
            pairs.push((unescape(k)?, unescape(v)?));
        }
        Self::from_pairs(pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())))
    }

    /// Reads fields already decoded, e.g. by a web framework, under the
    /// same rules as [`from_query`](Self::from_query).
    pub fn from_pairs<'a>(
        pairs: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Result<Self, InvalidCallback> {
        let mut out = Callback::default();
        let mut seen = [false; FIELDS.len()];
        for (name, value) in pairs {
            let Some(i) = FIELDS
                .iter()
                .position(|f| f.eq_ignore_ascii_case(name.trim()))
            else {
                continue;
            };
            if std::mem::replace(&mut seen[i], true) {
                return Err(InvalidCallback("a field is given twice"));
            }
            let value = value.trim();
            if value.is_empty() {
                continue;
            }
            let text = || Some(value.to_owned());
            match i {
                0 => {
                    out.success = Some(match value {
                        "1" => true,
                        "0" => false,
                        _ => {
                            return Err(InvalidCallback(
                                "success is not 0 or 1",
                            ));
                        }
                    });
                }
                1 => {
                    out.track_id = Some(value.parse().map_err(|_| {
                        InvalidCallback("trackId is not a number")
                    })?);
                }
                2 => out.order_id = text(),
                3 => {
                    let code: i64 = value.parse().map_err(|_| {
                        InvalidCallback("status is not a number")
                    })?;
                    out.status = Some(PaymentStatus::from_code(code));
                }
                4 => out.card_number = text(),
                _ => out.hashed_card_number = text(),
            }
        }
        Ok(out)
    }

    /// Reads the JSON body of the POST to `callbackUrl` after a lazy
    /// payment.
    pub fn from_json(body: &[u8]) -> Result<Self, InvalidCallback> {
        serde_json::from_slice(body)
            .map_err(|_| InvalidCallback("not the documented JSON"))
    }

    /// Whether the sender says the payment went through (`success` 1):
    /// the cue to verify, not proof of payment.
    pub fn claims_success(&self) -> bool {
        self.success == Some(true)
    }
}

const FIELDS: [&str; 6] = [
    "success",
    "trackId",
    "orderId",
    "status",
    "cardNumber",
    "hashedCardNumber",
];

/// Decodes one name or value of a query string: `+` is a space, `%XX` a
/// byte, and the result must be UTF-8.
fn unescape(s: &str) -> Result<String, InvalidCallback> {
    let s = s.as_bytes();
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        match s[i] {
            b'+' => out.push(b' '),
            b'%' => {
                let nibble = |j: usize| s.get(j).and_then(|&b| hex(b));
                let (Some(hi), Some(lo)) = (nibble(i + 1), nibble(i + 2))
                else {
                    return Err(InvalidCallback("bad %-escape"));
                };
                out.push(hi << 4 | lo);
                i += 2;
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8(out).map_err(|_| InvalidCallback("not UTF-8"))
}

fn hex(b: u8) -> Option<u8> {
    char::from(b).to_digit(16).map(|d| d as u8)
}

/// A callback or webhook that cannot be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidCallback(pub(crate) &'static str);

impl fmt::Display for InvalidCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "invalid zibal callback: {}", self.0)
    }
}

impl std::error::Error for InvalidCallback {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_guides_example() {
        let c = Callback::from_query(
            "?trackId=9900&success=1&status=2&orderId=ZBL%2D7799&x=1",
        )
        .unwrap();
        assert_eq!(c.track_id, Some(9900));
        assert!(c.claims_success());
        assert_eq!(c.status, Some(PaymentStatus::Unverified));
        assert_eq!(c.order_id.as_deref(), Some("ZBL-7799"));
    }

    #[test]
    fn a_failure() {
        let c = Callback::from_query("trackid=1&success=0&status=3").unwrap();
        assert!(!c.claims_success());
        assert_eq!(c.status, Some(PaymentStatus::Cancelled));
        assert_eq!(c.order_id, None);
        assert_eq!(Callback::from_query("").unwrap(), Callback::default());
    }

    #[test]
    fn refuses_what_it_cannot_read() {
        for q in [
            "trackId=1&trackId=2",
            "trackId=1&TRACKID=1",
            "trackId=x",
            "trackId=-1",
            "success=yes",
            "status=1.5",
            "orderId=%4",
            "orderId=%zz",
            "orderId=%ff",
        ] {
            assert!(Callback::from_query(q).is_err(), "{q}");
        }
    }

    #[test]
    fn reads_the_lazy_json() {
        let c = Callback::from_json(
            br#"{"success":"1","trackId":"15966442233311","orderId":"1234",
                 "status":null,"cardNumber":"62741****44",
                 "hashedCardNumber":"432DA439OSD345"}"#,
        )
        .unwrap();
        assert!(c.claims_success());
        assert_eq!(c.track_id, Some(15_966_442_233_311));
        assert_eq!(c.status, None);
        assert_eq!(c.card_number.as_deref(), Some("62741****44"));
        assert_eq!(c.hashed_card_number.as_deref(), Some("432DA439OSD345"));
        assert!(Callback::from_json(b"<html>").is_err());
        assert!(Callback::from_json(br#"{"success":"maybe"}"#).is_err());
    }
}
