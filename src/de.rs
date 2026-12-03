// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! Lenient readers for answer fields.  Zibal's guides type the same field
//! as a number in one answer and a string in another (`refNumber`,
//! `trackId`, `refundId`), and send `null` or `""` for "none".

use serde::{Deserialize, Deserializer, de::Error as _};
use serde_json::Value;

/// An integer-coded enum; see `int_enum!`.
pub(crate) trait Code {
    fn from_code(code: i64) -> Self;
}

/// An integer sent as a JSON number or a string of digits; nothing for
/// `null` or an empty string.
pub(crate) fn opt_int<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: std::str::FromStr + TryFrom<i64> + TryFrom<u64>,
{
    let bad = || D::Error::custom("not an integer in range");
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                T::try_from(u).map(Some).map_err(|_| bad())
            } else if let Some(i) = n.as_i64() {
                T::try_from(i).map(Some).map_err(|_| bad())
            } else {
                Err(bad())
            }
        }
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => s.trim().parse().map(Some).map_err(|_| bad()),
        _ => Err(bad()),
    }
}

/// An integer code, read as [`opt_int`] does.
pub(crate) fn opt_code<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Code,
{
    opt_int::<D, i64>(d).map(|c| c.map(T::from_code))
}

/// Text sent as a string or a number; nothing for `null` or an empty
/// string.  Numbers keep their JSON spelling.
pub(crate) fn opt_text<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::String(s) if s.trim().is_empty() => Ok(None),
        Value::String(s) => Ok(Some(s)),
        Value::Number(n) => Ok(Some(n.to_string())),
        _ => Err(D::Error::custom("not text")),
    }
}

/// A masked card or account number, read as [`opt_text`] does, except
/// that `"-"`, which the gateway sends when it has none, is also nothing.
pub(crate) fn opt_masked<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<String>, D::Error> {
    Ok(opt_text(d)?.filter(|s| s.trim() != "-"))
}

/// A flag sent as a JSON boolean, `0` or `1`, or a string of either;
/// nothing for `null` or an empty string.
pub(crate) fn opt_flag<'de, D: Deserializer<'de>>(
    d: D,
) -> Result<Option<bool>, D::Error> {
    let bad = || D::Error::custom("not a flag");
    match Value::deserialize(d)? {
        Value::Null => Ok(None),
        Value::Bool(b) => Ok(Some(b)),
        Value::Number(n) => match n.as_u64() {
            Some(0) => Ok(Some(false)),
            Some(1) => Ok(Some(true)),
            _ => Err(bad()),
        },
        Value::String(s) => match s.trim() {
            "" => Ok(None),
            "0" | "false" => Ok(Some(false)),
            "1" | "true" => Ok(Some(true)),
            _ => Err(bad()),
        },
        _ => Err(bad()),
    }
}

/// A list; empty for `null` or a missing field.
pub(crate) fn list<'de, D, T>(d: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Ok(Option::<Vec<T>>::deserialize(d)?.unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    #[derive(Deserialize, Debug, PartialEq)]
    struct T {
        #[serde(default, deserialize_with = "super::opt_int")]
        u: Option<u64>,
        #[serde(default, deserialize_with = "super::opt_int")]
        i: Option<i64>,
        #[serde(default, deserialize_with = "super::opt_text")]
        s: Option<String>,
        #[serde(default, deserialize_with = "super::opt_flag")]
        f: Option<bool>,
        #[serde(default, deserialize_with = "super::list")]
        l: Vec<u8>,
    }

    fn t(s: &str) -> Result<T, serde_json::Error> {
        serde_json::from_str(s)
    }

    #[test]
    fn integers_as_numbers_strings_or_nothing() {
        assert_eq!(t(r#"{"u":5,"i":-1}"#).unwrap().u, Some(5));
        assert_eq!(t(r#"{"i":-1}"#).unwrap().i, Some(-1));
        assert_eq!(t(r#"{"u":" 6 ","i":"-7"}"#).unwrap().i, Some(-7));
        assert_eq!(t(r#"{"u":null,"i":""}"#).unwrap(), t("{}").unwrap());
        let big = format!(r#"{{"u":{}}}"#, u64::MAX);
        assert_eq!(t(&big).unwrap().u, Some(u64::MAX));
        for bad in [
            r#"{"u":-1}"#,
            r#"{"u":1.5}"#,
            r#"{"u":"x"}"#,
            r#"{"u":true}"#,
            r#"{"i":18446744073709551615}"#,
        ] {
            assert!(t(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn text_as_strings_or_numbers() {
        assert_eq!(t(r#"{"s":"0012"}"#).unwrap().s.as_deref(), Some("0012"));
        assert_eq!(t(r#"{"s":123456}"#).unwrap().s.as_deref(), Some("123456"));
        assert_eq!(t(r#"{"s":" "}"#).unwrap().s, None);
        assert!(t(r#"{"s":[]}"#).is_err());
    }

    #[test]
    fn flags_and_lists() {
        for (json, want) in [
            (r#"{"f":"1"}"#, Some(true)),
            (r#"{"f":0}"#, Some(false)),
            (r#"{"f":true}"#, Some(true)),
            (r#"{"f":""}"#, None),
            (r#"{"f":null}"#, None),
        ] {
            assert_eq!(t(json).unwrap().f, want, "{json}");
        }
        for bad in [r#"{"f":2}"#, r#"{"f":"yes"}"#, r#"{"f":[]}"#] {
            assert!(t(bad).is_err(), "{bad}");
        }
        assert_eq!(t(r#"{"l":null}"#).unwrap().l, Vec::<u8>::new());
        assert_eq!(t(r#"{"l":[1,2]}"#).unwrap().l, vec![1, 2]);
    }
}
