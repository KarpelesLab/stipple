//! A video's audio tracks: what its container says of each (its language,
//! its name, its codec and channels), and the one to play by the language
//! the app prefers.

/// An audio track of a video, as [`Video::audio_tracks`](super::Video::audio_tracks)
/// lists them: what the container says of it.
#[non_exhaustive]
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioTrack {
    /// Its language as the container tags it: an ISO 639-2 code
    /// (`"eng"`, `"fre"`, `"fra"`) or a BCP 47 tag (`"en-US"`, `"pt-BR"`);
    /// `None` where it isn't tagged (or is tagged `"und"`).
    /// [`VideoOptions::audio_language`](super::VideoOptions::audio_language)
    /// matches either form.
    pub language: Option<String>,
    /// Its name, where the container gives one: Matroska's track name;
    /// MP4's (`udta`'s `name`, else the handler's unless it's a muxer's
    /// generic `"SoundHandler"`); the browser's `label`. A menu shows it,
    /// or the language where there's none.
    pub label: Option<String>,
    /// Its codec (`"aac"`, `"opus"`, `"pcm_s16le"`), where known (not from
    /// a browser's `audioTracks`).
    pub codec: Option<String>,
    /// Its channels, as the container says.
    pub channels: Option<u16>,
    /// Its sample rate, as the container says (HE-AAC's may be its core's,
    /// half the rate it plays at).
    pub sample_rate: Option<u32>,
    /// The container marks it as the one to play (Matroska's `FlagDefault`,
    /// MP4's enabled track; the browser's enabled one).
    pub default: bool,
    /// Whether this build plays it: its codec has a decoder here (natively,
    /// the codecs of `docs/video.md`'s sound; on the web, the browser's
    /// call).
    pub playable: bool,
}

impl AudioTrack {
    /// A track of `codec` (for a test's fake list, and the crate's own).
    pub fn new(codec: Option<String>) -> Self {
        Self {
            language: None,
            label: None,
            codec,
            channels: None,
            sample_rate: None,
            default: false,
            playable: true,
        }
    }
}

/// A language tag as [`VideoOptions`](super::VideoOptions) keeps it (a
/// plain value, so the options stay `Copy`): up to 15 bytes of a BCP 47 or
/// ISO 639 tag, lowercased, whole subtags only.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct LanguageTag {
    bytes: [u8; 15],
    len: u8,
}

impl std::fmt::Debug for LanguageTag {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

impl LanguageTag {
    /// `tag` (`"fr"`, `"fra"`, `"pt-BR"`, `"zh_Hant"`); `None` for one
    /// that's empty or not ASCII letters, digits and dashes.
    pub(super) fn new(tag: &str) -> Option<Self> {
        let tag = tag.trim();
        let mut bytes = [0u8; 15];
        let mut len = 0usize;
        for (i, sub) in tag.split(['-', '_']).enumerate() {
            if sub.is_empty() || !sub.bytes().all(|b| b.is_ascii_alphanumeric()) {
                return (len > 0).then_some(Self {
                    bytes,
                    len: len as u8,
                });
            }
            let need = sub.len() + usize::from(i > 0);
            if len + need > bytes.len() {
                break;
            }
            if i > 0 {
                bytes[len] = b'-';
                len += 1;
            }
            for b in sub.bytes() {
                bytes[len] = b.to_ascii_lowercase();
                len += 1;
            }
        }
        (len > 0).then_some(Self {
            bytes,
            len: len as u8,
        })
    }

    pub(super) fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..usize::from(self.len)]).unwrap_or("")
    }
}

/// A container's language tag as a track's: `None` for none, and for the
/// codes that say there's no language (`und`, `mul`, `zxx`, `mis`).
pub(super) fn tagged(language: Option<&str>) -> Option<String> {
    let l = language?.trim().trim_end_matches('\0');
    let primary = l.split(['-', '_']).next().unwrap_or("");
    if primary.is_empty()
        || ["und", "mul", "zxx", "mis"]
            .iter()
            .any(|c| primary.eq_ignore_ascii_case(c))
    {
        return None;
    }
    Some(l.to_owned())
}

/// A handler or track name as a label: `None` for a muxer's generic one
/// (`"SoundHandler"`, `"GPAC ISO Audio Handler"`, `"Core Media Audio"`).
pub(super) fn label(name: &str) -> Option<String> {
    let name = name.trim().trim_end_matches('\0').trim();
    let lower = name.to_ascii_lowercase();
    if name.is_empty() || lower.contains("handler") || lower == "core media audio" {
        return None;
    }
    Some(name.to_owned())
}

/// ISO 639-2 codes (bibliographic and terminology) of the languages ISO
/// 639-1 names, with those names.
const ISO_639_2: &[(&str, &str)] = &[
    ("aar", "aa"),
    ("abk", "ab"),
    ("afr", "af"),
    ("aka", "ak"),
    ("alb", "sq"),
    ("sqi", "sq"),
    ("amh", "am"),
    ("ara", "ar"),
    ("arg", "an"),
    ("arm", "hy"),
    ("hye", "hy"),
    ("asm", "as"),
    ("ava", "av"),
    ("ave", "ae"),
    ("aym", "ay"),
    ("aze", "az"),
    ("bak", "ba"),
    ("bam", "bm"),
    ("baq", "eu"),
    ("eus", "eu"),
    ("bel", "be"),
    ("ben", "bn"),
    ("bis", "bi"),
    ("bos", "bs"),
    ("bre", "br"),
    ("bul", "bg"),
    ("bur", "my"),
    ("mya", "my"),
    ("cat", "ca"),
    ("cha", "ch"),
    ("che", "ce"),
    ("chi", "zh"),
    ("zho", "zh"),
    ("chu", "cu"),
    ("chv", "cv"),
    ("cor", "kw"),
    ("cos", "co"),
    ("cre", "cr"),
    ("cze", "cs"),
    ("ces", "cs"),
    ("dan", "da"),
    ("div", "dv"),
    ("dut", "nl"),
    ("nld", "nl"),
    ("dzo", "dz"),
    ("eng", "en"),
    ("epo", "eo"),
    ("est", "et"),
    ("ewe", "ee"),
    ("fao", "fo"),
    ("fij", "fj"),
    ("fin", "fi"),
    ("fre", "fr"),
    ("fra", "fr"),
    ("fry", "fy"),
    ("ful", "ff"),
    ("geo", "ka"),
    ("kat", "ka"),
    ("ger", "de"),
    ("deu", "de"),
    ("gla", "gd"),
    ("gle", "ga"),
    ("glg", "gl"),
    ("glv", "gv"),
    ("gre", "el"),
    ("ell", "el"),
    ("grn", "gn"),
    ("guj", "gu"),
    ("hat", "ht"),
    ("hau", "ha"),
    ("heb", "he"),
    ("her", "hz"),
    ("hin", "hi"),
    ("hmo", "ho"),
    ("hrv", "hr"),
    ("hun", "hu"),
    ("ibo", "ig"),
    ("ice", "is"),
    ("isl", "is"),
    ("ido", "io"),
    ("iii", "ii"),
    ("iku", "iu"),
    ("ile", "ie"),
    ("ina", "ia"),
    ("ind", "id"),
    ("ipk", "ik"),
    ("ita", "it"),
    ("jav", "jv"),
    ("jpn", "ja"),
    ("kal", "kl"),
    ("kan", "kn"),
    ("kas", "ks"),
    ("kau", "kr"),
    ("kaz", "kk"),
    ("khm", "km"),
    ("kik", "ki"),
    ("kin", "rw"),
    ("kir", "ky"),
    ("kom", "kv"),
    ("kon", "kg"),
    ("kor", "ko"),
    ("kua", "kj"),
    ("kur", "ku"),
    ("lao", "lo"),
    ("lat", "la"),
    ("lav", "lv"),
    ("lim", "li"),
    ("lin", "ln"),
    ("lit", "lt"),
    ("ltz", "lb"),
    ("lub", "lu"),
    ("lug", "lg"),
    ("mac", "mk"),
    ("mkd", "mk"),
    ("mah", "mh"),
    ("mal", "ml"),
    ("mao", "mi"),
    ("mri", "mi"),
    ("mar", "mr"),
    ("may", "ms"),
    ("msa", "ms"),
    ("mlg", "mg"),
    ("mlt", "mt"),
    ("mon", "mn"),
    ("nau", "na"),
    ("nav", "nv"),
    ("nbl", "nr"),
    ("nde", "nd"),
    ("ndo", "ng"),
    ("nep", "ne"),
    ("nno", "nn"),
    ("nob", "nb"),
    ("nor", "no"),
    ("nya", "ny"),
    ("oci", "oc"),
    ("oji", "oj"),
    ("ori", "or"),
    ("orm", "om"),
    ("oss", "os"),
    ("pan", "pa"),
    ("per", "fa"),
    ("fas", "fa"),
    ("pli", "pi"),
    ("pol", "pl"),
    ("por", "pt"),
    ("pus", "ps"),
    ("que", "qu"),
    ("roh", "rm"),
    ("rum", "ro"),
    ("ron", "ro"),
    ("run", "rn"),
    ("rus", "ru"),
    ("sag", "sg"),
    ("san", "sa"),
    ("sin", "si"),
    ("slo", "sk"),
    ("slk", "sk"),
    ("slv", "sl"),
    ("sme", "se"),
    ("smo", "sm"),
    ("sna", "sn"),
    ("snd", "sd"),
    ("som", "so"),
    ("sot", "st"),
    ("spa", "es"),
    ("srd", "sc"),
    ("srp", "sr"),
    ("ssw", "ss"),
    ("sun", "su"),
    ("swa", "sw"),
    ("swe", "sv"),
    ("tah", "ty"),
    ("tam", "ta"),
    ("tat", "tt"),
    ("tel", "te"),
    ("tgk", "tg"),
    ("tgl", "tl"),
    ("tha", "th"),
    ("tib", "bo"),
    ("bod", "bo"),
    ("tir", "ti"),
    ("ton", "to"),
    ("tsn", "tn"),
    ("tso", "ts"),
    ("tuk", "tk"),
    ("tur", "tr"),
    ("twi", "tw"),
    ("uig", "ug"),
    ("ukr", "uk"),
    ("urd", "ur"),
    ("uzb", "uz"),
    ("ven", "ve"),
    ("vie", "vi"),
    ("vol", "vo"),
    ("wel", "cy"),
    ("cym", "cy"),
    ("wln", "wa"),
    ("wol", "wo"),
    ("xho", "xh"),
    ("yid", "yi"),
    ("yor", "yo"),
    ("zha", "za"),
    ("zul", "zu"),
];

/// A tag's subtags, lowercased, its language as ISO 639-1 names it where it
/// does (`"fre"` and `"fra"` as `"fr"`).
fn subtags(tag: &str) -> Vec<String> {
    let mut subs: Vec<String> = tag
        .trim()
        .split(['-', '_'])
        .filter(|s| !s.is_empty())
        .map(str::to_ascii_lowercase)
        .collect();
    if let Some(first) = subs.first_mut()
        && first.len() == 3
        && let Some((_, two)) = ISO_639_2.iter().find(|(three, _)| *three == first.as_str())
    {
        *first = (*two).to_owned();
    }
    subs
}

/// How well a track's language `track` matches `wanted`: 0 not at all
/// (another language, or none), else 1 plus the subtags after the
/// language (script, region) the two share, plus one more when they're
/// the same tag.
pub(super) fn language_score(track: &str, wanted: &str) -> u32 {
    let (t, w) = (subtags(track), subtags(wanted));
    if t.is_empty() || w.is_empty() || t[0] != w[0] {
        return 0;
    }
    let shared = w[1..].iter().filter(|s| t[1..].contains(s)).count() as u32;
    1 + shared + u32::from(t == w)
}

/// The track to play among `tracks`: of those this build plays (all of
/// them, if none), the one whose language best matches `wanted`, else the
/// one the container marks as the default, else the first.
pub(super) fn choose(tracks: &[AudioTrack], wanted: Option<&str>) -> Option<usize> {
    let playable: Vec<usize> = (0..tracks.len()).filter(|&i| tracks[i].playable).collect();
    let pool: Vec<usize> = if playable.is_empty() {
        (0..tracks.len()).collect()
    } else {
        playable
    };
    if let Some(wanted) = wanted {
        let best = pool
            .iter()
            .map(|&i| {
                let score = tracks[i]
                    .language
                    .as_deref()
                    .map_or(0, |l| language_score(l, wanted));
                (score, tracks[i].default, std::cmp::Reverse(i))
            })
            .filter(|(score, _, _)| *score > 0)
            .max();
        if let Some((_, _, std::cmp::Reverse(i))) = best {
            return Some(i);
        }
    }
    pool.iter()
        .copied()
        .find(|&i| tracks[i].default)
        .or_else(|| pool.first().copied())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track(language: Option<&str>, default: bool, playable: bool) -> AudioTrack {
        AudioTrack {
            language: language.map(str::to_owned),
            default,
            playable,
            ..AudioTrack::new(Some("aac".into()))
        }
    }

    #[test]
    fn languages_match_in_either_form() {
        assert!(language_score("fre", "fr") > 0);
        assert!(language_score("fra", "fr-CA") > 0);
        assert!(language_score("fr-CA", "fre") > 0);
        assert!(language_score("ger", "de") > 0 && language_score("deu", "DE") > 0);
        assert!(language_score("chi", "zh-Hant") > 0);
        assert_eq!(language_score("eng", "fr"), 0);
        assert_eq!(language_score("en", "eng"), language_score("eng", "en"));
        // The region and the script count; the same tag most.
        assert!(language_score("pt-BR", "pt-BR") > language_score("pt-PT", "pt-BR"));
        assert!(language_score("pt-PT", "pt-BR") == language_score("por", "pt-BR"));
        assert!(language_score("zh-Hant", "zh-Hant-TW") > language_score("zh-Hans", "zh-Hant-TW"));
        // A three-letter code ISO 639-1 has no name for: as it is.
        assert!(language_score("yue", "yue") > 0);
        assert_eq!(language_score("yue", "zh"), 0);
    }

    #[test]
    fn the_track_chosen_is_the_language_asked_for_else_the_default() {
        let tracks = [
            track(Some("eng"), true, true),
            track(Some("fre"), false, true),
            track(Some("fr-CA"), false, true),
            track(Some("ger"), false, false),
            track(None, false, true),
        ];
        assert_eq!(choose(&tracks, None), Some(0));
        assert_eq!(choose(&tracks, Some("fr")), Some(1), "the first French one");
        assert_eq!(choose(&tracks, Some("fr-CA")), Some(2), "Canadian French");
        assert_eq!(choose(&tracks, Some("en-GB")), Some(0));
        // German doesn't play here: not chosen for it.
        assert_eq!(choose(&tracks, Some("de")), Some(0));
        assert_eq!(choose(&tracks, Some("ja")), Some(0), "none: the default");
        // No default: the first that plays.
        let plain = [track(Some("ger"), false, false), track(None, false, true)];
        assert_eq!(choose(&plain, None), Some(1));
        // None plays: the language asked for all the same.
        let none = [
            track(Some("eng"), true, false),
            track(Some("spa"), false, false),
        ];
        assert_eq!(choose(&none, Some("es")), Some(1));
        assert_eq!(choose(&[], Some("en")), None);
    }

    #[test]
    fn tags_and_labels_are_kept_as_the_container_says_them() {
        assert_eq!(tagged(Some("eng")).as_deref(), Some("eng"));
        assert_eq!(tagged(Some("und")), None);
        assert_eq!(tagged(Some("")), None);
        assert_eq!(tagged(None), None);
        assert_eq!(label("SoundHandler"), None);
        assert_eq!(label("GPAC ISO Audio Handler"), None);
        assert_eq!(
            label("Director's commentary\0").as_deref(),
            Some("Director's commentary")
        );
        let t = LanguageTag::new(" pt_BR ").unwrap();
        assert_eq!(t.as_str(), "pt-br");
        assert_eq!(LanguageTag::new(""), None);
        assert_eq!(
            LanguageTag::new("zh-Hant-TW-x-private").map(|t| t.as_str().to_owned()),
            Some("zh-hant-tw-x".into())
        );
    }
}
