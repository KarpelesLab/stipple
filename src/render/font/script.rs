//! Which script a character is written in, and what that script is called
//! in each place a font for it is looked up: the generic family name
//! [`Font::from_family`](crate::render::Font::from_family) takes
//! (`"arabic"`, `"thai"`), the ISO 15924 code Android's `fonts.xml` tags its
//! families with (`und-Arab`), and the bit a font's `OS/2` table declares the
//! script's block with.
//!
//! The script of a character is Unicode's `Script` property, from `intl`'s
//! tables (the ones shaping and line breaking already use).

use intl::unicode::script::{Script as Property, script};

/// A script with a fallback family of its own.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Script {
    /// The generic family name: Unicode's name for the script in lower
    /// case, without spaces (family names are compared that way).
    pub key: &'static str,
    /// Unicode's name for it (the `Script` property's long value).
    pub unicode: &'static str,
    /// Its ISO 15924 code.
    pub iso: &'static str,
    /// The `OS/2.ulUnicodeRange` bit of its main block, [`NONE`] for the
    /// scripts encoded since that list was last extended (Unicode 5.1).
    os2: u8,
}

/// No `OS/2` range bit.
const NONE: u8 = u8::MAX;

impl Script {
    /// The `OS/2.ulUnicodeRange` bit a font declares this script with, for
    /// the scripts that have one.
    pub(crate) fn os2_bit(&self) -> Option<u8> {
        (self.os2 != NONE).then_some(self.os2)
    }

    /// A letter any font for the script has, for the scripts most written:
    /// what a family asked for by the script's name is checked with, a font
    /// declaring a script being no proof it has its letters (DejaVu Sans
    /// declares Thai for the baht sign alone).
    pub(crate) fn letter(&self) -> Option<char> {
        Some(match self.key {
            "arabic" => 'ب',
            "armenian" => 'ա',
            "bengali" => 'ক',
            "canadianaboriginal" => 'ᐁ',
            "cherokee" => 'Ꭰ',
            "devanagari" => 'क',
            "ethiopic" => 'ሀ',
            "georgian" => 'ა',
            "gujarati" => 'ક',
            "gurmukhi" => 'ਕ',
            "hebrew" => 'א',
            "kannada" => 'ಕ',
            "khmer" => 'ក',
            "lao" => 'ກ',
            "malayalam" => 'ക',
            "mongolian" => 'ᠠ',
            "myanmar" => 'က',
            "oriya" => 'କ',
            "sinhala" => 'ක',
            "syriac" => 'ܐ',
            "tamil" => 'க',
            "telugu" => 'క',
            "thaana" => 'ހ',
            "thai" => 'ก',
            "tibetan" => 'ཀ',
            "tifinagh" => 'ⴰ',
            _ => return None,
        })
    }
}

const fn row(key: &'static str, unicode: &'static str, iso: &'static str, os2: u8) -> Script {
    Script {
        key,
        unicode,
        iso,
        os2,
    }
}

/// How a character finds a system fallback font (see
/// [`system_fallback_for`](super::system_fallback_for)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Writing {
    /// No script of its own: symbols, punctuation and digits every script
    /// shares, and combining marks.
    Shared,
    /// Latin, Greek or Cyrillic: what the system's sans-serif covers.
    Lgc,
    /// Han, kana or bopomofo: the `cjk` family.
    Cjk,
    /// Hangul: the `cjk` family where it's pan-CJK, a Korean one otherwise.
    Hangul,
    /// Any other script: its own family.
    Script(&'static Script),
}

/// How `c` is written.
pub(crate) fn of(c: char) -> Writing {
    match script(c) {
        Property::Common | Property::Inherited | Property::Unknown => Writing::Shared,
        Property::Latin | Property::Greek | Property::Cyrillic => Writing::Lgc,
        Property::Han | Property::Hiragana | Property::Katakana | Property::Bopomofo => {
            Writing::Cjk
        }
        Property::Hangul => Writing::Hangul,
        other => {
            let name = other.long_name();
            SCRIPTS
                .binary_search_by(|s| s.unicode.cmp(name))
                .map_or(Writing::Shared, |at| Writing::Script(&SCRIPTS[at]))
        }
    }
}

/// The script whose generic family name is `key` (already lower case and
/// without spaces).
pub(crate) fn by_key(key: &str) -> Option<&'static Script> {
    SCRIPTS.iter().find(|s| s.key == key)
}

/// Every script but the ones [`Writing`] sends elsewhere, sorted by Unicode
/// name. The names and codes are Unicode 17's (`PropertyValueAliases.txt`);
/// the bits are the OpenType specification's `ulUnicodeRange` list.
static SCRIPTS: &[Script] = &[
    row("adlam", "Adlam", "Adlm", NONE),
    row("ahom", "Ahom", "Ahom", NONE),
    row(
        "anatolianhieroglyphs",
        "Anatolian_Hieroglyphs",
        "Hluw",
        NONE,
    ),
    row("arabic", "Arabic", "Arab", 13),
    row("armenian", "Armenian", "Armn", 10),
    row("avestan", "Avestan", "Avst", NONE),
    row("balinese", "Balinese", "Bali", 27),
    row("bamum", "Bamum", "Bamu", NONE),
    row("bassavah", "Bassa_Vah", "Bass", NONE),
    row("batak", "Batak", "Batk", NONE),
    row("bengali", "Bengali", "Beng", 16),
    row("beriaerfe", "Beria_Erfe", "Berf", NONE),
    row("bhaiksuki", "Bhaiksuki", "Bhks", NONE),
    row("brahmi", "Brahmi", "Brah", NONE),
    row("braille", "Braille", "Brai", 82),
    row("buginese", "Buginese", "Bugi", 96),
    row("buhid", "Buhid", "Buhd", 84),
    row("canadianaboriginal", "Canadian_Aboriginal", "Cans", 77),
    row("carian", "Carian", "Cari", 121),
    row("caucasianalbanian", "Caucasian_Albanian", "Aghb", NONE),
    row("chakma", "Chakma", "Cakm", NONE),
    row("cham", "Cham", "Cham", 118),
    row("cherokee", "Cherokee", "Cher", 76),
    row("chorasmian", "Chorasmian", "Chrs", NONE),
    row("coptic", "Coptic", "Copt", 8),
    row("cuneiform", "Cuneiform", "Xsux", 110),
    row("cypriot", "Cypriot", "Cprt", 107),
    row("cyprominoan", "Cypro_Minoan", "Cpmn", NONE),
    row("deseret", "Deseret", "Dsrt", 87),
    row("devanagari", "Devanagari", "Deva", 15),
    row("divesakuru", "Dives_Akuru", "Diak", NONE),
    row("dogra", "Dogra", "Dogr", NONE),
    row("duployan", "Duployan", "Dupl", NONE),
    row("egyptianhieroglyphs", "Egyptian_Hieroglyphs", "Egyp", NONE),
    row("elbasan", "Elbasan", "Elba", NONE),
    row("elymaic", "Elymaic", "Elym", NONE),
    row("ethiopic", "Ethiopic", "Ethi", 75),
    row("garay", "Garay", "Gara", NONE),
    row("georgian", "Georgian", "Geor", 26),
    row("glagolitic", "Glagolitic", "Glag", 97),
    row("gothic", "Gothic", "Goth", 86),
    row("grantha", "Grantha", "Gran", NONE),
    row("gujarati", "Gujarati", "Gujr", 18),
    row("gunjalagondi", "Gunjala_Gondi", "Gong", NONE),
    row("gurmukhi", "Gurmukhi", "Guru", 17),
    row("gurungkhema", "Gurung_Khema", "Gukh", NONE),
    row("hanifirohingya", "Hanifi_Rohingya", "Rohg", NONE),
    row("hanunoo", "Hanunoo", "Hano", 84),
    row("hatran", "Hatran", "Hatr", NONE),
    row("hebrew", "Hebrew", "Hebr", 11),
    row("imperialaramaic", "Imperial_Aramaic", "Armi", NONE),
    row(
        "inscriptionalpahlavi",
        "Inscriptional_Pahlavi",
        "Phli",
        NONE,
    ),
    row(
        "inscriptionalparthian",
        "Inscriptional_Parthian",
        "Prti",
        NONE,
    ),
    row("javanese", "Javanese", "Java", NONE),
    row("kaithi", "Kaithi", "Kthi", NONE),
    row("kannada", "Kannada", "Knda", 22),
    row("kawi", "Kawi", "Kawi", NONE),
    row("kayahli", "Kayah_Li", "Kali", 116),
    row("kharoshthi", "Kharoshthi", "Khar", 108),
    row("khitansmallscript", "Khitan_Small_Script", "Kits", NONE),
    row("khmer", "Khmer", "Khmr", 80),
    row("khojki", "Khojki", "Khoj", NONE),
    row("khudawadi", "Khudawadi", "Sind", NONE),
    row("kiratrai", "Kirat_Rai", "Krai", NONE),
    row("lao", "Lao", "Laoo", 25),
    row("lepcha", "Lepcha", "Lepc", 113),
    row("limbu", "Limbu", "Limb", 93),
    row("lineara", "Linear_A", "Lina", NONE),
    row("linearb", "Linear_B", "Linb", 101),
    row("lisu", "Lisu", "Lisu", NONE),
    row("lycian", "Lycian", "Lyci", 121),
    row("lydian", "Lydian", "Lydi", 121),
    row("mahajani", "Mahajani", "Mahj", NONE),
    row("makasar", "Makasar", "Maka", NONE),
    row("malayalam", "Malayalam", "Mlym", 23),
    row("mandaic", "Mandaic", "Mand", NONE),
    row("manichaean", "Manichaean", "Mani", NONE),
    row("marchen", "Marchen", "Marc", NONE),
    row("masaramgondi", "Masaram_Gondi", "Gonm", NONE),
    row("medefaidrin", "Medefaidrin", "Medf", NONE),
    row("meeteimayek", "Meetei_Mayek", "Mtei", NONE),
    row("mendekikakui", "Mende_Kikakui", "Mend", NONE),
    row("meroiticcursive", "Meroitic_Cursive", "Merc", NONE),
    row("meroitichieroglyphs", "Meroitic_Hieroglyphs", "Mero", NONE),
    row("miao", "Miao", "Plrd", NONE),
    row("modi", "Modi", "Modi", NONE),
    row("mongolian", "Mongolian", "Mong", 81),
    row("mro", "Mro", "Mroo", NONE),
    row("multani", "Multani", "Mult", NONE),
    row("myanmar", "Myanmar", "Mymr", 74),
    row("nabataean", "Nabataean", "Nbat", NONE),
    row("nagmundari", "Nag_Mundari", "Nagm", NONE),
    row("nandinagari", "Nandinagari", "Nand", NONE),
    row("newtailue", "New_Tai_Lue", "Talu", 95),
    row("newa", "Newa", "Newa", NONE),
    row("nko", "Nko", "Nkoo", 14),
    row("nushu", "Nushu", "Nshu", NONE),
    row(
        "nyiakengpuachuehmong",
        "Nyiakeng_Puachue_Hmong",
        "Hmnp",
        NONE,
    ),
    row("ogham", "Ogham", "Ogam", 78),
    row("olchiki", "Ol_Chiki", "Olck", 114),
    row("olonal", "Ol_Onal", "Onao", NONE),
    row("oldhungarian", "Old_Hungarian", "Hung", NONE),
    row("olditalic", "Old_Italic", "Ital", 85),
    row("oldnortharabian", "Old_North_Arabian", "Narb", NONE),
    row("oldpermic", "Old_Permic", "Perm", NONE),
    row("oldpersian", "Old_Persian", "Xpeo", 104),
    row("oldsogdian", "Old_Sogdian", "Sogo", NONE),
    row("oldsoutharabian", "Old_South_Arabian", "Sarb", NONE),
    row("oldturkic", "Old_Turkic", "Orkh", NONE),
    row("olduyghur", "Old_Uyghur", "Ougr", NONE),
    row("oriya", "Oriya", "Orya", 19),
    row("osage", "Osage", "Osge", NONE),
    row("osmanya", "Osmanya", "Osma", 106),
    row("pahawhhmong", "Pahawh_Hmong", "Hmng", NONE),
    row("palmyrene", "Palmyrene", "Palm", NONE),
    row("paucinhau", "Pau_Cin_Hau", "Pauc", NONE),
    row("phagspa", "Phags_Pa", "Phag", 53),
    row("phoenician", "Phoenician", "Phnx", 58),
    row("psalterpahlavi", "Psalter_Pahlavi", "Phlp", NONE),
    row("rejang", "Rejang", "Rjng", 117),
    row("runic", "Runic", "Runr", 79),
    row("samaritan", "Samaritan", "Samr", NONE),
    row("saurashtra", "Saurashtra", "Saur", 115),
    row("sharada", "Sharada", "Shrd", NONE),
    row("shavian", "Shavian", "Shaw", 105),
    row("siddham", "Siddham", "Sidd", NONE),
    row("sidetic", "Sidetic", "Sidt", NONE),
    row("signwriting", "SignWriting", "Sgnw", NONE),
    row("sinhala", "Sinhala", "Sinh", 73),
    row("sogdian", "Sogdian", "Sogd", NONE),
    row("sorasompeng", "Sora_Sompeng", "Sora", NONE),
    row("soyombo", "Soyombo", "Soyo", NONE),
    row("sundanese", "Sundanese", "Sund", 112),
    row("sunuwar", "Sunuwar", "Sunu", NONE),
    row("sylotinagri", "Syloti_Nagri", "Sylo", 100),
    row("syriac", "Syriac", "Syrc", 71),
    row("tagalog", "Tagalog", "Tglg", 84),
    row("tagbanwa", "Tagbanwa", "Tagb", 84),
    row("taile", "Tai_Le", "Tale", 94),
    row("taitham", "Tai_Tham", "Lana", NONE),
    row("taiviet", "Tai_Viet", "Tavt", NONE),
    row("taiyo", "Tai_Yo", "Tayo", NONE),
    row("takri", "Takri", "Takr", NONE),
    row("tamil", "Tamil", "Taml", 20),
    row("tangsa", "Tangsa", "Tnsa", NONE),
    row("tangut", "Tangut", "Tang", NONE),
    row("telugu", "Telugu", "Telu", 21),
    row("thaana", "Thaana", "Thaa", 72),
    row("thai", "Thai", "Thai", 24),
    row("tibetan", "Tibetan", "Tibt", 70),
    row("tifinagh", "Tifinagh", "Tfng", 98),
    row("tirhuta", "Tirhuta", "Tirh", NONE),
    row("todhri", "Todhri", "Todr", NONE),
    row("tolongsiki", "Tolong_Siki", "Tols", NONE),
    row("toto", "Toto", "Toto", NONE),
    row("tulutigalari", "Tulu_Tigalari", "Tutg", NONE),
    row("ugaritic", "Ugaritic", "Ugar", 103),
    row("vai", "Vai", "Vaii", 12),
    row("vithkuqi", "Vithkuqi", "Vith", NONE),
    row("wancho", "Wancho", "Wcho", NONE),
    row("warangciti", "Warang_Citi", "Wara", NONE),
    row("yezidi", "Yezidi", "Yezi", NONE),
    row("yi", "Yi", "Yiii", 83),
    row("zanabazarsquare", "Zanabazar_Square", "Zanb", NONE),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_is_sorted_and_its_names_are_distinct() {
        assert!(SCRIPTS.windows(2).all(|w| w[0].unicode < w[1].unicode));
        for s in SCRIPTS {
            // The key is the Unicode name as family names are compared.
            assert_eq!(
                s.key,
                crate::render::font::system::normalize(s.unicode).replace('_', "")
            );
            assert!(s.iso.len() == 4 && s.iso.is_ascii(), "{s:?}");
            assert!(s.os2 == NONE || s.os2 < 128, "{s:?}");
            assert_eq!(by_key(s.key), Some(s));
        }
        let mut codes: Vec<&str> = SCRIPTS.iter().map(|s| s.iso).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), SCRIPTS.len());
    }

    #[test]
    fn characters_are_told_apart_by_script() {
        let key = |c| match of(c) {
            Writing::Script(s) => s.key,
            other => panic!("{c:?} is {other:?}"),
        };
        assert_eq!(key('ع'), "arabic");
        assert_eq!(key('\u{FEB3}'), "arabic", "a presentation form");
        assert_eq!(key('א'), "hebrew");
        assert_eq!(key('ก'), "thai");
        assert_eq!(key('\u{0E49}'), "thai", "a tone mark is the script's own");
        assert_eq!(key('क'), "devanagari");
        assert_eq!(key('ა'), "georgian");
        assert_eq!(key('Ꮳ'), "cherokee");
        assert_eq!(key('\u{1E900}'), "adlam");
        assert_eq!(key('ꦗ'), "javanese");
        assert_eq!(of('a'), Writing::Lgc);
        assert_eq!(of('я'), Writing::Lgc);
        assert_eq!(of('ω'), Writing::Lgc);
        assert_eq!(of('日'), Writing::Cjk);
        assert_eq!(of('か'), Writing::Cjk);
        assert_eq!(of('한'), Writing::Hangul);
        // Shared by every script, or by several: no family of its own.
        assert_eq!(of('→'), Writing::Shared);
        assert_eq!(of('1'), Writing::Shared);
        assert_eq!(of('\u{0301}'), Writing::Shared, "a combining accent");
        assert_eq!(of('،'), Writing::Shared, "the Arabic comma");
        assert_eq!(of('\u{E000}'), Writing::Shared, "private use");
    }

    #[test]
    fn a_scripts_letter_is_its_own() {
        let mut lettered = 0;
        for s in SCRIPTS {
            if let Some(c) = s.letter() {
                assert_eq!(of(c), Writing::Script(s), "{c:?}");
                lettered += 1;
            }
        }
        // Every arm of `letter` names a script of the table.
        assert_eq!(lettered, 26);
    }

    #[test]
    fn scripts_know_their_codes() {
        let arabic = by_key("arabic").unwrap();
        assert_eq!((arabic.iso, arabic.os2_bit()), ("Arab", Some(13)));
        let thai = by_key("thai").unwrap();
        assert_eq!((thai.iso, thai.os2_bit()), ("Thai", Some(24)));
        assert_eq!(by_key("javanese").unwrap().os2_bit(), None);
        assert_eq!(by_key("canadianaboriginal").unwrap().iso, "Cans");
        // Not scripts with a family of their own.
        assert!(by_key("latin").is_none() && by_key("han").is_none());
        assert!(by_key("cjk").is_none() && by_key("Arabic").is_none());
    }
}
