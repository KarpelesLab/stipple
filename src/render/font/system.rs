//! System font discovery, by hand on every OS: the font directories are
//! scanned and each file's headers read (not the whole font) to learn its
//! family, weight and slant.
//!
//! - Linux and BSDs: the directories fontconfig's configuration lists
//!   (`/etc/fonts/fonts.conf` and its includes), and its family aliases.
//! - Windows: `%WINDIR%\Fonts` and the per-user
//!   `%LOCALAPPDATA%\Microsoft\Windows\Fonts`.
//! - macOS: `/System/Library/Fonts`, `/Library/Fonts`, `~/Library/Fonts`;
//!   iOS: `/System/Library/Fonts` (the simulator's own, under its runtime
//!   root, rather than the Mac's). A family Core Text has elsewhere (macOS
//!   keeps PingFang in a mobile asset, iOS in a private framework) is read
//!   from the files Core Text names, when it is asked for by name.
//! - Android: `/system/fonts` and `/product/fonts`.
//! - The web: none (the app ships its fonts).
//!
//! Extra directories can be listed in `STIPPLE_FONT_DIRS` (separated like
//! `PATH`); they are searched first.
//!
//! A script's fallback family (`arabic`, `thai`: see [`script`]) is what the
//! system itself falls back to where it says: on Android the family
//! `fonts.xml` lists for the script ([`fontsxml`](super::fontsxml)), on
//! macOS and iOS the font Core Text picks for the character
//! (`platform::font_match`), read from the file Core Text names if the scan
//! didn't find it. Everywhere, failing that, it is the
//! installed family that declares the script (its `OS/2` Unicode ranges, or
//! its name) and whose `cmap` has the character that asked: fontconfig's
//! preferences for `sans-serif` first, then the platform's own interface
//! fonts, then Noto's.

use super::fontconfig::{self, Alias};
use super::script::{self, Script};
use super::sfnt::{self, FaceInfo, FileSource};
use super::{FontFamilyInfo, FontStyle, FontWeight};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// One installed face.
#[derive(Clone, Debug)]
pub(crate) struct SystemFace {
    pub path: PathBuf,
    pub index: u32,
    pub info: FaceInfo,
}

/// Every installed face, by family.
#[derive(Debug, Default)]
pub(crate) struct Index {
    faces: Vec<SystemFace>,
    /// Normalized family name → indices into `faces`.
    by_family: HashMap<String, Vec<usize>>,
    /// Normalized family name → fontconfig alias rules.
    aliases: HashMap<String, Alias>,
    /// The families preferred as a script's fallback (normalized names),
    /// the most preferred first: fontconfig's for `sans-serif`, then this
    /// platform's own (see [`fallback_preference`]).
    preferred: Vec<String>,
    /// The family found for each script that text needed so far
    /// (normalized name; `None` for none installed).
    scripts: Mutex<HashMap<&'static str, Option<String>>>,
    /// Faces read since the scan, from the files the system named (Core
    /// Text, on macOS and iOS).
    learned: Mutex<Learned>,
    /// Whether this is the system's index, which may ask the system about
    /// its fonts (not one of a test's fonts).
    #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
    system: bool,
}

/// Faces [`Index`] found after its scan, from files outside the scanned
/// directories that the system named.
#[derive(Debug, Default)]
struct Learned {
    /// Normalized family name → its faces. A face is leaked: the index lives
    /// for the process, and its faces are handed out by reference.
    by_family: HashMap<String, Vec<&'static SystemFace>>,
    /// The files read, the scanned ones included once something was
    /// learned.
    files: std::collections::HashSet<PathBuf>,
    /// The family names the system was asked for files of.
    #[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
    asked: std::collections::HashSet<String>,
}

/// The process-wide index (see [`index`]).
static INDEX: OnceLock<Index> = OnceLock::new();

/// The process-wide index, built on first use (or by
/// [`warm`](super::warm)'s thread, which a caller arriving meanwhile waits
/// for).
pub(crate) fn index() -> &'static Index {
    INDEX.get_or_init(|| {
        let (dirs, aliases) = font_dirs();
        Index {
            system: true,
            ..Index::new(scan(&dirs), aliases)
        }
    })
}

/// Whether the index is built (so [`index`] returns at once).
pub(crate) fn index_ready() -> bool {
    INDEX.get().is_some()
}

/// Family names compare ignoring case and spaces, as fontconfig does.
pub(crate) fn normalize(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Where a family stands among a script's candidates, lower first (see
/// [`Index::rank`]).
type Rank = (usize, u8, u8, bool);

impl Index {
    pub(crate) fn new(faces: Vec<SystemFace>, aliases: HashMap<String, Alias>) -> Self {
        let mut by_family: HashMap<String, Vec<usize>> = HashMap::new();
        for (i, f) in faces.iter().enumerate() {
            if f.info.family.is_empty() {
                continue;
            }
            by_family
                .entry(normalize(&f.info.family))
                .or_default()
                .push(i);
        }
        let aliases: HashMap<String, Alias> = aliases
            .into_iter()
            .map(|(k, v)| (normalize(&k), v))
            .collect();
        let mut preferred: Vec<String> = Vec::new();
        if let Some(sans) = aliases.get("sans-serif") {
            let names = sans.prefer.iter().chain(&sans.accept).chain(&sans.default);
            preferred.extend(names.map(|n| normalize(n)));
        }
        preferred.extend(fallback_preference().iter().map(|n| normalize(n)));
        Self {
            faces,
            by_family,
            aliases,
            preferred,
            scripts: Mutex::default(),
            learned: Mutex::default(),
            system: false,
        }
    }

    /// The family `name` resolves to and its faces: the family itself if
    /// installed, else through fontconfig's aliases and this platform's
    /// generic families (`monospace` and so on).
    pub(crate) fn resolve(&self, name: &str) -> Option<(String, Vec<&SystemFace>)> {
        // No system fonts (the web): nothing to find, and nothing asked of
        // the platform for it.
        if self.faces.is_empty() {
            return None;
        }
        self.resolve_at(name, 0)
    }

    fn resolve_at(&self, name: &str, depth: u32) -> Option<(String, Vec<&SystemFace>)> {
        if depth > 6 {
            return None;
        }
        let key = normalize(name);
        let key = match key.as_str() {
            "sans" | "sansserif" => "sans-serif".to_string(),
            "mono" => "monospace".to_string(),
            _ => key,
        };
        let alias = self.aliases.get(&key);
        let builtin = generic(&key);
        let system = self.system_choice(&key);
        let mut candidates: Vec<&str> = Vec::new();
        if let Some(a) = alias {
            candidates.extend(a.prefer.iter().map(String::as_str));
        }
        candidates.push(name);
        candidates.extend(system.iter().map(String::as_str));
        if let Some(a) = alias {
            candidates.extend(a.accept.iter().map(String::as_str));
        }
        candidates.extend(builtin.iter().copied());
        if let Some(a) = alias {
            candidates.extend(a.default.iter().map(String::as_str));
        }
        for c in candidates {
            let ck = normalize(c);
            if let Some(found) = self.installed(c, &ck) {
                return Some(found);
            }
            if ck != key
                && let Some(found) = self.resolve_at(c, depth + 1)
            {
                return Some(found);
            }
        }
        // A script's name: the family the system falls back to for it,
        // one that has the character text needed it for, or, asked for
        // before any text, a common letter of the script.
        let script = script::by_key(&key)?;
        self.script_family(script, sample(script.key).or(script.letter()))
    }

    /// The installed family whose normalized name is `key`, and its faces.
    fn family(&self, key: &str) -> Option<(String, Vec<&SystemFace>)> {
        let faces = self.faces_of(key)?;
        Some((faces[0].info.family.clone(), faces))
    }

    /// The faces of the family whose normalized name is `key`: scanned, or
    /// learned since.
    fn faces_of(&self, key: &str) -> Option<Vec<&SystemFace>> {
        if let Some(ids) = self.by_family.get(key) {
            return Some(ids.iter().map(|&i| &self.faces[i]).collect());
        }
        let learned = self.learned.lock().unwrap_or_else(|e| e.into_inner());
        let faces = learned.by_family.get(key)?;
        Some(faces.iter().map(|&f| f as &SystemFace).collect())
    }

    /// [`family`](Self::family) `name` (normalized: `key`), or on macOS and
    /// iOS the family Core Text has under that name outside the scanned
    /// directories (PingFang). Generic names aren't asked for.
    fn installed(&self, name: &str, key: &str) -> Option<(String, Vec<&SystemFace>)> {
        if let Some(found) = self.family(key) {
            return Some(found);
        }
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if self.system && !is_generic(key) {
            let first = {
                let mut learned = self.learned.lock().unwrap_or_else(|e| e.into_inner());
                learned.asked.insert(key.to_string())
            };
            if first {
                for file in crate::platform::font_match::family_files(name) {
                    self.learn(&file);
                }
                return self.family(key);
            }
        }
        let _ = name;
        None
    }

    /// Read the faces of `file` into the index, unless it has them.
    #[cfg_attr(
        not(any(target_os = "macos", target_os = "ios", test)),
        allow(dead_code)
    )]
    fn learn(&self, file: &Path) {
        let mut learned = self.learned.lock().unwrap_or_else(|e| e.into_inner());
        if learned.files.is_empty() {
            let scanned = self.faces.iter().map(|f| f.path.clone());
            learned.files.extend(scanned);
        }
        if !learned.files.insert(file.to_path_buf()) {
            return;
        }
        let Ok(opened) = std::fs::File::open(file) else {
            return;
        };
        for (index, info) in sfnt::read_faces(&mut FileSource(opened)) {
            if info.family.is_empty() || info.undrawable {
                continue;
            }
            let key = normalize(&info.family);
            let face: &'static SystemFace = Box::leak(Box::new(SystemFace {
                path: file.to_path_buf(),
                index,
                info,
            }));
            learned.by_family.entry(key).or_default().push(face);
        }
    }

    /// The families this system prefers for the generic family `key`, the
    /// best first: for `cjk`, the one for the user's language (Han
    /// characters are drawn differently in Japan, Korea, mainland China,
    /// Taiwan and Hong Kong); on Android, the ones `fonts.xml` lists.
    fn system_choice(&self, key: &str) -> Vec<String> {
        // Android 13 and later keeps the flags in an emoji font of their
        // own, which a system update replaces alone: of the emoji fonts
        // listed, the one with the letters flags are written with.
        if key == "flags" {
            return self.having(self.listed("Zsye", None), '\u{1F1E6}');
        }
        let han = (key == "cjk").then(Han::current).flatten();
        // The script `fonts.xml` tags the generic family's fonts with.
        let iso = match key {
            "cjk" => "Hani",
            "korean" => "Hang",
            "emoji" => "Zsye",
            _ => return Vec::new(),
        };
        let mut out = self.listed(iso, han.map(Han::tag));
        if let Some(han) = han {
            out.extend(han.families().iter().map(|f| f.to_string()));
        }
        out
    }

    /// The families Android's `fonts.xml` lists for the script `iso`, those
    /// for the language `prefer` first. None on other systems.
    fn listed(&self, iso: &str, prefer: Option<&str>) -> Vec<String> {
        #[cfg(target_os = "android")]
        if let Some(xml) = super::fontsxml::system() {
            return self.listed_in(xml, iso, prefer);
        }
        let _ = (iso, prefer);
        Vec::new()
    }

    /// [`listed`](Self::listed) for one `fonts.xml`: its font files' family
    /// names, for those of the files that are installed.
    #[cfg(any(target_os = "android", test))]
    fn listed_in(
        &self,
        xml: &super::fontsxml::FontsXml,
        iso: &str,
        prefer: Option<&str>,
    ) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for font in xml.fallbacks(iso, prefer) {
            let face = self.faces.iter().find(|f| {
                f.index == font.index && f.path.file_name().is_some_and(|n| n == font.file.as_str())
            });
            if let Some(face) = face
                && !out.contains(&face.info.family)
            {
                out.push(face.info.family.clone());
            }
        }
        out
    }

    /// The family text in `script` falls back to, chosen (the first time)
    /// for `sample`, the character that needed it: one that has it, where
    /// there is one. Without a sample (the script asked for by name), the
    /// family that says it is for the script.
    pub(crate) fn script_family(
        &self,
        script: &'static Script,
        sample: Option<char>,
    ) -> Option<(String, Vec<&SystemFace>)> {
        let known = |index: &Self| {
            let scripts = index.scripts.lock().unwrap_or_else(|e| e.into_inner());
            scripts.get(script.key).cloned()
        };
        let found = match known(self) {
            Some(found) => found,
            None => {
                // No family has the character: the script's family all the
                // same, for the rest of the text.
                let found = self
                    .find_script_family(script, sample)
                    .or_else(|| sample.and_then(|_| self.find_script_family(script, None)));
                // Kept once a character chose it; a family asked for by
                // name doesn't decide what text gets.
                if sample.is_some() {
                    let mut scripts = self.scripts.lock().unwrap_or_else(|e| e.into_inner());
                    scripts.insert(script.key, found.clone());
                }
                found
            }
        };
        self.family(&found?)
    }

    /// [`script_family`](Self::script_family)'s search: the normalized name
    /// of the family found.
    fn find_script_family(&self, script: &Script, sample: Option<char>) -> Option<String> {
        // What the system says: Android's list, Core Text's pick (read
        // from its file if the scan didn't have it).
        let mut said = self.listed(script.iso, None);
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        if self.system
            && let Some(c) = sample
            && let Some(pick) = crate::platform::font_match::font_for(c)
        {
            if let Some(file) = &pick.file
                && self.family(&normalize(&pick.family)).is_none()
            {
                self.learn(file);
            }
            said.push(pick.family);
        }
        self.first_having(said.drain(..).map(|n| normalize(&n)), sample)
            .or_else(|| self.covering(script, sample))
    }

    /// Those of the families `names` that are installed and have `c`.
    fn having(&self, names: Vec<String>, c: char) -> Vec<String> {
        let has = |n: &String| self.first_having([normalize(n)], Some(c)).is_some();
        names.into_iter().filter(has).collect()
    }

    /// The first of the families `names` (normalized) that is installed and
    /// has `sample`.
    fn first_having(
        &self,
        names: impl IntoIterator<Item = String>,
        sample: Option<char>,
    ) -> Option<String> {
        names.into_iter().find(|name| {
            self.faces_of(name)
                .is_some_and(|faces| sample.is_none_or(|c| self.has(regular(&faces), c)))
        })
    }

    /// The installed family that best covers `script`, by what the fonts
    /// say of themselves: those that declare the script's block in `OS/2`,
    /// or carry its name (Noto Sans Javanese: the scripts encoded since
    /// Unicode 5.1 have no bit to declare), in the order of
    /// [`rank`](Self::rank); the first whose `cmap` has `sample`.
    fn covering(&self, script: &Script, sample: Option<char>) -> Option<String> {
        /// How many families' `cmap`s are read before giving up.
        const TRIED: usize = 24;
        let bit = script.os2_bit();
        let mut found: Vec<(Rank, &String, &SystemFace)> = self
            .by_family
            .iter()
            .filter_map(|(key, ids)| {
                let faces: Vec<&SystemFace> = ids.iter().map(|&i| &self.faces[i]).collect();
                let face = regular(&faces);
                let declared = bit.is_some_and(|b| face.info.declares(b));
                let named = named_for(&face.info.family, script);
                // A name alone is a guess (MS Gothic isn't for the Gothic
                // script): good enough when the `cmap` is checked next, or
                // when the script has no bit a font could declare.
                let fits = declared || (named && (sample.is_some() || bit.is_none()));
                fits.then(|| (self.rank(key, face, declared, named), key, face))
            })
            .collect();
        found.sort_by(|a, b| (a.0, a.1).cmp(&(b.0, b.1)));
        found
            .into_iter()
            .take(TRIED)
            .find(|(_, _, face)| sample.is_none_or(|c| self.has(face, c)))
            .map(|(_, key, _)| key.clone())
    }

    /// Where the family `key` (whose regular face is `face`) stands among a
    /// script's candidates, lower first: its place in the preferences
    /// (fontconfig's for `sans-serif`, the platform's interface fonts); a
    /// font made for the script (it declares it and is named for it) before
    /// one only named for it, before one that happens to cover it; Noto
    /// Sans, then the rest of Noto, the family made to be a fallback;
    /// proportional before monospaced.
    fn rank(&self, key: &str, face: &SystemFace, declared: bool, named: bool) -> Rank {
        let place = self
            .preferred
            .iter()
            .position(|p| p == key)
            .unwrap_or(usize::MAX);
        let made_for = match (declared, named) {
            (true, true) => 0,
            (false, true) => 1,
            _ => 2,
        };
        let noto = if key.starts_with("notosans") {
            0
        } else if key.starts_with("noto") {
            1
        } else {
            2
        };
        (place, made_for, noto, face.info.monospace)
    }

    /// Whether `face` has a glyph for `c`, read from its file's `cmap`.
    fn has(&self, face: &SystemFace, c: char) -> bool {
        std::fs::File::open(&face.path)
            .is_ok_and(|file| sfnt::has_char(&mut FileSource(file), face.index, c))
    }

    /// Every family, sorted by name.
    pub(crate) fn families(&self) -> Vec<FontFamilyInfo> {
        let mut out: Vec<FontFamilyInfo> = self
            .by_family
            .values()
            .map(|ids| {
                let faces: Vec<&SystemFace> = ids.iter().map(|&i| &self.faces[i]).collect();
                let mut styles: Vec<FontStyle> = faces
                    .iter()
                    .map(|f| FontStyle {
                        weight: FontWeight(f.info.weight),
                        italic: f.info.italic,
                    })
                    .collect();
                styles.sort_by_key(|s| (s.italic, s.weight));
                styles.dedup();
                FontFamilyInfo {
                    name: faces[0].info.family.clone(),
                    monospace: faces.iter().any(|f| f.info.monospace),
                    styles,
                }
            })
            .collect();
        out.sort_by_key(|f| f.name.to_lowercase());
        out
    }
}

/// The face of a family (`faces`, not empty) that draws regular text: of
/// normal width, upright, weight 400, or the nearest to that.
fn regular<'a>(faces: &[&'a SystemFace]) -> &'a SystemFace {
    let off = |f: &SystemFace| (f.info.width as i32 - 5).abs();
    let nearest = faces.iter().map(|f| off(f)).min();
    let normal: Vec<&SystemFace> = faces
        .iter()
        .copied()
        .filter(|f| Some(off(f)) == nearest)
        .collect();
    let cands: Vec<(u16, bool)> = normal
        .iter()
        .map(|f| (f.info.weight, f.info.italic))
        .collect();
    match super::best_match(&cands, FontStyle::NORMAL) {
        Some((i, _)) => normal[i],
        None => faces[0],
    }
}

/// Whether `key` (normalized) is a generic family name rather than a
/// family's: what no system has a font file of.
#[cfg_attr(not(any(target_os = "macos", target_os = "ios")), allow(dead_code))]
fn is_generic(key: &str) -> bool {
    matches!(
        key,
        "sans-serif"
            | "sans"
            | "sansserif"
            | "serif"
            | "monospace"
            | "mono"
            | "system-ui"
            | "emoji"
            | "symbol"
            | "cjk"
            | "korean"
            | "flags"
    ) || script::by_key(key).is_some()
}

/// Whether `family` (a font's family name) names `script`: "Noto Sans Tai
/// Tham" does Tai Tham. A short name must be a word of its own ("Noto Sans
/// Lao", not "Malaoui").
fn named_for(family: &str, script: &Script) -> bool {
    if script.key.len() < 5 {
        family
            .split(|c: char| !c.is_alphanumeric())
            .any(|word| word.eq_ignore_ascii_case(script.key))
    } else {
        normalize(family).contains(script.key)
    }
}

/// The first character of each script that text had no glyph for: what a
/// script's family is chosen by (see [`Index::script_family`]).
static SAMPLES: Mutex<Vec<(&'static str, char)>> = Mutex::new(Vec::new());

/// Text needs the system fallback `key` for `c`. Kept for a script's name,
/// the first time.
pub(crate) fn note_sample(key: &'static str, c: char) {
    if script::by_key(key).is_none() {
        return;
    }
    let mut samples = SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
    if !samples.iter().any(|(k, _)| *k == key) {
        samples.push((key, c));
    }
}

/// The character that first needed the script `key`'s family, if text has.
fn sample(key: &str) -> Option<char> {
    let samples = SAMPLES.lock().unwrap_or_else(|e| e.into_inner());
    samples.iter().find(|(k, _)| *k == key).map(|(_, c)| *c)
}

/// The POSIX locale (`LC_ALL`, `LC_CTYPE`, `LANG`, the first set), e.g.
/// `ja_JP.UTF-8`; empty when none is.
fn locale() -> String {
    ["LC_ALL", "LC_CTYPE", "LANG"]
        .iter()
        .filter_map(|v| std::env::var(v).ok())
        .find(|v| !v.is_empty())
        .unwrap_or_default()
}

/// Whose Han characters to draw: they are drawn differently in Japan, Korea,
/// mainland China, Taiwan and Hong Kong, and each system has a font (or a
/// face of a collection) for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Han {
    Japanese,
    Korean,
    Simplified,
    Traditional,
    HongKong,
}

impl Han {
    /// The variant a locale reads: a POSIX name (`ja_JP.UTF-8`, `zh_TW`) or
    /// a BCP 47 tag (`zh-Hant-HK`). `None` for a language that isn't
    /// written with Han characters.
    fn of(locale: &str) -> Option<Han> {
        let l = locale.to_ascii_lowercase().replace('-', "_");
        let l = l.split(['.', '@']).next().unwrap_or("");
        let mut parts = l.split('_');
        let rest: Vec<&str> = match parts.next()? {
            "ja" => return Some(Han::Japanese),
            "ko" => return Some(Han::Korean),
            "zh" => parts.collect(),
            _ => return None,
        };
        let has = |s: &str| rest.contains(&s);
        Some(if has("hans") {
            Han::Simplified
        } else if has("hk") || has("mo") {
            Han::HongKong
        } else if has("hant") || has("tw") {
            Han::Traditional
        } else {
            Han::Simplified
        })
    }

    /// The variant for the user: their first language written with Han
    /// characters ([`preferred_languages`](crate::platform::preferred_languages),
    /// an app's own choice first), else the POSIX locale's (`LC_CTYPE`
    /// set to Japanese under an English interface).
    fn current() -> Option<Han> {
        crate::platform::preferred_languages()
            .iter()
            .find_map(|l| Han::of(l))
            .or_else(|| Han::of(&locale()))
    }

    /// The language as Android's `fonts.xml` tags its families.
    fn tag(self) -> &'static str {
        match self {
            Han::Japanese => "ja",
            Han::Korean => "ko",
            Han::Simplified => "zh-Hans",
            Han::Traditional | Han::HongKong => "zh-Hant",
        }
    }

    /// This platform's families for the variant, the best first.
    fn families(self) -> &'static [&'static str] {
        if cfg!(windows) {
            match self {
                Han::Japanese => &["Yu Gothic", "Meiryo", "MS Gothic"],
                Han::Korean => &["Malgun Gothic", "Gulim"],
                Han::Simplified => &["Microsoft YaHei", "SimSun"],
                Han::Traditional | Han::HongKong => &["Microsoft JhengHei", "MingLiU"],
            }
        } else if cfg!(any(target_os = "macos", target_os = "ios")) {
            match self {
                Han::Japanese => &["Hiragino Sans", "Hiragino Kaku Gothic ProN"],
                Han::Korean => &["Apple SD Gothic Neo"],
                Han::Simplified => &["PingFang SC", "Hiragino Sans GB", "Heiti SC"],
                Han::Traditional => &["PingFang TC", "Heiti TC"],
                Han::HongKong => &["PingFang HK", "PingFang TC", "Heiti TC"],
            }
        } else {
            // Noto Sans CJK: one collection, a face per region.
            match self {
                Han::Japanese => &["Noto Sans CJK JP", "Noto Sans JP"],
                Han::Korean => &["Noto Sans CJK KR", "Noto Sans KR"],
                Han::Simplified => &["Noto Sans CJK SC", "Noto Sans SC"],
                Han::Traditional => &["Noto Sans CJK TC", "Noto Sans TC"],
                Han::HongKong => &["Noto Sans CJK HK", "Noto Sans CJK TC", "Noto Sans HK"],
            }
        }
    }
}

/// The families a script's fallback is taken from first on this platform,
/// after fontconfig's own preferences: the fonts its user interface falls
/// back to. Only an order among the fonts that cover the script; a family
/// that isn't installed, or doesn't have the character, is passed over.
fn fallback_preference() -> &'static [&'static str] {
    if cfg!(windows) {
        // "Script and font support in Windows": what each script's text
        // is drawn with since Windows 10.
        &[
            "Segoe UI",
            "Leelawadee UI",
            "Nirmala UI",
            "Ebrima",
            "Gadugi",
            "Javanese Text",
            "Myanmar Text",
            "Microsoft Himalaya",
            "Mongolian Baiti",
            "Microsoft Yi Baiti",
            "Microsoft New Tai Lue",
            "Microsoft Tai Le",
            "Microsoft PhagsPa",
            "MV Boli",
            "Estrangelo Edessa",
            "Segoe UI Historic",
            "Sylfaen",
            "Tahoma",
        ]
    } else if cfg!(any(target_os = "macos", target_os = "ios")) {
        // What Core Text falls back to on macOS 26 and iOS 26, then the
        // older interface fonts. Those with OpenType layout tables first:
        // Geeza Pro and Thonburi have Apple's (`morx`) alone, which
        // shaping reads for substitutions but not with the script's
        // rules (Geeza Pro's Arabic joins through presentation forms, with
        // no LAM ALEF ligature).
        &[
            ".SF Arabic",
            ".SF Hebrew",
            ".SF Armenian",
            ".SF Georgian",
            ".ThonburiUI",
            ".SF Devanagari",
            ".SF Bangla",
            ".SF Gujarati",
            ".SF Gurmukhi",
            ".SF Kannada",
            ".SF Malayalam",
            ".SF Odia",
            ".SF Tamil",
            ".SF Telugu",
            "Arial Hebrew",
            "Kohinoor Devanagari",
            "Kohinoor Bangla",
            "Kohinoor Gujarati",
            "Kohinoor Telugu",
            "Geeza Pro",
            "Thonburi",
        ]
    } else {
        &[]
    }
}

/// Built-in candidates for a generic family on this platform, tried after
/// any fontconfig aliases.
fn generic(key: &str) -> &'static [&'static str] {
    let windows = cfg!(windows);
    let apple = cfg!(any(target_os = "macos", target_os = "ios"));
    let android = cfg!(target_os = "android");
    match key {
        "sans-serif" | "system-ui" => {
            if windows {
                &["Segoe UI", "Arial", "Tahoma"]
            } else if apple {
                &["Helvetica Neue", "Helvetica", "Arial", "Geneva"]
            } else if android {
                &["Roboto", "Noto Sans", "Droid Sans"]
            } else {
                &[
                    "DejaVu Sans",
                    "Liberation Sans",
                    "Noto Sans",
                    "Cantarell",
                    "Ubuntu",
                    "FreeSans",
                ]
            }
        }
        "serif" => {
            if windows {
                &["Times New Roman", "Cambria", "Georgia"]
            } else if apple {
                &["Times New Roman", "Times", "Georgia"]
            } else if android {
                &["Noto Serif", "Droid Serif"]
            } else {
                &[
                    "DejaVu Serif",
                    "Liberation Serif",
                    "Noto Serif",
                    "FreeSerif",
                ]
            }
        }
        "monospace" => {
            if windows {
                &["Cascadia Mono", "Consolas", "Lucida Console", "Courier New"]
            } else if apple {
                &["SF Mono", "Menlo", "Monaco", "Courier New", "Courier"]
            } else if android {
                &[
                    "Droid Sans Mono",
                    "Roboto Mono",
                    "Cutive Mono",
                    "Noto Sans Mono",
                ]
            } else {
                &[
                    "DejaVu Sans Mono",
                    "Liberation Mono",
                    "Noto Sans Mono",
                    "Ubuntu Mono",
                    "FreeMono",
                ]
            }
        }
        "emoji" => {
            if windows {
                &["Segoe UI Emoji"]
            } else if apple {
                &["Apple Color Emoji"]
            } else {
                &[
                    "Noto Color Emoji",
                    "Twemoji",
                    "Twitter Color Emoji",
                    "JoyPixels",
                    "Noto Emoji",
                    "Symbola",
                ]
            }
        }
        "symbol" => {
            if windows {
                &["Segoe UI Symbol"]
            } else if apple {
                &["Apple Symbols"]
            } else if android {
                &["Noto Sans Symbols", "Noto Sans Symbols 2"]
            } else {
                &[
                    "DejaVu Sans",
                    "Noto Sans Symbols",
                    "Noto Sans Symbols2",
                    "Symbola",
                    "FreeSerif",
                ]
            }
        }
        "cjk" => {
            if windows {
                &[
                    "Microsoft YaHei",
                    "Yu Gothic",
                    "Malgun Gothic",
                    "MS Gothic",
                    "SimSun",
                ]
            } else if apple {
                &[
                    "Hiragino Sans",
                    "PingFang SC",
                    "Apple SD Gothic Neo",
                    "STHeiti",
                    "Heiti SC",
                ]
            } else {
                // Noto Sans CJK is Android's (`NotoSansCJK-Regular.ttc`) and
                // most distributions' (`fonts-noto-cjk`): one collection, a
                // face per region, each covering all of CJK.
                &[
                    "Noto Sans CJK SC",
                    "Noto Sans CJK JP",
                    "Noto Sans CJK TC",
                    "Noto Sans CJK KR",
                    "Noto Sans SC",
                    "Noto Sans JP",
                    "Source Han Sans",
                    "Source Han Sans SC",
                    "Droid Sans Fallback",
                    "WenQuanYi Micro Hei",
                    "WenQuanYi Zen Hei",
                    "VL Gothic",
                    "IPAGothic",
                    "IPAPGothic",
                    "Takao Gothic",
                    "Baekmuk Gulim",
                    "UnDotum",
                    "NanumGothic",
                ]
            }
        }
        // Not a public generic name: the Korean family the system
        // fallbacks add when the `cjk` one has no Hangul.
        "korean" => {
            if windows {
                &["Malgun Gothic", "Gulim", "Dotum"]
            } else if apple {
                &["Apple SD Gothic Neo", "AppleGothic"]
            } else {
                &[
                    "Noto Sans CJK KR",
                    "Noto Sans KR",
                    "Source Han Sans K",
                    "NanumGothic",
                    "UnDotum",
                    "Baekmuk Gulim",
                ]
            }
        }
        _ => &[],
    }
}

/// This platform's font directories, and fontconfig's aliases where it has
/// them.
fn font_dirs() -> (Vec<PathBuf>, HashMap<String, Alias>) {
    let mut dirs: Vec<PathBuf> = std::env::var_os("STIPPLE_FONT_DIRS")
        .map(|v| std::env::split_paths(&v).collect())
        .unwrap_or_default();
    let mut aliases = HashMap::new();
    let home = std::env::var_os("HOME").map(PathBuf::from);
    if cfg!(target_family = "wasm") {
        // No file system: only fonts the app loads itself.
    } else if cfg!(windows) {
        let windir = std::env::var_os("WINDIR")
            .or_else(|| std::env::var_os("SystemRoot"))
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("C:\\Windows"));
        dirs.push(windir.join("Fonts"));
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join("Microsoft\\Windows\\Fonts"));
        }
    } else if cfg!(target_os = "ios") {
        // The simulator runs on the Mac's file system, where
        // `/System/Library/Fonts` is the Mac's: its own fonts (the ones Core
        // Text draws with there) are under its runtime root.
        let root =
            std::env::var_os("SIMULATOR_ROOT").map_or_else(|| PathBuf::from("/"), PathBuf::from);
        dirs.push(root.join("System/Library/Fonts"));
    } else if cfg!(target_os = "macos") {
        dirs.push("/System/Library/Fonts".into());
        dirs.push("/Library/Fonts".into());
        dirs.push("/Network/Library/Fonts".into());
        if let Some(h) = &home {
            dirs.push(h.join("Library/Fonts"));
        }
    } else if cfg!(target_os = "android") {
        dirs.push("/system/fonts".into());
        dirs.push("/product/fonts".into());
    } else if let Some(config) = fontconfig::load_system() {
        dirs.extend(config.dirs);
        aliases = config.aliases;
    } else {
        dirs.push("/usr/share/fonts".into());
        dirs.push("/usr/local/share/fonts".into());
        if let Some(h) = &home {
            dirs.push(h.join(".local/share/fonts"));
            dirs.push(h.join(".fonts"));
        }
    }
    (dirs, aliases)
}

/// Read the headers of every font file under `dirs`, recursively.
pub(crate) fn scan(dirs: &[PathBuf]) -> Vec<SystemFace> {
    let mut files = Vec::new();
    let mut seen = std::collections::HashSet::new();
    for d in dirs {
        collect(d, 0, &mut files, &mut seen);
    }
    let mut out = Vec::new();
    for path in files {
        let Ok(file) = std::fs::File::open(&path) else {
            continue;
        };
        let mut src = FileSource(file);
        // A face whose glyphs can't be drawn here is none of the system's.
        for (index, info) in sfnt::read_faces(&mut src) {
            if info.undrawable {
                continue;
            }
            out.push(SystemFace {
                path: path.clone(),
                index,
                info,
            });
        }
    }
    out
}

fn collect(
    dir: &Path,
    depth: u32,
    out: &mut Vec<PathBuf>,
    seen: &mut std::collections::HashSet<PathBuf>,
) {
    if depth > 8 {
        return;
    }
    // Directories reached twice (symlinks, nested config entries) are read once.
    let Ok(real) = std::fs::canonicalize(dir) else {
        return;
    };
    if !seen.insert(real) {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    entries.sort();
    for path in entries {
        if path.is_dir() {
            collect(&path, depth + 1, out, seen);
        } else if path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "ttf" | "ttc" | "otf" | "otc"
            )
        }) {
            out.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(family: &str, weight: u16, italic: bool, mono: bool) -> SystemFace {
        SystemFace {
            path: format!("/fonts/{family}-{weight}-{italic}.ttf").into(),
            index: 0,
            info: FaceInfo {
                family: family.into(),
                weight,
                italic,
                monospace: mono,
                ..FaceInfo::default()
            },
        }
    }

    fn index() -> Index {
        let faces = vec![
            face("JetBrains Mono", 400, false, true),
            face("JetBrains Mono", 700, false, true),
            face("JetBrains Mono", 400, true, true),
            face("Liberation Sans", 400, false, false),
            face("DejaVu Sans Mono", 400, false, true),
        ];
        let mut aliases = HashMap::new();
        aliases.insert(
            "Arial".to_string(),
            Alias {
                accept: vec!["Liberation Sans".into()],
                ..Alias::default()
            },
        );
        aliases.insert(
            "monospace".to_string(),
            Alias {
                prefer: vec!["Missing Mono".into(), "JetBrains Mono".into()],
                ..Alias::default()
            },
        );
        Index::new(faces, aliases)
    }

    #[test]
    fn families_match_ignoring_case_and_spaces() {
        let idx = index();
        let (name, faces) = idx.resolve("jetbrainsmono").unwrap();
        assert_eq!(name, "JetBrains Mono");
        assert_eq!(faces.len(), 3);
        assert!(idx.resolve("Nonexistent Font").is_none());
    }

    #[test]
    fn aliases_and_generics_resolve_in_order() {
        let idx = index();
        // fontconfig's prefer list: the missing family is skipped.
        assert_eq!(idx.resolve("monospace").unwrap().0, "JetBrains Mono");
        assert_eq!(idx.resolve("mono").unwrap().0, "JetBrains Mono");
        // A metric alias stands in for a missing family.
        assert_eq!(idx.resolve("Arial").unwrap().0, "Liberation Sans");
        // Without aliases, the built-in generic list applies.
        let bare = Index::new(index().faces, HashMap::new());
        if cfg!(all(
            any(target_os = "linux", target_os = "fullrust"),
            not(target_os = "android")
        )) {
            assert_eq!(bare.resolve("monospace").unwrap().0, "DejaVu Sans Mono");
            assert_eq!(bare.resolve("sans-serif").unwrap().0, "Liberation Sans");
        }
    }

    #[test]
    fn cjk_follows_the_locales_region() {
        let noto_cjk_for = |locale: &str| Han::of(locale).map(|h| h.families()[0]);
        if cfg!(all(
            any(target_os = "linux", target_os = "fullrust"),
            not(target_os = "android")
        )) {
            assert_eq!(noto_cjk_for("ja_JP.UTF-8"), Some("Noto Sans CJK JP"));
            assert_eq!(noto_cjk_for("ko_KR"), Some("Noto Sans CJK KR"));
            assert_eq!(noto_cjk_for("zh_TW.UTF-8"), Some("Noto Sans CJK TC"));
            assert_eq!(noto_cjk_for("zh-Hant"), Some("Noto Sans CJK TC"));
            assert_eq!(noto_cjk_for("zh_HK"), Some("Noto Sans CJK HK"));
            assert_eq!(noto_cjk_for("zh_CN.UTF-8"), Some("Noto Sans CJK SC"));
        }
        assert_eq!(noto_cjk_for("en_US.UTF-8"), None);
        assert_eq!(noto_cjk_for(""), None);
        // POSIX names and BCP 47 tags, a script over a region.
        assert_eq!(Han::of("ja"), Some(Han::Japanese));
        assert_eq!(Han::of("ko-KR"), Some(Han::Korean));
        assert_eq!(Han::of("zh"), Some(Han::Simplified));
        assert_eq!(Han::of("zh-Hans-HK"), Some(Han::Simplified));
        assert_eq!(Han::of("zh-Hant-TW"), Some(Han::Traditional));
        assert_eq!(Han::of("zh-Hant-HK"), Some(Han::HongKong));
        assert_eq!(Han::of("zh_MO.UTF-8"), Some(Han::HongKong));
        assert_eq!(Han::of("zh-TW"), Some(Han::Traditional));
        assert_eq!(Han::of("zhx"), None);
        assert_eq!(Han::of("fr-FR"), None);
        // What `fonts.xml` calls each.
        assert_eq!(Han::Japanese.tag(), "ja");
        assert_eq!(Han::HongKong.tag(), "zh-Hant");
    }

    /// Font files written to a directory of their own, indexed, and removed
    /// with the value.
    struct Installed {
        dir: PathBuf,
        index: Index,
    }

    impl Drop for Installed {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.dir).ok();
        }
    }

    /// A system with these fonts: (family, the `OS/2` ranges it declares,
    /// the characters it has).
    fn installed(test: &str, fonts: &[(&str, &[u8], &[char])], sans_serif: &[&str]) -> Installed {
        let dir = std::env::temp_dir().join(format!("stipple-{test}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for (family, bits, chars) in fonts {
            let bytes = super::super::sfnt::tests::fake_script_face(family, bits, chars);
            std::fs::write(dir.join(format!("{}.ttf", normalize(family))), bytes).unwrap();
        }
        let mut aliases = HashMap::new();
        if !sans_serif.is_empty() {
            aliases.insert(
                "sans-serif".to_string(),
                Alias {
                    prefer: sans_serif.iter().map(|s| s.to_string()).collect(),
                    ..Alias::default()
                },
            );
        }
        let index = Index::new(scan(std::slice::from_ref(&dir)), aliases);
        Installed { dir, index }
    }

    const THAI: u8 = 24;
    const GOTHIC: u8 = 86;
    const FONTS: &[(&str, &[u8], &[char])] = &[
        ("Latin Only", &[0], &['a']),
        ("Noto Serif Thai", &[THAI], &['ก', 'ข']),
        ("Noto Sans Thai", &[THAI], &['ก', 'ข']),
        ("Noto Sans Thai UI", &[THAI], &['ก', 'ข']),
        ("Pan Unicode", &[0, THAI], &['a', 'ก', 'ข', 'ฃ']),
        // Says Thai, has none of it.
        ("A Thai Claim", &[0, THAI], &['a']),
        // Named for its script, which has no range to declare.
        ("Noto Sans Javanese", &[], &['ꦗ']),
        // Not the Gothic script's.
        ("Some Gothic", &[0], &['a']),
    ];

    fn found(index: &Index, key: &str, sample: Option<char>) -> Option<String> {
        let script = script::by_key(key).unwrap();
        index.script_family(script, sample).map(|(name, _)| name)
    }

    #[test]
    fn a_scripts_family_declares_it_and_has_the_character() {
        let fonts = installed("thai", FONTS, &[]);
        let index = &fonts.index;
        // Noto Sans before Noto Serif before the rest; the plain family
        // before its UI cut.
        assert_eq!(
            found(index, "thai", Some('ก')).as_deref(),
            Some("Noto Sans Thai")
        );
        // Chosen once: the next character doesn't change it.
        assert_eq!(
            found(index, "thai", Some('ฃ')).as_deref(),
            Some("Noto Sans Thai")
        );
        assert_eq!(
            found(index, "thai", None).as_deref(),
            Some("Noto Sans Thai")
        );
        // By name, as a generic family.
        assert_eq!(index.resolve("Thai").unwrap().0, "Noto Sans Thai");
        assert!(index.resolve("Hebrew").is_none());
    }

    #[test]
    fn the_character_that_asked_chooses_among_a_scripts_families() {
        let fonts = installed("thaisample", FONTS, &[]);
        // Only one family has this letter.
        assert_eq!(
            found(&fonts.index, "thai", Some('ฃ')).as_deref(),
            Some("Pan Unicode")
        );
        // One nobody has: the script's family all the same.
        let fonts = installed("thainone", FONTS, &[]);
        assert_eq!(
            found(&fonts.index, "thai", Some('ฮ')).as_deref(),
            Some("Noto Sans Thai")
        );
    }

    /// A family the scan didn't find (macOS keeps PingFang in a mobile
    /// asset) is read from the file the system names for it, once, and
    /// resolves like the scanned ones; a scanned file isn't read again.
    #[test]
    fn a_family_outside_the_scan_is_learned_from_its_file() {
        let fonts = installed("learn", &[("Scanned Sans", &[0], &['a'])], &[]);
        let index = &fonts.index;
        let elsewhere = fonts.dir.join("elsewhere");
        std::fs::create_dir_all(&elsewhere).unwrap();
        let file = elsewhere.join("asset.ttf");
        let bytes = super::super::sfnt::tests::fake_script_face("Asset Gothic", &[0], &['b']);
        std::fs::write(&file, bytes).unwrap();
        assert!(index.resolve("Asset Gothic").is_none());
        index.learn(&file);
        index.learn(&file);
        let (name, faces) = index.resolve("assetgothic").unwrap();
        assert_eq!((name.as_str(), faces.len()), ("Asset Gothic", 1));
        assert_eq!(faces[0].path, file);
        let scanned = index.resolve("Scanned Sans").unwrap().1[0].path.clone();
        index.learn(&scanned);
        assert_eq!(index.resolve("Scanned Sans").unwrap().1.len(), 1);
        // A test's index asks the system nothing: a name it lacks is none.
        assert!(index.resolve("Helvetica Neue").is_none());
    }

    /// Android 13 keeps the flags apart from the other emoji: of the emoji
    /// fonts it lists, the flags come from the one that has their letters.
    #[test]
    fn the_flags_family_is_the_emoji_one_that_has_them() {
        let fonts = installed(
            "flags",
            &[
                ("Noto Color Emoji", &[], &['😀']),
                ("Noto Color Emoji Flags", &[], &['🇦', '🇿']),
            ],
            &[],
        );
        let listed = [
            "Noto Color Emoji",
            "Noto Color Emoji Flags",
            "Not Installed",
        ];
        let listed: Vec<String> = listed.iter().map(|n| n.to_string()).collect();
        assert_eq!(
            fonts.index.having(listed.clone(), '🇦'),
            ["Noto Color Emoji Flags"]
        );
        assert_eq!(fonts.index.having(listed, '😀'), ["Noto Color Emoji"]);
        // No list (any system but Android): no family of their own.
        assert!(fonts.index.resolve("flags").is_none());
    }

    #[test]
    fn fontconfigs_sans_serif_preferences_come_first() {
        // The preferred family that lacks the letter is passed over.
        let fonts = installed(
            "thaiprefer",
            FONTS,
            &["A Thai Claim", "Pan Unicode", "Missing"],
        );
        assert_eq!(
            found(&fonts.index, "thai", Some('ก')).as_deref(),
            Some("Pan Unicode")
        );
    }

    #[test]
    fn a_script_without_a_range_is_found_by_the_fonts_name() {
        let fonts = installed("javanese", FONTS, &[]);
        let index = &fonts.index;
        assert_eq!(
            found(index, "javanese", None).as_deref(),
            Some("Noto Sans Javanese")
        );
        assert_eq!(
            found(index, "javanese", Some('ꦗ')).as_deref(),
            Some("Noto Sans Javanese")
        );
        // A name is only a guess where a font could have declared the
        // script: "Some Gothic" has no Gothic letter, and doesn't say so.
        assert!(script::by_key("gothic").unwrap().os2_bit() == Some(GOTHIC));
        assert_eq!(found(index, "gothic", None), None);
        assert_eq!(found(index, "gothic", Some('\u{10330}')), None);
        // A short name is a word of the family's.
        let lao = script::by_key("lao").unwrap();
        assert!(named_for("Noto Sans Lao UI", lao) && !named_for("Malaoui", lao));
        let tai_tham = script::by_key("taitham").unwrap();
        assert!(named_for("Noto Sans Tai Tham", tai_tham));
    }

    #[test]
    fn androids_list_names_the_installed_families() {
        let at = |file: &str, index: u32, family: &str| SystemFace {
            path: format!("/system/fonts/{file}").into(),
            index,
            info: FaceInfo {
                family: family.into(),
                weight: 400,
                ..FaceInfo::default()
            },
        };
        let cjk = "NotoSansCJK-Regular.ttc";
        let index = Index::new(
            vec![
                at("NotoNaskhArabic-Regular.ttf", 0, "Noto Naskh Arabic"),
                at("NotoNaskhArabicUI-Bold.ttf", 0, "Noto Naskh Arabic UI"),
                at("NotoNaskhArabicUI-Regular.ttf", 0, "Noto Naskh Arabic UI"),
                at(cjk, 0, "Noto Sans CJK JP"),
                at(cjk, 1, "Noto Sans CJK KR"),
                at(cjk, 2, "Noto Sans CJK SC"),
                at(cjk, 3, "Noto Sans CJK TC"),
                at(cjk, 4, "Noto Sans CJK HK"),
                // Its UI cut, which the list puts first, isn't installed.
                at("NotoSansThai-Regular.ttf", 0, "Noto Sans Thai"),
            ],
            HashMap::new(),
        );
        let xml = super::super::fontsxml::FontsXml::parse(super::super::fontsxml::tests::API_33);
        assert_eq!(
            index.listed_in(&xml, "Arab", None),
            ["Noto Naskh Arabic UI", "Noto Naskh Arabic"]
        );
        assert_eq!(index.listed_in(&xml, "Thai", None), ["Noto Sans Thai"]);
        assert!(index.listed_in(&xml, "Hebr", None).is_empty());
        assert_eq!(
            index.listed_in(&xml, "Hani", Some("ja")),
            [
                "Noto Sans CJK JP",
                "Noto Sans CJK SC",
                "Noto Sans CJK TC",
                "Noto Sans CJK KR"
            ]
        );
        assert_eq!(index.listed_in(&xml, "Hani", None)[0], "Noto Sans CJK SC");
        assert_eq!(index.listed_in(&xml, "Hang", None), ["Noto Sans CJK KR"]);
    }

    #[test]
    fn families_list_styles_and_spacing() {
        let list = index().families();
        let names: Vec<&str> = list.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(
            names,
            ["DejaVu Sans Mono", "JetBrains Mono", "Liberation Sans"]
        );
        let jb = &list[1];
        assert!(jb.monospace);
        assert_eq!(
            jb.styles,
            [FontStyle::NORMAL, FontStyle::BOLD, FontStyle::ITALIC]
        );
        assert!(!list[2].monospace);
    }

    #[test]
    fn scanning_reads_font_files_in_nested_directories() {
        let dir = std::env::temp_dir().join(format!("stipple-fontscan-{}", std::process::id()));
        let nested = dir.join("a/b");
        std::fs::create_dir_all(&nested).unwrap();
        let bytes = super::super::sfnt::tests::fake_face("Scan Test", "Bold", 700, false, false);
        std::fs::write(nested.join("ScanTest-Bold.TTF"), &bytes).unwrap();
        std::fs::write(dir.join("notes.txt"), b"not a font").unwrap();
        std::fs::write(dir.join("broken.ttf"), b"garbage").unwrap();
        let faces = scan(&[dir.clone(), dir.join("a")]);
        std::fs::remove_dir_all(&dir).ok();
        assert_eq!(faces.len(), 1, "{faces:?}");
        assert_eq!(faces[0].info.family, "Scan Test");
        assert_eq!(faces[0].info.weight, 700);
    }

    /// On a host with fonts, discovery finds a usable monospace family, and
    /// its bold is a real face rather than a synthesized one when the family
    /// has one.
    #[test]
    fn real_system_monospace_has_a_bold_face() {
        let Ok(mono) = crate::render::Font::from_family("monospace", FontStyle::NORMAL) else {
            eprintln!("skipping: no system monospace font");
            return;
        };
        assert!(mono.is_monospace());
        // Asking again shares the loaded family.
        let again = crate::render::Font::from_family("monospace", FontStyle::NORMAL).unwrap();
        assert_eq!(again, mono);
        assert_eq!(again.bold(), mono.bold());
        let bold = mono.bold();
        assert_eq!(bold.style(), FontStyle::BOLD);
        let has_bold = mono
            .available_styles()
            .iter()
            .any(|s| s.weight.0 >= 600 && !s.italic);
        assert_eq!(bold.is_synthesized().0, !has_bold);
        assert!(!crate::render::Font::families().is_empty());
    }
}
