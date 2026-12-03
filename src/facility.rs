// Copyright (c) 2026 Faraz Vahedi <kfv@FreeBSD.org>
//
// SPDX-License-Identifier: BSD-2-Clause

//! Enquiries (وب‌سرویس‌های استعلامی) on `api.zibal.ir/v1/facility`: IBAN,
//! card and account ownership and conversions, identity, Shahkar, postal
//! codes, the national card, and name transliteration.
//!
//! Each is billed per call and answers with personal data: keep the
//! answers out of logs.

use std::fmt;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::de::{opt_flag, opt_int, opt_text};

/// An account's holder and numbers, as the IBAN, card and account
/// enquiries give them.  Each enquiry fills what it knows.
#[derive(Debug, Clone, PartialEq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct AccountOwner {
    /// `name`: the holder's name.
    #[serde(deserialize_with = "opt_text")]
    pub name: Option<String>,
    /// `IBAN`.
    #[serde(rename = "IBAN", alias = "iban", deserialize_with = "opt_text")]
    pub iban: Option<String>,
    /// `bankName`.
    #[serde(deserialize_with = "opt_text")]
    pub bank_name: Option<String>,
    /// `bankAccount`: the account number.
    #[serde(deserialize_with = "opt_text")]
    pub bank_account: Option<String>,
    /// Any other fields Zibal sent.  The guide doesn't show the answer to
    /// the IBAN enquiry, with or without `separated`; what it carries
    /// beyond the fields above is here.
    #[serde(flatten)]
    pub other: Map<String, Value>,
}

/// A person, as the identity enquiry gives them.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Identity {
    /// `matched`: whether the national code and birth date belong
    /// together.
    #[serde(deserialize_with = "opt_flag")]
    pub matched: Option<bool>,
    /// `firstName`.
    #[serde(deserialize_with = "opt_text")]
    pub first_name: Option<String>,
    /// `lastName`.
    #[serde(deserialize_with = "opt_text")]
    pub last_name: Option<String>,
    /// `fatherName`.
    #[serde(deserialize_with = "opt_text")]
    pub father_name: Option<String>,
    /// `alive`.
    #[serde(deserialize_with = "opt_flag")]
    pub alive: Option<bool>,
    /// `gender`, if asked for.  The guide doesn't say how it is coded.
    #[serde(deserialize_with = "opt_int")]
    pub gender: Option<i64>,
}

/// An address, as the postal code enquiry gives it.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct Address {
    /// `province`.
    #[serde(deserialize_with = "opt_text")]
    pub province: Option<String>,
    /// `town`.
    #[serde(deserialize_with = "opt_text")]
    pub town: Option<String>,
    /// `district`.
    #[serde(deserialize_with = "opt_text")]
    pub district: Option<String>,
    /// `street`: the main street.
    #[serde(deserialize_with = "opt_text")]
    pub street: Option<String>,
    /// `street2`: the side street.
    #[serde(rename = "street2", deserialize_with = "opt_text")]
    pub street2: Option<String>,
    /// `number`: the building number.
    #[serde(deserialize_with = "opt_text")]
    pub number: Option<String>,
    /// `floor`.
    #[serde(deserialize_with = "opt_text")]
    pub floor: Option<String>,
    /// `sideFloor`: the unit.
    #[serde(deserialize_with = "opt_text")]
    pub side_floor: Option<String>,
    /// `buildingName`.
    #[serde(deserialize_with = "opt_text")]
    pub building_name: Option<String>,
    /// `description`.
    #[serde(deserialize_with = "opt_text")]
    pub description: Option<String>,
}

/// What the national card OCR read.  The front gives the holder; the back
/// gives the serial and the national code.
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
#[non_exhaustive]
pub struct NationalCard {
    /// `result`: whether the card was read.
    #[serde(rename = "result", deserialize_with = "opt_flag")]
    pub read: Option<bool>,
    /// `firstName`.
    #[serde(deserialize_with = "opt_text")]
    pub first_name: Option<String>,
    /// `lastName`.
    #[serde(deserialize_with = "opt_text")]
    pub last_name: Option<String>,
    /// `fatherName`.
    #[serde(deserialize_with = "opt_text")]
    pub father_name: Option<String>,
    /// `nationalCode`.
    #[serde(deserialize_with = "opt_text")]
    pub national_code: Option<String>,
    /// `birthDate`, in the Persian calendar.
    #[serde(deserialize_with = "opt_text")]
    pub birth_date: Option<String>,
    /// `expirationDate`.
    #[serde(deserialize_with = "opt_text")]
    pub expiration_date: Option<String>,
    /// `facePhoto`: the holder's photo, in Base64.
    #[serde(deserialize_with = "opt_text")]
    pub face_photo: Option<String>,
    /// `city`.
    #[serde(deserialize_with = "opt_text")]
    pub city: Option<String>,
    /// `province`.
    #[serde(deserialize_with = "opt_text")]
    pub province: Option<String>,
    /// `serialCard`: the card's serial.
    #[serde(deserialize_with = "opt_text")]
    pub serial_card: Option<String>,
}

/// An image for the national card OCR: one side of the card.
#[derive(Clone, PartialEq, Eq)]
pub struct Image {
    file_name: String,
    content_type: String,
    bytes: Vec<u8>,
}

impl Image {
    /// An image under `file_name`, of MIME type `content_type`, e.g.
    /// `image/jpeg`.  Neither may be empty or hold a quote, a backslash
    /// or a line break, which would break the form.
    pub fn new(
        file_name: impl Into<String>,
        content_type: impl Into<String>,
        bytes: Vec<u8>,
    ) -> Result<Self, crate::Error> {
        let (file_name, content_type) = (file_name.into(), content_type.into());
        let clean = |s: &str| {
            !s.is_empty()
                && !s.chars().any(|c| matches!(c, '"' | '\\' | '\r' | '\n'))
        };
        if !clean(&file_name) || !clean(&content_type) {
            return Err(crate::Error::InvalidArgument(
                "image file name or type can't go in a form",
            ));
        }
        Ok(Image {
            file_name,
            content_type,
            bytes,
        })
    }

    /// The file name.
    pub fn file_name(&self) -> &str {
        &self.file_name
    }

    /// The MIME type.
    pub fn content_type(&self) -> &str {
        &self.content_type
    }

    /// The image.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }
}

impl fmt::Debug for Image {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Image")
            .field("file_name", &self.file_name)
            .field("content_type", &self.content_type)
            .field("len", &self.bytes.len())
            .finish()
    }
}

/// Bank codes for [`Client::account_to_iban`], per the guide's table.
///
/// [`Client::account_to_iban`]: crate::Client::account_to_iban
pub mod bank_code {
    /// صنعت و معدن.
    pub const SANAT_VA_MADAN: &str = "011";
    /// ملت.
    pub const MELLAT: &str = "012";
    /// رفاه.
    pub const REFAH: &str = "013";
    /// مسکن.
    pub const MASKAN: &str = "014";
    /// سپه.
    pub const SEPAH: &str = "015";
    /// کشاورزی.
    pub const KESHAVARZI: &str = "016";
    /// ملی.
    pub const MELLI: &str = "017";
    /// تجارت.
    pub const TEJARAT: &str = "018";
    /// صادرات.
    pub const SADERAT: &str = "019";
    /// توسعه صادرات.
    pub const TOSEE_SADERAT: &str = "020";
    /// پست بانک.
    pub const POST_BANK: &str = "021";
    /// توسعه تعاون.
    pub const TOSEE_TAAVON: &str = "022";
    /// قوامین.
    pub const GHAVAMIN: &str = "052";
    /// کارآفرین.
    pub const KARAFARIN: &str = "053";
    /// پارسیان.
    pub const PARSIAN: &str = "054";
    /// اقتصاد نوین.
    pub const EGHTESAD_NOVIN: &str = "055";
    /// سامان.
    pub const SAMAN: &str = "056";
    /// پاسارگاد.
    pub const PASARGAD: &str = "057";
    /// سرمایه.
    pub const SARMAYEH: &str = "058";
    /// سینا.
    pub const SINA: &str = "059";
    /// قرض الحسنه مهر.
    pub const MEHR: &str = "060";
    /// شهر.
    pub const SHAHR: &str = "061";
    /// آینده.
    pub const AYANDEH: &str = "062";
    /// انصار.
    pub const ANSAR: &str = "063";
    /// حکمت ایرانیان.
    pub const HEKMAT_IRANIAN: &str = "065";
    /// دی.
    pub const DEY: &str = "066";
    /// ایران زمین.
    pub const IRAN_ZAMIN: &str = "069";
    /// رسالت.
    pub const RESALAT: &str = "070";
    /// موسسه اعتباری کوثر.
    pub const KOWSAR: &str = "073";
    /// خاورمیانه.
    pub const KHAVARMIANEH: &str = "078";
    /// موسسه اعتباری نور.
    pub const NOOR: &str = "080";
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn images() {
        let i = Image::new("front.jpg", "image/jpeg", vec![0; 3]).unwrap();
        assert!(format!("{i:?}").contains("len: 3"));
        for (n, t) in [("", "image/jpeg"), ("a\"b", "x"), ("a", "x\r\ny")] {
            assert!(Image::new(n, t, Vec::new()).is_err(), "{n:?} {t:?}");
        }
    }

    #[test]
    fn owners_keep_what_they_dont_know() {
        let o: AccountOwner = serde_json::from_str(
            r#"{"name":"x","IBAN":"IR70","bankName":"آینده",
                "firstName":"a","lastName":"b"}"#,
        )
        .unwrap();
        assert_eq!(o.iban.as_deref(), Some("IR70"));
        assert_eq!(o.other["firstName"], "a");
        assert_eq!(o.other.len(), 2);
    }
}
