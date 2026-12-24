//! Android's `/system/etc/fonts.xml`, read by hand: which font files the
//! system falls back to for each script and language.
//!
//! The file lists the system's families in fallback order. The named ones
//! (`sans-serif`, `serif`, `monospace` …) are what an app asks for; each of
//! the others is tagged with the languages it is for (`lang="und-Arab"` for
//! the Arabic script whatever the language, `lang="ja"`, `lang="zh-Hans"`)
//! and, where a script has two designs, a `variant`: `compact` fits a line
//! of user interface text made for Latin letters, `elegant` is taller. Every
//! Android release since 5.0 has it, and Skia and Flutter read it the same
//! way; nothing else says which of the 200 files in `/system/fonts` is the
//! Thai one. (`AFontMatcher`, the NDK's answer, is Android 10 and later.)
//!
//! Only the fallback families are kept, one file each: the family's first
//! sans-serif font, whose family name the font index then finds every weight
//! under.

use super::fontconfig::{Event, events};

/// The fallback families of a `fonts.xml`, in the file's order.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct FontsXml {
    families: Vec<XmlFamily>,
}

#[derive(Debug, Default, PartialEq)]
struct XmlFamily {
    /// `lang`'s tags: `und-Arab`, `ja`, `zh-Hans`. None for the family of
    /// symbols every language falls back to.
    langs: Vec<String>,
    variant: Variant,
    font: XmlFont,
}

/// One font file of the system's (`/system/fonts`), and the face in it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct XmlFont {
    pub file: String,
    /// The face of a collection (`index`), 0 otherwise.
    pub index: u32,
}

/// A family's `variant`, in the order a user interface prefers them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
enum Variant {
    Compact,
    #[default]
    Unspecified,
    Elegant,
}

impl FontsXml {
    /// Read the file's text. Whatever isn't understood is skipped: a family
    /// with `ignore="true"`, fonts that stand in for another family
    /// (`fallbackFor="serif"`), the named families and their aliases.
    pub(crate) fn parse(text: &str) -> Self {
        let mut families = Vec::new();
        // The family being read (`None` inside one that is skipped), and
        // the font being read with whether it counts.
        let mut family: Option<XmlFamily> = None;
        let mut font: Option<(XmlFont, bool)> = None;
        for event in events(text) {
            match event {
                Event::Open("family", attrs, empty) => {
                    let attr = |k: &str| attrs.iter().find(|(a, _)| *a == k).map(|(_, v)| &**v);
                    let named = attr("name").is_some();
                    let ignored = attr("ignore").is_some_and(|v| v == "true" || v == "1");
                    family = (!named && !ignored && !empty).then(|| XmlFamily {
                        langs: attr("lang")
                            .unwrap_or("")
                            .split([',', ' '])
                            .filter(|l| !l.is_empty())
                            .map(str::to_string)
                            .collect(),
                        variant: match attr("variant") {
                            Some("compact") => Variant::Compact,
                            Some("elegant") => Variant::Elegant,
                            _ => Variant::Unspecified,
                        },
                        font: XmlFont::default(),
                    });
                }
                Event::Open("font", attrs, false) => {
                    let attr = |k: &str| attrs.iter().find(|(a, _)| *a == k).map(|(_, v)| &**v);
                    let index = attr("index").and_then(|i| i.parse().ok()).unwrap_or(0);
                    let own = attr("fallbackFor").is_none();
                    font = Some((
                        XmlFont {
                            file: String::new(),
                            index,
                        },
                        own,
                    ));
                }
                // The file's name, before any `<axis>` of a variable font.
                Event::Text(text) => {
                    if let Some((font, _)) = &mut font
                        && font.file.is_empty()
                    {
                        font.file = text.trim().to_string();
                    }
                }
                Event::Close("font") => {
                    if let Some((font, true)) = font.take()
                        && let Some(family) = &mut family
                        && family.font.file.is_empty()
                    {
                        family.font = font;
                    }
                }
                Event::Close("family") => {
                    font = None;
                    if let Some(family) = family.take()
                        && !family.font.file.is_empty()
                    {
                        families.push(family);
                    }
                }
                _ => {}
            }
        }
        Self { families }
    }

    /// The fonts text in `script` (an ISO 15924 code: `Arab`, `Hani`) falls
    /// back to, the best first: those of the families for the language
    /// `prefer` (as the file tags them: `ja`, `ko`, `zh-Hans`, `zh-Hant`),
    /// then the others in the file's order; of two designs for one
    /// language, the compact one first.
    pub(crate) fn fallbacks(&self, script: &str, prefer: Option<&str>) -> Vec<&XmlFont> {
        let preferred = |f: &XmlFamily| {
            prefer.is_some_and(|p| f.langs.iter().any(|l| l.eq_ignore_ascii_case(p)))
        };
        // Two designs of one script are two families with the same tags:
        // they sort as one place in the file, the compact one first.
        let place = |f: &XmlFamily| self.families.iter().position(|g| g.langs == f.langs);
        let mut found: Vec<(usize, &XmlFamily)> = self
            .families
            .iter()
            .enumerate()
            .filter(|(_, f)| f.langs.iter().any(|l| writes(l, script)))
            .collect();
        found.sort_by_key(|&(at, f)| (!preferred(f), place(f), f.variant, at));
        found.into_iter().map(|(_, f)| &f.font).collect()
    }
}

/// Whether the language tag `lang` (a `fonts.xml` one) is written in
/// `script`.
fn writes(lang: &str, script: &str) -> bool {
    let mut subtags = lang.split(['-', '_']);
    let language = subtags.next().unwrap_or("");
    let tagged = subtags.find(|s| s.len() == 4 && s.bytes().all(|b| b.is_ascii_alphabetic()));
    // The scripts a code stands for, where it isn't Unicode's own: the
    // codes for a language's set of scripts, and for a style of a script.
    let scripts: &[&str] = match tagged.map(str::to_ascii_lowercase).as_deref() {
        Some("jpan") => &["Hani", "Hira", "Kana"],
        Some("kore") => &["Hang", "Hani"],
        Some("hans" | "hant") => &["Hani"],
        Some("hanb") => &["Hani", "Bopo"],
        Some("hrkt") => &["Hira", "Kana"],
        Some("syre" | "syrn" | "syrj") => &["Syrc"],
        Some("geok") => &["Geor"],
        Some("aran") => &["Arab"],
        Some("latf" | "latg") => &["Latn"],
        Some("cyrs") => &["Cyrl"],
        Some(_) => return tagged.is_some_and(|t| t.eq_ignore_ascii_case(script)),
        // No script in the tag: the file only does that for the languages
        // whose script is a set.
        None => match language.to_ascii_lowercase().as_str() {
            "ja" => &["Hani", "Hira", "Kana"],
            "ko" => &["Hang", "Hani"],
            "zh" => &["Hani"],
            _ => &[],
        },
    };
    scripts.contains(&script)
}

/// The system's `fonts.xml`, read once, the first time a fallback is looked
/// up; `None` when it can't be read.
#[cfg(target_os = "android")]
pub(crate) fn system() -> Option<&'static FontsXml> {
    static XML: std::sync::OnceLock<Option<FontsXml>> = std::sync::OnceLock::new();
    XML.get_or_init(|| {
        let text = std::fs::read_to_string("/system/etc/fonts.xml").ok()?;
        Some(FontsXml::parse(&text))
    })
    .as_ref()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Lines of the Android 13 emulator's `/system/etc/fonts.xml` (API 33,
    /// `google_apis`, `familyset version="23"`), cut down to a few families
    /// of each kind.
    pub(crate) const API_33: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!--
    WARNING: Parsing of this file by third-party apps is not supported. The
    file, and the font files it refers to, will be renamed and/or moved out
    from their respective location in the next Android release, and/or the
    format or syntax of the file may change significantly.
-->
<familyset version="23">
    <!-- first font is default -->
    <family name="sans-serif">
        <font weight="100" style="normal">Roboto-Regular.ttf
          <axis tag="ital" stylevalue="0" />
          <axis tag="wdth" stylevalue="100" />
          <axis tag="wght" stylevalue="100" />
        </font>
        <font weight="400" style="normal">RobotoStatic-Regular.ttf</font>
    </family>

    <!-- Note that aliases must come after the fonts they reference. -->
    <alias name="sans-serif-thin" to="sans-serif" weight="100" />
    <alias name="arial" to="sans-serif" />

    <family name="serif">
        <font weight="400" style="normal" postScriptName="NotoSerif">NotoSerif-Regular.ttf</font>
        <font weight="700" style="normal">NotoSerif-Bold.ttf</font>
    </family>

    <!-- fallback fonts -->
    <family lang="und-Arab" variant="elegant">
        <font weight="400" style="normal" postScriptName="NotoNaskhArabic">
            NotoNaskhArabic-Regular.ttf
        </font>
        <font weight="700" style="normal">NotoNaskhArabic-Bold.ttf</font>
    </family>
    <family lang="und-Arab" variant="compact">
        <font weight="400" style="normal" postScriptName="NotoNaskhArabicUI">
            NotoNaskhArabicUI-Regular.ttf
        </font>
        <font weight="700" style="normal">NotoNaskhArabicUI-Bold.ttf</font>
    </family>
    <family lang="und-Ethi">
        <font weight="400" style="normal" postScriptName="NotoSansEthiopic-Regular">
            NotoSansEthiopic-VF.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
        <font weight="700" style="normal" postScriptName="NotoSansEthiopic-Regular">
            NotoSansEthiopic-VF.ttf
            <axis tag="wght" stylevalue="700"/>
        </font>
        <font weight="400" style="normal" fallbackFor="serif"
              postScriptName="NotoSerifEthiopic-Regular">NotoSerifEthiopic-VF.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
    </family>
    <family lang="und-Hebr">
        <font weight="400" style="normal" postScriptName="NotoSansHebrew">
            NotoSansHebrew-Regular.ttf
        </font>
        <font weight="700" style="normal">NotoSansHebrew-Bold.ttf</font>
        <font weight="400" style="normal" fallbackFor="serif">NotoSerifHebrew-Regular.ttf</font>
        <font weight="700" style="normal" fallbackFor="serif">NotoSerifHebrew-Bold.ttf</font>
    </family>
    <family lang="und-Thai" variant="elegant">
        <font weight="400" style="normal" postScriptName="NotoSansThai">NotoSansThai-Regular.ttf
        </font>
        <font weight="700" style="normal">NotoSansThai-Bold.ttf</font>
        <font weight="400" style="normal" fallbackFor="serif">
            NotoSerifThai-Regular.ttf
        </font>
        <font weight="700" style="normal" fallbackFor="serif">NotoSerifThai-Bold.ttf</font>
    </family>
    <family lang="und-Thai" variant="compact">
        <font weight="400" style="normal" postScriptName="NotoSansThaiUI">
            NotoSansThaiUI-Regular.ttf
        </font>
        <font weight="700" style="normal">NotoSansThaiUI-Bold.ttf</font>
    </family>
    <family lang="und-Geor,und-Geok">
        <font weight="400" style="normal" postScriptName="NotoSansGeorgian-Regular">
            NotoSansGeorgian-VF.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
    </family>
    <family lang="und-Deva" variant="elegant">
        <font weight="400" style="normal" postScriptName="NotoSansDevanagari-Regular">
            NotoSansDevanagari-VF.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
    </family>
    <family lang="und-Deva" variant="compact">
        <font weight="400" style="normal" postScriptName="NotoSansDevanagariUI-Regular">
            NotoSansDevanagariUI-VF.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
        <font weight="700" style="normal" postScriptName="NotoSansDevanagariUI-Regular">
            NotoSansDevanagariUI-VF.ttf
            <axis tag="wght" stylevalue="700"/>
        </font>
    </family>
    <family lang="und-Syre">
        <font weight="400" style="normal" postScriptName="NotoSansSyriacEstrangela">
            NotoSansSyriacEstrangela-Regular.ttf
        </font>
    </family>
    <family lang="und-Syrn">
        <font weight="400" style="normal" postScriptName="NotoSansSyriacEastern">
            NotoSansSyriacEastern-Regular.ttf
        </font>
    </family>
    <family>
        <font weight="400" style="normal">NotoSansSymbols-Regular-Subsetted.ttf</font>
    </family>
    <family lang="zh-Hans">
        <font weight="400" style="normal" index="2" postScriptName="NotoSansCJKjp-Regular">
            NotoSansCJK-Regular.ttc
        </font>
        <font weight="400" style="normal" index="2" fallbackFor="serif"
              postScriptName="NotoSerifCJKjp-Regular">NotoSerifCJK-Regular.ttc
        </font>
    </family>
    <family lang="zh-Hant,zh-Bopo">
        <font weight="400" style="normal" index="3" postScriptName="NotoSansCJKjp-Regular">
            NotoSansCJK-Regular.ttc
        </font>
        <font weight="400" style="normal" index="3" fallbackFor="serif"
              postScriptName="NotoSerifCJKjp-Regular">NotoSerifCJK-Regular.ttc
        </font>
    </family>
    <family lang="ja">
        <font weight="400" style="normal" index="0" postScriptName="NotoSansCJKjp-Regular">
            NotoSansCJK-Regular.ttc
        </font>
        <font weight="400" style="normal" index="0" fallbackFor="serif"
              postScriptName="NotoSerifCJKjp-Regular">NotoSerifCJK-Regular.ttc
        </font>
    </family>
    <family lang="ko">
        <font weight="400" style="normal" index="1" postScriptName="NotoSansCJKjp-Regular">
            NotoSansCJK-Regular.ttc
        </font>
        <font weight="400" style="normal" index="1" fallbackFor="serif"
              postScriptName="NotoSerifCJKjp-Regular">NotoSerifCJK-Regular.ttc
        </font>
    </family>
    <family lang="und-Zsye" ignore="true">
        <font weight="400" style="normal">NotoColorEmojiLegacy.ttf</font>
    </family>
    <family lang="und-Zsye">
        <font weight="400" style="normal">NotoColorEmoji.ttf</font>
    </family>
    <family lang="und-Zsye">
        <font weight="400" style="normal">NotoColorEmojiFlags.ttf</font>
    </family>
    <family lang="und-Zsym">
        <font weight="400" style="normal">NotoSansSymbols-Regular-Subsetted2.ttf</font>
    </family>
    <!--
        Tai Le, Yi, Mongolian, and Phags-pa are intentionally kept last, to make sure they don't
        override the East Asian punctuation for Chinese.
    -->
    <family lang="und-Tale">
        <font weight="400" style="normal" postScriptName="NotoSansTaiLe">
            NotoSansTaiLe-Regular.ttf
        </font>
    </family>
</familyset>
"#;

    fn files(xml: &FontsXml, script: &str, prefer: Option<&str>) -> Vec<(String, u32)> {
        xml.fallbacks(script, prefer)
            .into_iter()
            .map(|f| (f.file.clone(), f.index))
            .collect()
    }

    fn names(xml: &FontsXml, script: &str) -> Vec<String> {
        files(xml, script, None).into_iter().map(|f| f.0).collect()
    }

    #[test]
    fn a_script_falls_back_to_its_compact_family_then_its_elegant_one() {
        let xml = FontsXml::parse(API_33);
        assert_eq!(
            names(&xml, "Arab"),
            [
                "NotoNaskhArabicUI-Regular.ttf",
                "NotoNaskhArabic-Regular.ttf"
            ]
        );
        assert_eq!(
            names(&xml, "Thai"),
            ["NotoSansThaiUI-Regular.ttf", "NotoSansThai-Regular.ttf"]
        );
        // A variable font is named before its axes; the serif stand-in of a
        // family isn't the family's font.
        assert_eq!(
            names(&xml, "Deva"),
            ["NotoSansDevanagariUI-VF.ttf", "NotoSansDevanagari-VF.ttf"]
        );
        assert_eq!(names(&xml, "Ethi"), ["NotoSansEthiopic-VF.ttf"]);
        assert_eq!(names(&xml, "Hebr"), ["NotoSansHebrew-Regular.ttf"]);
        assert_eq!(names(&xml, "Tale"), ["NotoSansTaiLe-Regular.ttf"]);
        // One of several languages a family is for.
        assert_eq!(names(&xml, "Geor"), ["NotoSansGeorgian-VF.ttf"]);
        // Styles of a script are the script: Syriac's three, in the file's
        // order.
        assert_eq!(
            names(&xml, "Syrc"),
            [
                "NotoSansSyriacEstrangela-Regular.ttf",
                "NotoSansSyriacEastern-Regular.ttf"
            ]
        );
        assert!(names(&xml, "Cher").is_empty());
        // The named families aren't fallbacks, nor is the untagged one a
        // script's.
        assert!(names(&xml, "Latn").is_empty());
    }

    #[test]
    fn han_falls_back_to_the_languages_face() {
        let xml = FontsXml::parse(API_33);
        let cjk = |i| ("NotoSansCJK-Regular.ttc".to_string(), i);
        // No CJK language: the file's order, Simplified Chinese first.
        assert_eq!(files(&xml, "Hani", None), [cjk(2), cjk(3), cjk(0), cjk(1)]);
        assert_eq!(files(&xml, "Hani", Some("ja"))[0], cjk(0));
        assert_eq!(files(&xml, "Hani", Some("ko"))[0], cjk(1));
        assert_eq!(files(&xml, "Hani", Some("zh-Hant"))[0], cjk(3));
        assert_eq!(
            files(&xml, "Hani", Some("zh-Hans")),
            files(&xml, "Hani", None)
        );
        // Kana is Japanese, Hangul Korean, bopomofo Traditional Chinese.
        assert_eq!(files(&xml, "Hira", None), [cjk(0)]);
        assert_eq!(files(&xml, "Kana", None), [cjk(0)]);
        assert_eq!(files(&xml, "Hang", None), [cjk(1)]);
        assert_eq!(files(&xml, "Bopo", None), [cjk(3)]);
    }

    #[test]
    fn ignored_families_and_symbols() {
        let xml = FontsXml::parse(API_33);
        // The legacy emoji font is `ignore="true"`.
        assert_eq!(
            names(&xml, "Zsye"),
            ["NotoColorEmoji.ttf", "NotoColorEmojiFlags.ttf"]
        );
        assert_eq!(
            names(&xml, "Zsym"),
            ["NotoSansSymbols-Regular-Subsetted2.ttf"]
        );
    }

    /// Lines of the Android 11 emulator's file (API 30): a family lists
    /// its serif stand-ins after its own fonts, and nothing is variable.
    const API_30: &str = r#"<familyset version="23">
    <family name="sans-serif">
        <font weight="400" style="normal">Roboto-Regular.ttf</font>
    </family>
    <family lang="und-Ethi">
        <font weight="400" style="normal">NotoSansEthiopic-Regular.ttf</font>
        <font weight="700" style="normal">NotoSansEthiopic-Bold.ttf</font>
        <font weight="400" style="normal" fallbackFor="serif">NotoSerifEthiopic-Regular.otf</font>
        <font weight="700" style="normal" fallbackFor="serif">NotoSerifEthiopic-Bold.otf</font>
    </family>
    <family lang="und-Java">
        <font weight="400" style="normal">NotoSansJavanese-Regular.ttf</font>
    </family>
    <family lang="ja">
        <font weight="400" style="normal" index="0">NotoSansCJK-Regular.ttc</font>
        <font weight="400" style="normal" index="0" fallbackFor="serif">NotoSerifCJK-Regular.ttc</font>
    </family>
    <family lang="ko">
        <font weight="400" style="normal" index="1">NotoSansCJK-Regular.ttc</font>
        <font weight="400" style="normal" index="1" fallbackFor="serif">NotoSerifCJK-Regular.ttc</font>
    </family>
    <family lang="und-Zsye">
        <font weight="400" style="normal">NotoColorEmoji.ttf</font>
    </family>
</familyset>
"#;

    /// Lines of the Android 16 emulator's file (API 36), which its header
    /// now calls deprecated: the CJK collection is variable, each weight a
    /// `<font>` with its file on a line of its own, and Japanese has a
    /// second family.
    const API_36: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<!--
    DEPRECATED: This XML file is no longer a source of the font files installed
    in the system.
-->
<familyset version="23">
    <family lang="ja">
        <font weight="100" style="normal" index="0" postScriptName="NotoSansCJKJP-Regular">
            NotoSansCJK-Regular.ttc
            <axis tag="wght" stylevalue="100"/>
        </font>
        <font weight="400" style="normal" index="0" postScriptName="NotoSansCJKJP-Regular">
            NotoSansCJK-Regular.ttc
            <axis tag="wght" stylevalue="400"/>
        </font>
        <font weight="400" style="normal" index="0" fallbackFor="serif"
              postScriptName="NotoSerifCJKjp-Regular">NotoSerifCJK-Regular.ttc
        </font>
    </family>
    <family lang="ja">
        <font weight="400" style="normal" postScriptName="NotoSerifHentaigana-ExtraLight">
            NotoSerifHentaigana.ttf
            <axis tag="wght" stylevalue="400"/>
        </font>
    </family>
    <family lang="ko">
        <font weight="100" style="normal" index="1" postScriptName="NotoSansCJKJP-Regular">
            NotoSansCJK-Regular.ttc
            <axis tag="wght" stylevalue="100"/>
        </font>
    </family>
</familyset>
"#;

    #[test]
    fn older_and_newer_files_read_the_same() {
        let xml = FontsXml::parse(API_30);
        assert_eq!(names(&xml, "Ethi"), ["NotoSansEthiopic-Regular.ttf"]);
        // As the file has it: the emulator's font is a `.otf`, so the
        // index doesn't find this one and looks for the script's family
        // itself.
        assert_eq!(names(&xml, "Java"), ["NotoSansJavanese-Regular.ttf"]);
        let cjk = |i| ("NotoSansCJK-Regular.ttc".to_string(), i);
        assert_eq!(files(&xml, "Hani", Some("ko")), [cjk(1), cjk(0)]);
        assert_eq!(names(&xml, "Zsye"), ["NotoColorEmoji.ttf"]);

        let xml = FontsXml::parse(API_36);
        let hentaigana = ("NotoSerifHentaigana.ttf".to_string(), 0);
        assert_eq!(files(&xml, "Hani", None), [cjk(0), hentaigana, cjk(1)]);
        assert_eq!(files(&xml, "Hang", None), [cjk(1)]);
    }

    #[test]
    fn language_tags_name_their_scripts() {
        assert!(writes("und-Arab", "Arab") && !writes("und-Arab", "Hebr"));
        assert!(writes("ja", "Kana") && writes("ja", "Hani") && !writes("ja", "Hang"));
        assert!(writes("ko", "Hang") && writes("zh-Hans", "Hani") && writes("zh-Bopo", "Bopo"));
        assert!(writes("und-Syrj", "Syrc") && writes("und-Geok", "Geor"));
        assert!(!writes("", "Arab") && !writes("fr", "Latn"));
    }

    #[test]
    fn anything_else_is_skipped() {
        assert_eq!(FontsXml::parse(""), FontsXml::default());
        assert_eq!(FontsXml::parse("not xml <family"), FontsXml::default());
        // A family without a font of its own, and a font outside a family.
        let xml = FontsXml::parse(
            r#"<familyset><family lang="und-Thai"></family>
               <font>Stray.ttf</font>
               <family lang="und-Laoo"><font fallbackFor="serif">LaoSerif.ttf</font></family>
               <family lang="und-Khmr"><font index="x">Khmer.ttf</font></family></familyset>"#,
        );
        assert!(names(&xml, "Thai").is_empty() && names(&xml, "Laoo").is_empty());
        assert_eq!(files(&xml, "Khmr", None), [("Khmer.ttf".to_string(), 0)]);
    }
}
