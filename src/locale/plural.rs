//! CLDR's cardinal plural rules: which form of a word a number takes ("1
//! item", "2 items"; Russian's "1 файл", "2 файла", "5 файлов").
//!
//! The rules are the `intl` crate's (`intl::plural`), compiled from CLDR's
//! own table: every language CLDR has rules for, with its one regional
//! variant (European Portuguese). What is kept here is what a language
//! CLDR has no rules for gets: English's, the commonest.

use intl::plural::{PluralCategory as Cldr, PluralOperands, plural_category};

/// The plural category a number falls in, in a language: CLDR's six.
/// Every language uses [`Other`](Self::Other); English uses `One` too,
/// Arabic all six.
///
/// ```
/// use stipple::locale::{Locale, PluralCategory};
/// assert_eq!(Locale::new("en").plural(1.0), PluralCategory::One);
/// assert_eq!(Locale::new("en").plural(2.0), PluralCategory::Other);
/// assert_eq!(Locale::new("ru").plural(3.0), PluralCategory::Few);
/// assert_eq!(Locale::new("ru").plural(5.0), PluralCategory::Many);
/// ```
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PluralCategory {
    Zero,
    One,
    Two,
    Few,
    Many,
    Other,
}

impl PluralCategory {
    /// The category's CLDR name: `"zero"`, `"one"`, `"two"`, `"few"`,
    /// `"many"` or `"other"` (what a [`Catalog`](super::Catalog) key ends in).
    pub fn name(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }
}

/// CLDR's plural operands of a decimal number as written.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Operands {
    /// The integer digits (`i`).
    i: u64,
    /// The number of visible fraction digits, trailing zeros included (`v`).
    v: u32,
    /// The visible fraction digits as an integer (`f`).
    f: u64,
    /// The same without trailing zeros (`t`).
    t: u64,
}

impl Operands {
    /// The operands of a number written as `text` (`"1"`, `"1.50"`,
    /// `"-3"`); the sign is ignored.
    pub(crate) fn parse(text: &str) -> Self {
        let text = text.trim().trim_start_matches(['-', '+']);
        let (int, frac) = text.split_once('.').unwrap_or((text, ""));
        let digits = |s: &str| {
            s.bytes().filter(u8::is_ascii_digit).fold(0u64, |acc, d| {
                acc.wrapping_mul(10).wrapping_add(u64::from(d - b'0'))
            })
        };
        let frac: String = frac.chars().filter(char::is_ascii_digit).take(18).collect();
        let trimmed = frac.trim_end_matches('0');
        Self {
            i: digits(int),
            v: frac.len() as u32,
            f: digits(&frac),
            t: digits(trimmed),
        }
    }

    /// The operands of `n` as Rust writes it (shortest round trip: `1.5`, `2`).
    pub(crate) fn from_f64(n: f64) -> Self {
        if !n.is_finite() {
            return Self::parse("0.1"); // "other" everywhere but where 0.1 isn't
        }
        Self::parse(&format!("{}", n.abs()))
    }

    /// The operands as `intl` takes them.
    fn cldr(self) -> PluralOperands {
        let Self { i, v, f, t } = self;
        // The fraction digits that aren't trailing zeros (`w`).
        let (mut w, mut digits) = (v, f);
        while w > 0 && digits % 10 == 0 {
            digits /= 10;
            w -= 1;
        }
        PluralOperands {
            n: i as f64 + f as f64 / 10f64.powi(v as i32),
            i,
            v,
            w,
            f,
            t,
            c: 0,
        }
    }
}

/// The languages CLDR gives one form for every number (no rule tells 1
/// from 2 in Japanese). `intl` answers "other" for them, as it does for a
/// language it has no rules for: this list tells the two apart.
const ONE_FORM: &[&str] = &[
    "ja", "zh", "ko", "vi", "th", "id", "ms", "lo", "my", "km", "yue", "bo", "jv", "jw", "su",
    "yo", "ig", "to", "wo", "ii", "sah", "bm", "dz", "hnj", "jbo", "kde", "kea", "lkt", "nqo",
    "osa", "ses", "sg", "tpi",
];

/// The category of `o` in `lang` (a lowercase primary language subtag;
/// `region` tells European Portuguese from Brazilian).
pub(crate) fn category(lang: &str, region: Option<&str>, o: Operands) -> PluralCategory {
    let ops = o.cldr();
    // `intl` looks the whole tag up, then the language alone.
    let mut tag = [0u8; 16];
    let cldr = match region {
        Some(region) if lang.len() + 1 + region.len() <= tag.len() => {
            let len = lang.len() + 1 + region.len();
            tag[..lang.len()].copy_from_slice(lang.as_bytes());
            tag[lang.len()] = b'-';
            tag[lang.len() + 1..len].copy_from_slice(region.as_bytes());
            plural_category(std::str::from_utf8(&tag[..len]).unwrap_or(lang), &ops)
        }
        _ => plural_category(lang, &ops),
    };
    match cldr {
        Cldr::Zero => PluralCategory::Zero,
        Cldr::One => PluralCategory::One,
        Cldr::Two => PluralCategory::Two,
        Cldr::Few => PluralCategory::Few,
        Cldr::Many => PluralCategory::Many,
        // Every language CLDR has rules for puts 1 in "one": "other" for 1
        // is a language with one form, or one CLDR has no rules for.
        // English's rule is the commonest; a language without one of its
        // own gets it.
        Cldr::Other if o.i == 1 && o.v == 0 && !ONE_FORM.contains(&lang) => PluralCategory::One,
        Cldr::Other => PluralCategory::Other,
    }
}

#[cfg(test)]
mod tests {
    use super::PluralCategory::*;
    use super::*;

    fn cat(lang: &str, n: &str) -> PluralCategory {
        category(lang, None, Operands::parse(n))
    }

    #[test]
    fn operands() {
        let o = Operands::parse("-1.50");
        assert_eq!((o.i, o.v, o.f, o.t), (1, 2, 50, 5));
        assert_eq!(Operands::from_f64(2.0), Operands::parse("2"));
        assert_eq!(Operands::from_f64(0.25), Operands::parse("0.25"));
    }

    #[test]
    fn english_and_german() {
        for lang in ["en", "de", "nl", "sv"] {
            assert_eq!(cat(lang, "1"), One);
            assert_eq!(cat(lang, "0"), Other);
            assert_eq!(cat(lang, "2"), Other);
            assert_eq!(cat(lang, "1.0"), Other); // "1.0 items"
        }
    }

    #[test]
    fn french_portuguese_spanish() {
        assert_eq!(cat("fr", "0"), One);
        assert_eq!(cat("fr", "1.5"), One);
        assert_eq!(cat("fr", "2"), Other);
        assert_eq!(cat("fr", "1000000"), Many);
        assert_eq!(cat("pt", "0"), One);
        assert_eq!(category("pt", Some("PT"), Operands::parse("0")), Other);
        assert_eq!(cat("es", "1"), One);
        assert_eq!(cat("es", "0"), Other);
        assert_eq!(cat("es", "2000000"), Many);
        assert_eq!(cat("it", "1"), One);
    }

    #[test]
    fn slavic() {
        for lang in ["ru", "uk"] {
            assert_eq!(cat(lang, "1"), One);
            assert_eq!(cat(lang, "21"), One);
            assert_eq!(cat(lang, "11"), Many);
            assert_eq!(cat(lang, "2"), Few);
            assert_eq!(cat(lang, "24"), Few);
            assert_eq!(cat(lang, "12"), Many);
            assert_eq!(cat(lang, "5"), Many);
            assert_eq!(cat(lang, "0"), Many);
            assert_eq!(cat(lang, "1.5"), Other);
        }
        assert_eq!(cat("pl", "1"), One);
        assert_eq!(cat("pl", "22"), Few);
        assert_eq!(cat("pl", "21"), Many);
        assert_eq!(cat("pl", "1.5"), Other);
        assert_eq!(cat("cs", "1"), One);
        assert_eq!(cat("cs", "3"), Few);
        assert_eq!(cat("cs", "5"), Other);
        assert_eq!(cat("cs", "1.5"), Many);
    }

    #[test]
    fn arabic_and_hebrew() {
        let ar: Vec<_> = ["0", "1", "2", "3", "11", "100", "102", "111"]
            .iter()
            .map(|n| cat("ar", n))
            .collect();
        assert_eq!(ar, [Zero, One, Two, Few, Many, Other, Other, Many]);
        assert_eq!(cat("he", "1"), One);
        assert_eq!(cat("he", "2"), Two);
        assert_eq!(cat("he", "3"), Other);
        assert_eq!(cat("he", "20"), Other);
    }

    #[test]
    fn east_asian_and_turkish() {
        for lang in ["ja", "zh", "ko"] {
            assert_eq!(cat(lang, "1"), Other);
        }
        assert_eq!(cat("tr", "1"), One);
        assert_eq!(cat("tr", "2"), Other);
    }

    #[test]
    fn what_cldr_s_table_has_and_the_rules_kept_by_hand_did_not() {
        // "1.0" is singular where the rule is "n is 1" (Luxembourgish,
        // Nynorsk), not "one and no decimals" (English).
        for lang in ["lb", "nn"] {
            assert_eq!(cat(lang, "1"), One);
            assert_eq!(cat(lang, "1.0"), One);
            assert_eq!(cat(lang, "2"), Other);
        }
        // Romanian: 101 takes the form 2 to 19 take, not 120's.
        assert_eq!(cat("ro", "1"), One);
        assert_eq!(cat("ro", "19"), Few);
        assert_eq!(cat("ro", "101"), Few);
        assert_eq!(cat("ro", "120"), Other);
        // Languages that had English's rule for want of their own.
        assert_eq!(cat("hy", "0"), One); // Armenian: 0 and 1
        assert_eq!(cat("mk", "21"), One); // Macedonian: 1, 21, 31
        assert_eq!(cat("mk", "11"), Other);
        assert_eq!(cat("mt", "5"), Few); // Maltese: 2 to 10
        assert_eq!(cat("mt", "15"), Many);
        assert_eq!(cat("gd", "2"), Two); // Scottish Gaelic: 2 and 12
        assert_eq!(cat("gd", "12"), Two);
        assert_eq!(cat("gd", "3"), Few);
        assert_eq!(cat("dsb", "102"), Two); // Lower Sorbian
        assert_eq!(cat("br", "1000000"), Many); // Breton
        assert_eq!(cat("kw", "0"), Zero); // Cornish
    }

    #[test]
    fn a_language_cldr_has_no_rules_for_gets_english_s() {
        // Latin, Klingon, a private tag: "1 item", "2 items".
        for lang in ["la", "tlh", "x", ""] {
            assert_eq!(cat(lang, "1"), One, "{lang}");
            assert_eq!(cat(lang, "1.0"), Other, "{lang}");
            assert_eq!(cat(lang, "0"), Other, "{lang}");
            assert_eq!(cat(lang, "2"), Other, "{lang}");
        }
        // A language with one form isn't one of them.
        for lang in ["ja", "zh", "ko", "vi", "th", "id", "ms", "yue"] {
            for n in ["0", "1", "2", "1.5"] {
                assert_eq!(cat(lang, n), Other, "{lang} {n}");
            }
        }
        // And every language that has rules has "one" for 1 (what tells an
        // unknown language's "other" from a known one's), whichever way
        // its rule is written.
        for lang in [
            "en", "fr", "ru", "pl", "cs", "sl", "lt", "lv", "ro", "ar", "he", "ga", "cy", "fil",
            "is", "da", "hi", "si", "mk", "mt", "gd", "gv", "br", "kw", "se", "dsb", "tzm", "ksh",
            "lag", "shi", "ceb", "prg", "sgs", "iu", "naq", "ak", "ti",
        ] {
            assert_eq!(cat(lang, "1"), One, "{lang}");
        }
    }

    #[test]
    fn the_region_matters_to_portuguese_alone() {
        let with = |lang, region, n| category(lang, Some(region), Operands::parse(n));
        // Brazilian: 0 and 1.5 are singular; European: 1 alone.
        assert_eq!(with("pt", "BR", "0"), One);
        assert_eq!(with("pt", "PT", "0"), Other);
        assert_eq!(with("pt", "PT", "1"), One);
        assert_eq!(with("pt", "PT", "1000000"), Many);
        assert_eq!(with("en", "GB", "1"), One);
        assert_eq!(with("ru", "UA", "3"), Few);
        assert_eq!(with("ja", "JP", "1"), Other);
        // A region too long to be one is left out.
        assert_eq!(with("fr", "a-very-long-subtag", "0"), One);
    }

    #[test]
    fn the_operands_intl_is_given() {
        let o = Operands::parse("1.50").cldr();
        assert_eq!((o.n, o.i, o.v, o.w, o.f, o.t), (1.5, 1, 2, 1, 50, 5));
        let o = Operands::parse("3").cldr();
        assert_eq!((o.n, o.i, o.v, o.w, o.f, o.t), (3.0, 3, 0, 0, 0, 0));
        let o = Operands::parse("0.00").cldr();
        assert_eq!((o.n, o.i, o.v, o.w, o.f, o.t), (0.0, 0, 2, 0, 0, 0));
        let o = Operands::parse("12.305").cldr();
        assert_eq!((o.i, o.v, o.w, o.f, o.t), (12, 3, 3, 305, 305));
        assert!((o.n - 12.305).abs() < 1e-9);
    }
}
