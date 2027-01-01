# Fonts and text decorations

Text is shaped by `oxideav-scribe` and drawn by the same CPU rasterizer as
everything else, so fonts behave the same on every platform. This page covers
choosing fonts, styling text, and the lines drawn along it.

![fontdemo on X11](screenshots/stipple-x11-fonts.png)

## Fonts are handles

A `Font` is a family (its regular, bold, italic … faces) drawn in one
`FontStyle`, with the fonts it falls back to for characters it lacks. It is
cheap to clone: hand a copy to every element or glyph run that draws with it.
Two fonts compare equal when they draw the same faces in the same style, and
`Font::id()` gives a `FontId` to key caches (a glyph atlas, say) by.

## Getting a font

```rust
use stipple::prelude::*;

// An installed family, by name (case and spaces don't matter).
let mono = Font::from_family("JetBrains Mono", FontStyle::NORMAL)
    // A generic family, resolved to what this system has.
    .or_else(|_| Font::from_family("monospace", FontStyle::NORMAL))?;

// What a font picker lists: name, monospace flag, the styles it has faces for.
for family in Font::families() {
    println!("{} {:?}", family.name, family.monospace);
}

// Fonts the app ships (TrueType or OpenType, .ttf, .otf, .ttc).
let ui = Font::from_bytes(include_bytes!("Inter-Regular.ttf").to_vec())?
    .with_face(include_bytes!("Inter-Bold.ttf").to_vec())?;
```

The generic names are `sans-serif`, `serif`, `monospace`, `system-ui`,
`emoji`, `cjk` and `symbol`, and every script by its Unicode name, in lower
case without spaces (`arabic`, `hebrew`, `thai`, `devanagari`,
`canadianaboriginal` …: [a script's family](#a-scripts-family)).
`Font::system_default()` is the sans-serif face
an app draws with when it sets none (it says so on stderr, once, if the
system has none of the faces it looks for); it falls back to the system's
font for each script, and to its CJK, emoji and symbol fonts (see
[Fallbacks](#fallbacks)).

Outlines can be TrueType (`glyf`) or PostScript (`CFF `, and the variable
`CFF2`, drawn at its default instance), in a single font (`.ttf`, `.otf`) or
a collection (`.ttc`, `.otc`): the CJK fonts Android, macOS and most Linux
distributions ship (Noto Sans CJK, Hiragino, Source Han Sans) are CFF
collections. `oxideav-ttf` reads both kinds into the same outlines, so
shaping, fallback, metrics and drawing (CPU and GPU) treat them alike. CFF
curves are flattened to short lines in font units, which is invisible at
text sizes.

### Where system fonts come from

There is no font library underneath; Stipple reads the font directories
itself, opening each file only for its header tables (names, weight, slant,
spacing), and caches the list for the process. The first `from_family` or
`families` call pays for that scan.

The system fallbacks (the `cjk`, `emoji` and `symbol` families and each
script's, which a font
falls back to for characters it lacks) are found through the same list,
when text first needs them. Once a text field gets the input method, the
App's thread stops loading them itself: when its text first needs one, the
list is built and the fallback resolved and read on a background thread,
the text is drawn without it for that moment (boxes for the missing
glyphs), and the windows are drawn again when it's ready (nothing is read
ahead: indexing as the field got focus slowed the input method's own
start). Indexing can take
seconds on a cold disk (2 to 8 s for 147 files on CI's Windows runners,
where the antivirus scans each file as it's opened), and the first such
text is usually an input method's first preedit, which a stalled UI thread
breaks: the Microsoft Japanese IME lost the keys typed meanwhile, or left
its composition stuck. Before any text input (Japanese labels, a headless
render) fallbacks still load when the text needs them, on its thread
(`src/render/font/warm.rs`).

| Platform | Directories |
|---|---|
| Linux, BSDs | those fontconfig's configuration lists (`/etc/fonts/fonts.conf` or `$FONTCONFIG_FILE`, following its `<include>`s), else `/usr/share/fonts`, `/usr/local/share/fonts`, `~/.local/share/fonts`, `~/.fonts` |
| Windows | `%WINDIR%\Fonts` and the per-user `%LOCALAPPDATA%\Microsoft\Windows\Fonts` |
| macOS | `/System/Library/Fonts`, `/Library/Fonts`, `/Network/Library/Fonts`, `~/Library/Fonts` |
| iOS | `/System/Library/Fonts`; in the simulator, the simulator's own (`$SIMULATOR_ROOT/System/Library/Fonts`), not the Mac's |
| Android | `/system/fonts`, `/product/fonts` |
| Web | none: load the app's fonts with `Font::from_bytes` |

`STIPPLE_FONT_DIRS` (a `PATH`-style list) adds directories, searched first.

On macOS and iOS, a family asked for by name that the scan didn't find is
asked of Core Text, once per name, and read from the files Core Text has it
in: macOS 26 keeps PingFang (the `cjk` family for Chinese) in a mobile
asset under `/System/Library/AssetsV2`. The interface font itself
(`Font::system_default()`) is the file Core Text draws the interface with:
`SFNS.ttf` on macOS, `Core/SFUI.ttf` on iOS. A face whose glyphs are in
Apple's `hvgl` table alone isn't indexed, as it can't be drawn here:
PingFang's faces in `PingFangUI.ttc`, the only PingFang iOS 26 has. A face's
family is its English name, from a Mac record where the Windows ones are
in other languages only (Geeza Pro, Damascus, Al Bayan).

On Linux, fontconfig's `<alias>` rules are honored too: `monospace` takes the
first installed family of its `prefer` list (so a user's `fonts.conf`
preference wins), and a missing family falls to its `accept` substitutes
(Liberation Sans for Arial). Each platform also has built-in candidates for the
generic names (Menlo on macOS, Consolas on Windows, DejaVu Sans Mono on Linux).
Fontconfig's `<match>` rules and binary caches are not read.

The `cjk` family is, in order of preference:

| Platform | `cjk` |
|---|---|
| Android | Noto Sans CJK (`/system/fonts/NotoSansCJK-Regular.ttc`) |
| Linux, BSDs | Noto Sans CJK (`fonts-noto-cjk`, in `/usr/share/fonts/opentype/noto`), Source Han Sans, Droid Sans Fallback, WenQuanYi, VL Gothic, IPA Gothic, Nanum Gothic … |
| macOS, iOS | Hiragino Sans, PingFang SC, Apple SD Gothic Neo |
| Windows | Microsoft YaHei, Yu Gothic, Malgun Gothic, MS Gothic, SimSun |
| Web | none: pass a CJK font in `stipple.js`'s `font` list (see [web](platforms/web.md)) |

Han characters are drawn differently in Japan, Korea, China, Taiwan and Hong
Kong, so the family for the user's language comes first: their first
language written with Han characters among
`platform::preferred_languages()` (an app's own choice first), else the POSIX
locale's (`LC_ALL`, `LC_CTYPE` or `LANG`, say `ja_JP`). That is the Noto Sans
CJK face for the region on Linux, the family `fonts.xml` tags with the
language on Android (`ja`, `ko`, `zh-Hans`, `zh-Hant`), Hiragino Sans,
PingFang SC, TC or HK, or Apple SD Gothic Neo on macOS and iOS, and Yu
Gothic, Microsoft YaHei, Microsoft JhengHei or Malgun Gothic on Windows.
With no such language, the order above stands (Simplified Chinese first on
Android, as the system's own text). Checked on the Android 13 emulator with
the app's language set to `ja-JP`, `ko-KR`, `zh-TW` and `zh-HK`
(`cmd locale set-app-locales`), and by unit tests. On macOS 26, with
`set_preferred_languages` set to `ja`, `zh-Hans`, `zh-Hant`, `zh-HK` and
`ko` in turn: Hiragino Sans, PingFang SC, TC and HK (read from the mobile
asset, six weights, no bold: Semibold is drawn for it) and Apple SD Gothic
Neo, each drawing `骨` and full-width punctuation. In the iOS 26.3
simulator the same, but for Chinese: its PingFang is in `hvgl` alone, so
the `cjk` family is Hiragino Sans, whose Han characters are drawn the
Japanese way. On Windows (CI's Windows Server runner, in English) the `cjk`
family is Microsoft YaHei, the first of the order with no CJK language; the
names chosen by language have not been run there.
Where the `cjk` family has no Hangul (Hiragino, Yu Gothic), the system fallbacks add a
Korean family after it (Apple SD Gothic Neo, Malgun Gothic, Noto Sans CJK KR,
Nanum Gothic).

### A script's family

Text in any other script falls back to that script's family: `arabic`,
`thai`, `devanagari` and so on, 164 names, one per Unicode script (the
property comes from `intl`). The family is looked for the first time text
needs it, with the character that needed it, and kept for the process:

| Platform | A script's family |
|---|---|
| Android | the one `/system/etc/fonts.xml` lists for the script (`lang="und-Thai"`), the `compact` design before the `elegant` one (Noto Naskh Arabic UI, Noto Sans Thai UI, as the system's own interface); failing that, the search below |
| macOS, iOS | the one Core Text falls back to for the character (`CTFontCreateForString`), read from the file Core Text names if the scan didn't find it; failing that, the search below |
| Linux, BSDs, Windows | the search below |
| Web | none: pass a font for the script in `stipple.js`'s `font` list |

The search goes through the installed families that say they are for the
script: the script's bit is set in their `OS/2` table's Unicode ranges, or
their name carries the script's (Noto Sans Javanese: the scripts encoded
since Unicode 5.1 have no bit). They are tried in this order: fontconfig's
preferences for `sans-serif`; the fonts the platform's own interface falls
back to (Segoe UI, Leelawadee UI, Nirmala UI, Ebrima … on Windows); a font
made for the script before one that only covers it; Noto Sans, then the
rest of Noto; proportional before monospaced. The first whose `cmap` has the
character is the script's family. Only `cmap` tables are read for this, of
24 families at most, and no font is loaded before one is chosen.

Latin, Greek and Cyrillic fall back to the system's `sans-serif` (for an app
font that lacks them), and what belongs to no script (symbols, shared
punctuation) to `symbol`, which is also where a script's character goes
when its own family lacks it.

How this was checked:

- Linux: unit tests over small fonts built for them, and, with the fonts of
  the machine it was written on, Arabic, Hebrew, Thai, Devanagari, Bengali,
  Tamil, Georgian, Armenian, Ethiopic and Khmer greetings drawn through
  `Font::system_default()` with every letter a glyph (a script the machine
  has no font for is skipped; `STIPPLE_DUMP=dir` writes the picture).
- Android: `androiddemo` checks it as it starts
  (`examples/androiddemo/scripts.rs`): Thai, Arabic, Hebrew, Devanagari,
  Bengali, Tamil, Japanese and emoji drawn through
  `Font::system_default()`, every letter a glyph, and the family each
  script found logged. CI's emulator job requires that on API 30, 33 and
  34, and keeps a screenshot of the same text (`android-scripts.png`).
  It passed on local arm64 emulators of API 24, 30, 33 and 35 (December
  2026), each finding Noto Sans Thai UI, Noto Naskh Arabic UI, Noto Sans
  Hebrew, Noto Sans Devanagari UI, Noto Sans Bengali UI, Noto Sans Tamil
  UI, Noto Sans CJK SC and Noto Color Emoji (the flags from Noto Color
  Emoji Flags on 33 and 35). Before it, a screen of those scripts and a
  dozen more on the API 30, 33, 34 and 36 emulators, letters in every row,
  looked at by hand. The `fonts.xml` and the fonts of each were pulled and
  read on the host: every script the file lists (122
  on API 33, 34 and 36) resolves to an installed family, but for Javanese
  on API 30, whose file names a `.ttf` where the image has an `.otf`; the
  search finds that one, and alone picks a family the file lists for 121
  of the 122.
- macOS 26 (Apple silicon) and the iOS 26.3 simulator (a test binary run
  with `xcrun simctl spawn`): the greetings above and two dozen more
  (Gujarati, Gurmukhi, Kannada, Malayalam, Oriya, Telugu, Sinhala, Lao,
  Myanmar, Tibetan, Syriac, Thaana, Cherokee, Mongolian, Tifinagh,
  Canadian syllabics, Javanese, N'Ko, Persian, Urdu, Korean, Japanese,
  emoji) drawn through `Font::system_default()`, every letter a glyph, each
  script from the family Core Text picks, found in the index and loaded
  from the file Core Text names: `.SF Arabic`, `.SF Hebrew`, `.ThonburiUI`,
  `.SF Devanagari`, `.SF Bangla` and the other SF India faces, `.SF
  Georgian`, `.SF Armenian`, Kefa III, Khmer, Lao and Sinhala Sangam MN,
  Noto Sans Myanmar, Kokonor on macOS and Kailasa on iOS for Tibetan, the
  Noto Sans families for the rest. In the simulator they are the
  simulator's files. Emoji are Apple Color Emoji's glyphs on both, and draw
  on both (PNG bitmaps on macOS, `emjc` ones on iOS; see
  [Checked on each system's font](#checked-on-each-systems-font)).
  `fontdemo --scripts --scripts-require all` passes on
  macOS. Unit tests (macOS and iOS only, a missing font skipped) check
  Core Text's files and the system font, that a script is drawn from the
  file of Core Text's pick, and the `cjk` families; they pass in the
  simulator too. A failure of the Core Text lookup leaves the search.
- Windows: CI's `fontdemo --scripts` (see [Trying it](#trying-it)), on
  the Windows Server runner's fonts, draws the 23 scripts through Segoe UI
  and the search: Segoe UI for Arabic, Hebrew, Greek, Cyrillic, Armenian
  and Georgian, Ebrima for Ethiopic, Nirmala UI for the Indic scripts and
  Sinhala, Leelawadee UI for Thai, Lao and Khmer, Myanmar Text, Microsoft
  YaHei for Japanese and Chinese, Malgun Gothic for Korean. Every letter is
  a glyph, and the checks of CJK punctuation and wrapping, Thai and Lao
  marks and Arabic joining pass. Whether an Indic cluster is shaped there
  as a reference shaper shapes it isn't checked.

## Bold, italic and other weights

```rust
let bold = mono.bold();                         // FontWeight::BOLD
let light_italic = mono.styled(FontStyle::ITALIC.weight(FontWeight::LIGHT));
```

`styled` picks the family's face the way CSS does: the requested slant first,
then the nearest weight (heavier first above 500, lighter first below 400).
Faces of normal width are preferred over condensed or expanded ones. When the
family has no such face, the style is synthesized: an outline thickened for
bold, a 12° slant for italic. `font.is_synthesized()` says which. Each style is
loaded once and shared by every handle that asks for it.

## Fallbacks

```rust
let cjk = Font::from_family("cjk", FontStyle::NORMAL)?;
let emoji = Font::from_family("emoji", FontStyle::NORMAL)?;
let font = mono.with_fallbacks(&[cjk, emoji]);
// Or whatever this system has for symbols, CJK and emoji:
let font = mono.with_system_fallbacks();
```

A character the font has no glyph for is drawn from the first fallback that
has one, in order. Fallbacks follow the requested style: bold text uses each
fallback's bold face, where it has one. CJK and emoji fonts are large (5 to
20 MB), and each style drawn keeps its own copy.

The system's fallbacks (`with_system_fallbacks()`, which
`Font::system_default()` already has) are loaded only when text needs them: the
first time a string has a character no face of the font has, the system family
for it joins the chain (`cjk` for Han, kana and Hangul, then a Korean family
if that one lacks Hangul; `emoji` for pictographs; the
[script's family](#a-scripts-family) for a letter of any other script;
`symbol` for the rest),
once per style. An app that never shows Japanese never loads a CJK font, and a
translated one draws Japanese, Chinese, Korean, Arabic, Hebrew, Thai or Hindi
without asking for it.

## Fonts on elements

`App::font` sets the font for the whole app (by default, `Font::system_default()`,
loaded when the first frame is laid out; `App::no_font` draws no text at all,
for pixel tests that mustn't depend on installed fonts). Any text element, or a container
(applying to the text inside it that doesn't set its own), can change it:

```rust
Element::text("Title", 20.0, ink).bold();
Element::text("Note", 14.0, ink).italic();
Element::text("let x = 1;", 14.0, ink).font(mono.clone());
column(rows).font(mono.clone()).weight(FontWeight::MEDIUM);
```

These set the element's text style (its font, weight, slant and decoration
lines), which resolves against the app's font into the font drawn with.

## Metrics

`font.metrics(size_px)` returns a `FontMetrics`: ascent, descent, line gap and
line height, cap and x height, the widest advance, the underline's and the
strikeout's position and thickness, and whether the font is monospaced.
`font.advance_of(c, size_px)` is one character's advance: for a monospaced
font, a terminal cell's width.

Positions are offsets from the baseline growing downward, and each is the top
edge of its stroke. The line metrics are the ones the font recommends for line
spacing (its `hhea` values, or its typographic ones when it asks for those), as
FreeType and Core Text report them. Stipple's own text layout
(`Font::line_height`, `Font::baseline`) uses the font's typographic box, which
can be tighter.

## Decorations

```rust
Element::text("misspeled", 14.0, ink)
    .decorate(Decoration::NONE.underline(UnderlineStyle::Curly).color(red));
Element::text("old price", 14.0, ink).strikethrough();
Element::text("heading", 14.0, ink).decorate(Decoration::NONE.overline().underline(UnderlineStyle::Double));
```

`Decoration` holds an optional underline (`Single`, `Double`, `Curly`,
`Dotted`, `Dashed`), a strikethrough, an overline, and a color (the text's when
`None`) — a terminal's SGR 4:x, 9, 53 and 58. Positions and thickness come
from the font's metrics; straight lines are snapped to whole pixels.

To draw text yourself, `Scene::fill_text(text, origin, &paint)` draws a string
in a `TextPaint` (font, size, color and an optional decoration:
`TextPaint::new(&font, 14.0, color).decoration(deco)`); `Scene::fill_layout`
draws a `TextLayout` and `Scene::decorate_layout` its decorations; and
`Scene::draw_decoration(baseline, width, &paint)` draws one run's lines given
its baseline start and width.

`Element::underline(range)` is something else: it underlines a byte range, for
menu mnemonics.

## Rich text

`RichText` is one text made of runs, each with its own `SpanStyle`, and
images in the line. It wraps across runs, and right-to-left and mixed text
is reordered as one text, so a line of game UI doesn't have to be a `row` of
labels:

<!-- live: richtext -->

```rust
let coin = Arc::new(Svg::parse(COIN_SVG)?);
let line = RichText::new()
    .push("Sold 3 × ")
    .styled("Healing Potion", SpanStyle::new().color(purple).bold())
    .push(" for 120 ")
    .icon(InlineIcon::new(coin).alt(" gold"))
    .push(".");
label(cx, line);
paragraph(cx, RichText::new().push("You ").italic("really").push(" think so?"));
```

- `SpanStyle` sets a run's `color`, `font`, `weight` (`bold()`), `italic()`,
  `size`, decoration (`decorate`, `underline`, `strikethrough`) and
  `background` (a color filled behind the run, as tall as its line); whatever
  it leaves unset is the element's (or the `TextPaint`'s). `RichText::bold`,
  `italic` and `colored` are shorthands.
- A line is as tall as its tallest run or image, and every run of a line
  sits on one baseline.
- `InlineIcon` takes a bitmap or an SVG, as tall as the text unless given a
  `height`, as wide as its aspect ratio makes it, centered on the middle of the
  capitals. In the text it is one U+FFFC character (what `RichText::text`
  returns and selection indices count); `alt` stands for it when the text is
  copied or read by a screen reader (`RichText::plain_text`).
- Shaping happens per run, so a ligature or Arabic joining doesn't cross a
  change of style.
- Cut to its box or to a number of lines with an ellipsis, rich text keeps
  its runs: `.ellipsis(Ellipsis::End)` and `.max_lines(n)` on the element
  (see [widgets.md](widgets.md)).
- `label`, `heading` and `paragraph` take a `RichText` or a string;
  `Element::rich_text(text, size, color)` is the bare element.
- To draw it yourself: `Scene::fill_rich_text(&text, origin, &paint)`, or
  `text.layout(&font, size, direction, max_width)` and `Scene::fill_layout`.
- A `FloatImage` (`RichText::float`) floats left or right, or sits anywhere,
  and the text flows around it, keeping out of its box or of its opaque
  pixels only: see [text-flow.md](text-flow.md).

## Outline and shadow

Text over artwork needs a stroke or a shadow to stay readable:

```rust
Element::text("Victory!", 40.0, Color::WHITE)
    .text_outline(TextOutline::new(2.5, Color::BLACK))
    .text_shadow(TextShadow::new(Vec2::new(2.0, 3.0), Color::rgba(0, 0, 0, 150)).blur(2.0));
let paint = TextPaint::new(&font, 18.0, Color::WHITE).outline(TextOutline::new(1.5, Color::BLACK));
```

- The outline reaches `width` beyond the glyphs' edges, drawn behind them so
  the letters keep their shape. A translucent color is composited once over
  the whole line, so overlapping strokes don't darken.
- The shadow is the glyphs (and their outline) again, `offset` away, under
  everything. `blur` softens it: three stroked layers, each wider and fainter,
  rather than a true Gaussian blur, which is cheap and close at the few
  pixels text shadows use. Images in rich text cast no shadow.
- On a container, both apply to the text inside that has none of its own.
- Both come from the glyphs' outlines, so they draw the same on the CPU and
  the GPU, where each is cached per glyph, size, color and width like the
  glyphs themselves. `Scene::outline_layout` and `Scene::shadow_layout` draw
  them for a `TextLayout` of your own (call them before `fill_layout`).

## Trying it

`cargo run --example fontdemo` shows the `monospace` family in four styles and every
decoration; `--family "Name"` picks another family, `--list` prints the
installed families, and `--check` renders off screen and checks the result (CI
runs it on X11, Windows and macOS, and screenshots the window on X11).

`fontdemo --scripts` checks text in other scripts the way an app draws it,
through `Font::system_default()` and the system's fallbacks, off screen. A
greeting in each of 23 scripts (Arabic, Hebrew, Greek, Cyrillic, Armenian,
Georgian, Ethiopic, Devanagari, Bengali, Gurmukhi, Gujarati, Tamil, Telugu,
Kannada, Malayalam, Sinhala, Thai, Lao, Khmer, Myanmar, Japanese, Chinese,
Korean) must draw every letter as a glyph, not the missing box, with no
dotted circle (what a font draws for a mark it found no letter to sit on),
and the log names the family each letter came from. Through the `cjk` family
and through the default font, full-width punctuation must measure one em,
each character of `の「常時」と、V。シ：9` must move the caret on by about an
em and be inked inside its own advance, `接続しました。接続しました。` must wrap
at 60 px into lines that fit, none starting with `。`, and U+200B must take
no width. Thai and Lao vowels and tone marks must take no room and sit on
their consonant, a tone mark above an upper vowel; a Thai line must break at
U+200B; `مرحبا` must join. Whether an Indic, Khmer or Myanmar cluster is
shaped as a reference shaper shapes it isn't checked: `--scripts-png PATH`
saves a picture of it all to look at. `--scripts-require all`, `none` or a
list of the scripts' names says which must pass: by default all of them on
Windows and macOS, which ship a font for each, and none elsewhere, where a
script no font has is skipped and one that has a font is checked and
reported. CI runs it on Windows and macOS requiring every script, and on X11
requiring the ones that job's fonts cover (Arabic, Hebrew, Greek, Cyrillic,
Armenian and Georgian from Liberation Sans and DejaVu Sans; Japanese,
Chinese and Korean from Noto Sans CJK). All three steps block the build.

## Ligatures and color glyphs

Text is shaped with the OpenType features other toolkits turn on by default:
`ccmp`, `locl`, `liga`, `clig`, `rlig`, `rclt`, `calt`, kerning and mark
positioning, and the substitutions complex scripts need. Discretionary
(`dlig`), historical (`hlig`) and stylistic forms stay off, so Roboto doesn't
join every "st".

Before its glyphs are looked up, each run is normalized for the font that
draws it, as HarfBuzz normalizes (`src/render/normalize.rs`). A letter and
the combining marks after it are decomposed as far as the font has the
parts, the marks put in the order of their combining classes (HarfBuzz's
own for Hebrew, Arabic, Telugu, Thai and Tibetan: Hebrew's SHIN DOT before
its vowel and DAGESH before SHEVA, Arabic's SHADDA before its vowel), and
composed again where the font has the composed letter. So `e` U+0301, as
macOS gives file names and some input methods type, is drawn with the
font's `é`, and `e` U+0302 U+0323 with its `ệ`; in a font whose `GPOS`
places no Hebrew marks (Liberation Sans and Serif) a pointed letter is
drawn with its presentation form (`שׁ` as U+FB2A), which Unicode leaves out
of composition. The marks a letter's decomposition brings in are ordered
and composed too, in text that has no other mark, as HarfBuzz 15.2 does
(8.3 left them as they came): `ờ` in a font that lacks it and `ơ` (Avenir)
is drawn as `ò` and a horn, the grave composing past the horn, whose class
is lower. The vowel signs of the Indic scripts, Khmer and Sinhala
written in two parts are split into the parts the font has (`ো` as
`ে` `া`, `ෝ` as `ෙ` `ා` `්`), and not joined again. Hangul is prepared as
HarfBuzz's Hangul shaper prepares it: conjoining jamo (ᄀ ᅡ ᆨ) are composed
into their syllable (각) where the font has it, and a syllable no face has
is drawn as its jamo; a tone mark (U+302E, U+302F) goes before the syllable
it follows, where it is drawn, unless its glyph has no advance, and on a
dotted circle where no syllable comes before it; marks after a syllable
are put in order and composed with nothing. Each letter is
normalized for the face of the chain that draws it: a precomposed letter
with no mark after it is drawn whole by the first face that has it, and
decomposed only where no face has it but one has its parts (`ř` in Noto
Sans CJK, as `r` and a caron). A font shaped with `morx` is normalized as
HarfBuzz normalizes it, as Latin, whatever the script (no jamo composed, no
vowel sign split, no Hebrew presentation form): its `morx` forms the rest,
a pointed Hebrew letter among it. Unicode 17's canonical
mappings and combining classes are tables of stipple's own
(`src/render/normalize_tables.rs`), checked against `intl`'s in a unit
test: `intl`'s normalization keeps its pairwise mappings to whole-string
NFD and NFC, and brings its compatibility mappings along.

The substitutions are applied in HarfBuzz's order, every lookup of a feature
whatever its type, under the run's script (`src/render/shaping.rs`): `ccmp`
and `locl`; the ligatures of the positional features of Hangul jamo
and the like (`half`, `blwf`, `rphf` …, which the chain's own pass
applies at their positions); the presentation forms (`pres`,
`abvs`, `blws`, `psts`, `haln`); then `rlig`, `rclt`, `calt`, `liga`, `clig`
and Arabic's `mset`, in the same call to the lookup engine as the
positioning, so that a mark between the parts of a ligature formed there
goes on the part it follows (the shadda of اللَّه in Noto Naskh Arabic, whose
ligature is `liga`'s). Apple's Khmer, Lao and Sinhala fonts pick the form a
vowel sign takes on its consonant with contextual lookups under `clig` and
`liga` (their `cmap` glyph for the sign is drawn on a dotted circle), and
`.SF Arabic` places its dots that way. Some scripts get more:

- The joining scripts (those HarfBuzz joins: Arabic, Syriac, N'Ko,
  Mongolian, Phags-pa, Mandaic, Manichaean, Psalter Pahlavi, Adlam, Hanifi
  Rohingya, Sogdian, Old Uyghur, Chorasmian) are mapped to glyphs by
  stipple, not the chain. Each letter's form comes from its Unicode
  `Joining_Type` and `Joining_Group` (Unicode 17's, through `intl`), worked
  out with HarfBuzz's state machine (`src/render/joining.rs`): marks skipped,
  a ZWJ joining on both sides, a ZWNJ on neither, Syriac's ALAPH taking
  `fin2`, `fin3` and `med2`, Mongolian's variation selectors their letter's
  form. The font's `isol`, `fina`, `fin2`, `fin3`, `medi`, `med2` and `init`
  then act each on the glyphs of its form alone, in HarfBuzz's stages: for
  Arabic and Syriac each form on its own after `ccmp` and `locl`, then
  `rlig`, then `calt` (with `rlig` for Syriac), then the rest; for the
  others the four forms together. Persian and Urdu letters with no
  Presentation Forms-B character (`ی` `پ` `چ` `گ` `ک` `ہ` `ے` …) join like
  any other. A joiner or other default-ignorable character no lookup changed
  is drawn as the font's space with no advance (below). Arabic
  in a font with none of those features is joined through the Presentation
  Forms-B characters, as HarfBuzz falls back to. A font with Apple's `morx`
  (Geeza Pro, Al Bayan, Damascus …) joins the letters itself (below).
- Which shaper a run of the Indic scripts, Khmer, Myanmar or the Universal
  Shaping Engine's scripts (below) goes through is decided per font, as
  HarfBuzz decides it, from the script tags the font's `GSUB` lists: one
  that lists the script under the default script or Latin (Myanmar under
  `mymr` too; Noto Sans Tai Tham, Zanabazar Square) gets HarfBuzz's default
  shaper, its characters as they come, its default features alone; one
  that lists an Indic script under Microsoft's `dev3`, `bng3` … the
  Universal Shaping Engine; Khmer always its own. The text is normalized
  for the shaper each font gets, and a run whose letters fonts of other
  shapers draw is cut where they change.
- The nine Indic scripts (Devanagari, Bengali, Gurmukhi, Gujarati, Oriya,
  Tamil, Telugu, Kannada, Malayalam) are mapped to glyphs by stipple too,
  and shaped as HarfBuzz's Indic shaper shapes them (`src/render/indic.rs`):
  a dotted circle before a vowel sign that would look like another vowel
  with the vowel before it (`अा`, `ఒౌ`: HarfBuzz's table, its 99 pairs of 16
  scripts and Devanagari's RA, VIRAMA, I, before the text is normalized,
  `src/render/vowels.rs`) and before a vowel sign with no consonant (after
  a DOT REPH), the text cut into syllables by HarfBuzz's grammar with each
  character's category and position (Unicode's Indic syllabic and
  positional categories, with HarfBuzz's overrides of them), the
  base consonant found from the end (one the font gives a below- or
  post-base form, asked of its `blwf`, `vatu`, `pstf` and `pref`, is not
  one), a vowel sign drawn before its consonant (`ि`, `ে`, `െ`) moved before
  the syllable and the others after the base, in each script's place for
  them, the reph (RA VIRAMA; Telugu's with a ZWJ; Malayalam's DOT REPH)
  masked for `rphf`, `half`, `blwf`, `abvf`, `pstf` and `pref` masked to
  their positions and applied one at a time, each syllable on its own (a
  VIRAMA ending one forms no RA below with the RA starting the next), each
  script's lookups alone
  (Noto Sans Malayalam's `mlm2` forms no സ്ക, which its old `mlym` lookups
  do). Then a vowel sign drawn before the base goes back after the VIRAMA
  the font left visible before it (after the half forms), the reph moves
  where its script draws it (after the consonant it is drawn over in
  Devanagari's कर्म, after the main consonant in Malayalam, after the
  consonants below the base in Bengali), and the presentation forms (each
  syllable on its own) and default ligatures are applied last (not
  `liga`, which HarfBuzz leaves off for these scripts), `init` on a vowel
  sign drawn first at the start of a word (Bengali's `কোথায়`): after what is
  no letter or mark, the glyph the syllable before ends with once
  reordered, as HarfBuzz tells it, so after the dotted circle a vowel sign
  with no consonant is drawn before too (`েকে`; stipple looked at the
  character, the vowel sign). A font with `morx` (Malayalam MN, Devanagari MT,
  the Sangam MN and MN faces) puts the syllables in order itself (below).
- Khmer is mapped to glyphs by stipple and shaped as HarfBuzz's Khmer
  shaper shapes it (`src/render/khmer.rs`): cut into syllables by its
  grammar, a COENG RO (the subscript RO, drawn before its consonant) and a
  vowel sign drawn before the consonant moved to the syllable's start
  before any lookup; then `locl`, `ccmp` and the positional features
  together, each syllable on its own (`pref` on the COENG RO alone, `blwf`,
  `abvf` and `pstf` on all
  but the syllable's first character, `cfar` after a COENG RO); then the
  presentation forms with the default ligatures, but `liga`. HarfBuzz
  15.2 moves only one COENG RO, and only the first or second coeng of the
  syllable (`ក្ក្ក្រ`, `ក្រ្រ`); stipple moves them as 8.3 does, which
  moves those too.
- Myanmar is mapped to glyphs by stipple and shaped as HarfBuzz's Myanmar
  shaper shapes it (`src/render/myanmar.rs`): cut into syllables by its
  grammar over each character's category (HarfBuzz's, of Myanmar's
  letters and signs and the digits, joiners and selectors a run of it
  holds); `locl` and `ccmp`, each syllable on its own; a dotted circle
  before a sign with no consonant to sit on (`ါ`, a kinzi with no
  consonant after it, a medial after the medial RA); then each syllable
  put in the order Microsoft's rules give: the vowel signs drawn before
  the consonant (E, SHAN E) first, the last written first, then the
  medial RA, the consonant, a kinzi written before it, and an anusvara
  or AI written after a vowel sign below before that sign (`ကုံ`); then
  `rphf`, `pref`, `blwf` and `pstf`, one at a time, each syllable on its
  own (a kinzi's VIRAMA stacks no consonant of the next); then the
  presentation forms with the default ligatures, `liga` among them.
  HarfBuzz 8.3 ends a syllable at a Pwo tone after a visarga (`ကၢးၣ`),
  which 15.2 takes in it, takes the superscript digits (`²`) for
  visargas, and leaves `ဦ` (U+1026) in its parts in text with no mark,
  which 15.2 composes again; stipple does as 15.2. Not done: a
  default-ignorable character in a substitution's context (a variation
  selector, a ZWNJ), which HarfBuzz steps over and `oxideav-ttf` doesn't;
  and HarfBuzz's refusal to match a context from a consonant a ligature
  was formed over to the marks after it (Noto Sans Myanmar's medial RA
  and WA over `ꧠ`, then an anusvara and `ါ`, which it then doesn't
  space).
- The scripts of HarfBuzz's Universal Shaping Engine (Tibetan, Sinhala,
  Balinese, Javanese, Sundanese, Buginese, Batak, Cham, Chakma, Lepcha,
  Limbu, Brahmi, Kaithi, Khojki, Newa, Modi, Grantha, Tirhuta and the
  other Brahmic scripts of its list, and the joining scripts above but
  Arabic and Syriac) are mapped to glyphs by stipple and shaped as that
  engine shapes them (`src/render/universal.rs`): cut into syllables by
  its grammar over each character's category (HarfBuzz's table, kept as
  1019 ranges, the Indic scripts' among them), a dotted circle put in a
  syllable with no base and between a vowel and a vowel sign that would
  look like another vowel (above); `locl`,
  `ccmp`, `nukt`, `akhn`, then `rphf` on a syllable's first glyphs,
  `pref`, and the other basic features, each syllable on its own; then
  the repha `rphf` formed moved after the base (Kaithi's 𑂩𑂹𑂧), what is
  drawn before the base (Balinese `ᬓᬾ`'s vowel sign, Lepcha's NYIN-DO,
  `pref`'s forms) moved to the syllable's start or after a virama left
  visible, and the joining forms and presentation forms applied. So are
  the Indic scripts in a font with `dev3`-style tags. Not done: joiners in
  a substitution's context: HarfBuzz steps over a ZWJ or ZWNJ
  there, the lookup engine, `oxideav-ttf`, doesn't (positioning steps over
  them, below). HarfBuzz 8.3 shaped the scripts new in Unicode 16 and
  17 with its default shaper, and took a space for a syllable's base.
- A syllable of more than 64 characters, in the Indic scripts, Khmer,
  Myanmar and the Universal Shaping Engine's scripts, is shaped as HarfBuzz
  15.2 shapes it (`pieces` in `src/render/shaping.rs`): cut into pieces of
  64 characters and one of the rest, each a syllable of the syllable's kind,
  so that each piece of one with no base gets a dotted circle of its own, is
  reordered on its own, and the features applied per syllable act within it;
  a piece its dotted circle (or a lookup) made longer than 64 glyphs is
  reordered in two, as HarfBuzz walks it. HarfBuzz 8.3 shapes the syllable
  whole (14.3 to 15.1 reorder it in pieces but cut nothing), so the corpus,
  which CI checks against 8.3, holds no such syllable: the unit tests beside
  each shaper hold 15.2's answers, and 1,911 strings of 17 Noto fonts (each
  kind of syllable 1 to 200 times as long) match hb-shape 15.2, but for the
  Khmer ones with a COENG RO 15.2 doesn't move (above). HarfBuzz added the
  limit in 14.3 because an unbounded syllable made its reordering take the
  square of its length; so did stipple's: a run of `shapecheck` on a Myanmar
  syllable of 10,000 characters (KA, 2,500 stacked KAs, 5,000 vowel signs E)
  took 54 ms and takes 6 (hb-shape 7), a Khmer one of 5,000 stacked KAs 58
  and 9, a Devanagari one of 5,000 vowel signs I and viramas 38 and 7. What
  still takes the square of the length is thousands of marks on one base, in
  any script (Latin's too, 0.2 s for 10,000 acutes on an `a`): `oxideav-ttf`
  looks for each mark's base back over every mark before it. The Universal
  Shaping Engine's syllables are matched however long (they were cut at 63
  characters). Something both HarfBuzz versions do came with it: a syllable
  with no base gets no dotted circle where it is numbered as the last that
  got one (HarfBuzz numbers the syllables 1 to 15 and round again: 15
  syllables on, or as a long syllable's first piece). A cluster with no base
  that starts with RA and VIRAMA (`र्ि`) is shaped whole, its dotted circle
  at its start, where stipple cut the circle off it.
- A font with Apple's `morx` table is shaped with it and not its `GSUB`,
  whatever else it has, as HarfBuzz and Core Text shape it
  (`src/render/morx.rs`): its characters are mapped to glyphs as they come,
  whatever the script, with none of the joining, reordering or SARA AM
  splitting above (HarfBuzz's "dumber" shaper for such fonts), and the
  chains' default subtables do the rest. All five kinds are read
  (rearrangement, contextual, ligature, noncontextual, insertion), each run
  in layout order, left to right, or in logical order where it says so,
  and backwards where it says that: Apple's right-to-left fonts (Geeza Pro,
  Raanana) mark theirs backwards, which in right-to-left text is the
  logical order. A joiner's glyph is drawn as the font's space with no
  advance.

Glyphs are positioned a run of one script at a time, with that script's
`kern`, `mark`, `mkmk`, `curs`, `dist`, `abvm` and `blwm` lookups, through
`oxideav-ttf`'s lookup engine (kerning from the `kern` table where `GPOS`
has none, in Microsoft's format or in Apple's, or from Apple's `kerx`,
below):

- The widths a font offers as alternates stay off. A CJK font's full-width
  punctuation (`。` `、` `「` `」` `：` `（` `）`) takes its em and an opening
  bracket is drawn in it: the half-width, proportional and vertical forms
  (`halt`, `palt`, `vhal`, `vpal`) are for an app to ask for, and can't be
  asked for yet.
- A combining mark sits on its base, and a second mark on the first, in
  left-to-right text as in Arabic and Hebrew: Thai and Lao vowels and tone
  marks, Latin accents a font has no composed letter for, Khmer and Myanmar
  signs. A mark takes no room, but where HarfBuzz leaves marks theirs: in a
  run `kerx` kerns, or a `kern` table with a state machine (Geeza Pro), and
  in the Indic scripts, Khmer and Hangul shaped by their own shapers. The
  Universal Shaping Engine's scripts (Sinhala's, an Indic script's in a
  font it shapes) and Myanmar lose it before
  positioning, as HarfBuzz's shapers for them do, so a lookup can give it
  back (Cham's and Siddham's vowel signs):
  such a run is positioned in a copy of the face's tables whose marks have
  no advance. The others lose it after. A
  mark stacks on a mark alone: the anchors a mark-to-mark lookup has for a
  glyph that isn't a mark (by the font's `GDEF`, or its characters, below)
  are left out of the copy of `GPOS` shaping keeps, as HarfBuzz stacks a
  mark only on a mark (Liberation Sans classes its combining accents as
  letters, and the acute of x̄́ went onto the macron's anchor, where
  HarfBuzz leaves it as it is drawn). A ligature of a letter and the marks
  after it is a letter, as HarfBuzz takes it: a mark after it stacks on the
  marks it stepped over (a Grantha vowel sign on its AU length mark). Not
  done: HarfBuzz 15.2 puts a mark stacked on a mark that a later lookup
  moves where that mark was when stacked (8.3, and stipple, where it ends
  up); and `oxideav-ttf` takes the advance of a mark a cursive lookup steps
  over off the advance before it (Noto Sans Kannada's vowel signs), which
  HarfBuzz doesn't.
- A default-ignorable character (a ZWJ or ZWNJ, a variation selector, a
  direction mark, a zero-width space, a word joiner; HarfBuzz's list, which
  leaves out the Hangul fillers) whose glyph no substitution changed is
  drawn as the font's space with no advance, as HarfBuzz draws it (as its
  own glyph in a font with no space, keeping a glyph per character for the
  caret), and positioning steps over it: a mark after one goes on the
  letter before it, the letters either side of one are kerned. But for a
  ZWJ, which HarfBuzz's `mark` and `mkmk` lookups see. A soft hyphen is
  drawn the same way, but the letters either side of it aren't kerned: the
  layout draws the hyphen of a line that breaks there after them. HarfBuzz
  8.3 doesn't step over a CGJ that keeps two marks in order, nor other
  hidden characters (Mongolian free variation selectors, tags); 15.2, and
  stipple, do.
- A font whose `GDEF` classes no glyph (Apple's SF fonts, New York, Avenir
  Next, Hiragino), or that has no `GDEF` (Helvetica, Times, Geneva, Lucida
  Grande, Menlo, SF Mono …), has its glyphs classed by the characters its
  `cmap` maps to them, as HarfBuzz classes them for such a font
  (`src/render/marks.rs`): the glyph of a nonspacing mark is a mark (but
  that of a default-ignorable one, a variation selector or the COMBINING
  GRAPHEME JOINER), any other a base, and a glyph only a substitution gives
  has the class of what it takes the place of (a `ccmp` variant of an
  accent is a mark; a ligature of letters a ligature, of marks a mark, of a
  letter and its marks a base). The classes go into the copy of the font's
  tables shaping keeps, as a `GDEF` glyph class table, worked out once per
  face (0.1 ms for SF NS, 0.3 ms for Hiragino Sans W3): a lookup that skips
  marks skips them, so SF NS kerns `Ἐν` across its breathing, and a mark
  takes no room. A glyph the `cmap` gives both a mark and another
  character is a base, so that the spacing character keeps its room
  (Hiragino's acute serves U+0301 and U+00B4, its low line U+0332 and
  U+005F); HarfBuzz classes by character, and gives U+0301 none there. So
  is a font shaped with `morx` (Damascus), as HarfBuzz classes it. The
  kerning of `kerx` and of Apple's `kern` skips only the marks of a font
  that classes them itself (below).
- In a font with no `GPOS`, no `kerx` and no cross-stream `kern` (Georgia,
  Geneva, Helvetica, Times, Lucida Grande, Menlo, Monaco, SF Mono,
  Palatino, Baskerville, Optima …), the marks after a letter in
  left-to-right text are placed as HarfBuzz places them where nothing in
  the font does (`_hb_ot_shape_fallback_mark_position`): by their combining
  class, centered over or under the letter's advance, or at its left or
  right edge (a double accent over the end of the letter), a sixteenth of
  an em above the top of its box (moved down by half only where the mark
  is drawn higher than that) or below its bottom, each mark of a class on
  the one before. On a ligature a mark goes over the part it follows (the
  last for a mark after the ligature), the ligature's advance cut into as
  many parts. The boxes are those of the `glyf` headers, read once per
  face, or of the CFF outlines, a letter's the first time a mark is placed
  on it. A mark that loses its advance and isn't placed moves back by it,
  as HarfBuzz moves one in a font with neither `GPOS` nor `morx`. A
  default-ignorable character between a letter and its marks is stepped
  over, as HarfBuzz 15.2 steps over it (8.3 put the marks after a ZWJ or
  ZWNJ on its box). Not in
  Thai, Lao and Khmer (in Hangul, as in HarfBuzz since 12.2; 8.3 leaves
  them), nor the Indic scripts, Myanmar and the Universal Shaping Engine's
  in a font with substitutions of their own,
  whose marks HarfBuzz's shapers for them don't place; and not in
  right-to-left text, where Core Text leaves the points and vowels of
  Apple's Hebrew and Arabic fonts without `GPOS` (Raanana, New Peninim,
  Corsiva Hebrew, Al Bayan, Damascus, Nadeem …) where they are drawn, and
  HarfBuzz places them. Core Text places the marks of left-to-right text
  in such fonts centered as HarfBuzz does, further from the letter (see
  [Limits](#limits)).
- A font's `ccmp` and `calt` are the ones it lists for the run's script, so
  a Thai font's lower tone mark over a consonant alone, and its narrower one
  beside a tall consonant, are chosen. Thai SARA AM (`ำ`) and Lao AM are
  shaped as the ring and the vowel they stand for, the ring before the tone
  mark, so the tone mark stacks on the ring (not in a font with `morx`,
  whose tables do it).
- A font with Apple's `trak` table and a `STAT` table (the SF fonts, New
  York) is tracked as Core Text and HarfBuzz track it: each grapheme's
  first glyph is widened by the table's tracking at the text's size, taken
  in points (a layout pixel is a point on macOS and iOS), at the normal
  track and interpolated between the sizes the table lists (SF NS: +82
  units of 2048 at 6 pt, 0 at 12, -52 at 17). A mark is part of its
  letter's grapheme, and moves with a widened base in left-to-right text,
  as HarfBuzz places it. HarfBuzz leaves a font without `STAT` untracked
  (Hiragino's interface faces, Hoefler Text, Apple Color Emoji), and so
  does stipple.
- A font that keeps its kerning in Apple's `kerx` table, or in the `kern`
  table as Apple defines it (version 1.0, which `oxideav-ttf` doesn't
  decode), is kerned from it (`src/render/kerx.rs`), each table read once
  per face. `kerx` kerns where HarfBuzz reads it: in place of `GPOS` and
  `kern` in a font whose `GSUB` doesn't shape it (Helvetica Neue's bold,
  italic, light, condensed and ultralight italic faces, Helvetica Light,
  Malayalam MN, and the fonts with `morx` and `GSUB`: Apple's Indic MN and
  Sangam MN faces, Myanmar MN, Arial Hebrew), and alongside `GPOS` where
  the font's `GPOS` has no `kern` feature for the run's script (Hiragino
  Sans W8's interface face). Apple's `kern` (Helvetica but its light faces,
  Times, Optima, Baskerville, Didot, Gill Sans, Hoefler Text, American
  Typewriter, Zapfino, Baghdad, Geeza Pro, Apple Chancery, Skia) kerns as a
  `kern` table does, where `GPOS` has no `kern` feature and `kerx` doesn't
  kern. Every format of both is read, as HarfBuzz reads it: pairs (0),
  class pairs (`kerx` 2 and 6, `kern` 2 and 3), the state machines that
  kern the glyphs they push (1: Geeza Pro, Farisi and Waseem in `kern`,
  whose cross-stream ones raise a word's letters, each shift carried on to
  the letters after it; Kannada MN and Arial Hebrew in `kerx`), and those
  that attach a glyph to a marked one where their anchor points meet
  (`kerx` 4, with the `ankr` table: the vowel signs and reph of the Indic
  MN faces). The state machines see the glyphs a `morx` ligature took
  where they were, as HarfBuzz keeps them. Left out: vertical and
  variation subtables, a pair subtable marked backwards or cross-stream
  (HarfBuzz skips those too), format 4's control-point actions, which
  need the outlines (no font here has them), and where `GPOS` positions
  the run too, the state machines and cross-stream subtables. A pair is
  looked up in the order its glyphs are drawn, a mark between them skipped
  where the font's own `GDEF` calls it one, and a default-ignorable
  character always (the state machines see it), and its value goes to the
  advance before the second glyph, as Core Text puts it (HarfBuzz splits it
  between the two: each glyph lands in the same place). In a font that
  classes no glyph, Core Text kerns the pairs a mark is in and none across
  one (Malayalam MN's vowel signs; Helvetica's V́A isn't kerned), where
  HarfBuzz skips the marks it classes by their characters: stipple kerns
  as Core Text there. Helvetica Neue's faces with both tables were kerned
  from `kern`, whose pairs in the italic, bold italic and light faces
  include some Core Text and HarfBuzz don't apply (`.?`, `ď` `ľ` `ť`
  before some letters).

When positioning moved to `oxideav-ttf`'s engine it was checked on Linux
against HarfBuzz (`hb-shape`), string by string in font units: where both
pick the same glyphs the positions are the same, in 94 of 116 strings over
22 fonts (Latin, Greek, Cyrillic, Hebrew without points,
Thai, Lao, Khmer, Bengali, Japanese, Korean, emoji; DejaVu, Liberation,
Noto, Noto Sans CJK JP, the TLWG Thai fonts). The other 22 differ in which
glyphs are picked, not where they go: a letter and its accent aren't
composed into the font's one glyph, Arabic joins through presentation forms,
Hebrew points aren't reordered, some Devanagari, Tamil and Myanmar clusters.
Unit tests build fonts with these tables by hand, and measure the system's
CJK and Thai fonts where there are any. Not run on Windows, beyond those
unit tests on the CI that has them.

On macOS 26, against `hb-shape` 15.2 in font units at 17 pt (`--font-ptem`,
so that both track the SF fonts alike), 94 strings in 22 scripts and
languages (#110's greetings and more words of each: Latin with kerning,
Arabic with harakat and LAM ALEF, Persian with a ZWNJ, Urdu, Syriac, N'Ko,
Mongolian, Adlam, Hanifi Rohingya, Manichaean, Telugu and Kannada vowel
signs, conjuncts and reph, Hebrew with points, Thai, Lao, Khmer,
Devanagari, Bengali, Tamil, Sinhala, Myanmar, Japanese): in the families
Core Text falls back to for each script (and Apple's other Telugu and
Kannada fonts), 152 of 175 shapings are HarfBuzz's, 32 before these
changes; in the Noto fonts of the Android 15 emulator (35 files, the UI
faces among them, pulled from a read-only instance), 197 of 198, 72 before.
What still differs: Helvetica Neue's kerning (3), taken then for `kerx`'s
(its regular face has none): HarfBuzz splits a pair's kerning between the
two glyphs, half on the first's advance and half moving the second, where
stipple, as Core Text, puts it on the first's advance, which a comparison
glyph by glyph counts as a difference though each glyph lands in the same
place (see below);
Kannada Sangam MN and Kannada MN (9 each), Lao Sangam MN and Khmer Sangam
MN (1 each), which have both `morx` and `GSUB`: HarfBuzz shapes them with
`morx`, stipple shaped them with `GSUB` (with `morx` since, below), and the
two gave different glyphs (an empty glyph after a Kannada vowel sign, a
vowel's variant); and in Noto Sans Hebrew a point not composed. The SF
fonts with a `trak` table (SF NS, New York, SF Hebrew, Armenian,
Georgian, the SF India faces) were also checked
at 11, 12, 13, 17, 22 and 40 pt: all 168 shapings are HarfBuzz's (162
before accents written apart were composed). Text with combining marks
written apart (Latin with one or two accents, Vietnamese, Greek with
breathings and accents, Cyrillic, Hebrew with points and with METEG, and
conjoining jamo: 27 strings) in 21 of Apple's fonts at 17 pt (SF NS and
its italic, New York, Georgia, Arial, Verdana, Times New Roman, Helvetica
Neue, Helvetica, Times, Geneva, Lucida Grande, Avenir Next, SF Hebrew and
its rounded face, Raanana, New Peninim, Corsiva Hebrew, Apple SD Gothic
Neo, AppleGothic): 123 of 176 shapings are HarfBuzz's, 36 before. The
glyphs are HarfBuzz's in all but 17, Hebrew in the `morx`-only fonts,
whose ligatures stipple's `morx` didn't form then (it does since, below);
the other 36 differed then
in where marks go in fonts whose `GPOS` places none, and in kerning (for
the marks of such fonts since, see below). The nine Indic scripts and
Khmer (62 strings: #110's greetings and more words of each, conjuncts,
reph, vowel signs drawn
before their consonant and in two parts, Malayalam's chillus and DOT REPH,
Khmer's subscripts and two-part vowels) in 49 fonts at 17 pt: the SF India
faces, Kohinoor's, ITF Devanagari, Shree Devanagari 714, Apple's Sangam MN
and MN faces and MT faces, Noto Sans Kannada and Oriya, Khmer Sangam MN
and Khmer MN, and the Noto faces of Ubuntu 24.04: 307 of 328 shapings are
HarfBuzz's, 183 before, no font matching fewer (the SF India faces all of
theirs, 53 of 53). What differed was in fonts with `morx`, which HarfBuzz
shapes with it (and stipple since, below): an empty glyph after a vowel
sign in Kannada Sangam MN, Kannada MN, Khmer Sangam MN and Khmer MN
(whose pre-base vowels also take
other forms), a vowel's part `morx` inserts and `kerx` kerning in Malayalam
MN and Malayalam Sangam MN, Tamil MN's kerning. Burmese words
in Noto Sans Myanmar (23 of 23), Sinhala in Sinhala Sangam MN and Sinhala
MN (8 of 8), Tamil and Malayalam two-part vowels in the SF faces were
checked as HarfBuzz's at d02b25f, and so was Tibetan in Kokonor, a
`morx`-only font; Myanmar Sangam MN differed in 5 of 23 (a medial's width
variant). Geeza Pro, `morx`-only too, didn't join Arabic as HarfBuzz does
(0 of 4; it does since, below).
Kerning from `kerx` and Apple's `kern` was checked on macOS 26 against
Core Text (each glyph's position in a `CTLine`, at the font's units per
em) and `hb-shape` 15.2, the position of each glyph and the run's width
to within a unit: 13 Latin strings (AVATAR, Tokyo, WAVE, To, Ty, LT, y.,
f(, AT&T, two sentences, `.?`, a Slovak line) in 70 faces of Helvetica
Neue, Helvetica, Times, Optima, Baskerville, Didot, Gill Sans, Hoefler
Text, American Typewriter, Zapfino, Apple Chancery, Papyrus, Skia,
Avenir, Avenir Next, Geneva, Lucida Grande, Menlo, Courier and Hiragino
Sans W8: 878 of 910 shapings are Core Text's, 471 before; 879
HarfBuzz's, 473 before (the two agree in 885). Helvetica Neue's italic,
bold italic and light faces 12 -> 13 of 13, its other eleven 13 of 13
before and after; Helvetica's six faces and Times's four 3 -> 13 each;
Hiragino Sans W8's interface face 2 -> 12. What differs: the Slovak line
in fonts that lack a letter of it (Core Text and HarfBuzz don't shape it
alike either), Apple Chancery and Skia, whose `kern` is of formats 2 and
3. Eight Malayalam words in Malayalam MN and Malayalam Sangam MN, regular
and bold: 7 of 8 are Core Text's in each (2 before), 4 HarfBuzz's (3
before): HarfBuzz doesn't kern the vowel sign U or the VA formed with a
virama, which it takes for marks in a font without `GDEF`, and Core Text
does. Six Arabic words in Baghdad: 4 of 6 (3 before). The fonts with
`kerx`, `GSUB` and `morx` (128 strings in Apple's Indic and Myanmar MN and
Sangam MN faces and Arial Hebrew) and 20 strings in each of 17 fonts
kerned by `GPOS` or Microsoft's `kern`, or not kerned (the SF fonts, New
York, Times New Roman, Arial, Verdana, Palatino, Georgia, Geeza Pro …)
shape as before, and the bench's text rows take as long.

Apple's AAT tables as stipple reads them now (`morx` for any font that has
it, all its subtables in layout order; `kern` formats 0 to 3 and `kerx`
formats 0, 1, 2, 4 and 6) were checked on macOS 26 with `shapecheck`
against `hb-shape` 15.2 and Core Text (a `CTLine` per string, at the
font's units per em): 820 strings (Arabic with harakat and LAM ALEF,
Persian and Urdu, pointed Hebrew, Latin kerning and ligatures, Thai, Lao,
Khmer, Myanmar, Sinhala, Tibetan, the Indic scripts, CJK, Armenian) in
110 faces with `morx`, `kerx` or Apple's `kern`, by where each glyph lands
and the run's width. 674 shapings are HarfBuzz's, 507 before, and none of
the 717 both draw with the font alone differs in its glyphs (182 before);
the 43 left are HarfBuzz's fallback placing of the points and vowels of
Apple's right-to-left fonts, which Core Text leaves where they are drawn,
as stipple does. 641 are Core Text's, 481 before. Geeza Pro 0 -> 12 of 12
HarfBuzz's, 10 Core Text's; Raanana, Corsiva Hebrew and New Peninim 9 of
9 Core Text's (6 or 7 before); Al Bayan, Baghdad, Nadeem, Waseem, Farisi,
Mishafi and the other Arabic fonts 7 to 10 of their strings HarfBuzz's (0
to 4 before); Apple Chancery, whose `kern` is of format 2, 1 -> 6 of 6 both's,
and Skia (format 3) 0 -> 6 of 6 HarfBuzz's (Core Text draws it at another
instance); the Thai, Lao, Khmer and Kannada MN fonts all of theirs.
Marks in fonts that class no glyph or have no `GPOS` were checked on macOS
26 against `hb-shape` 15.2 and Core Text, at the font's units per em
(`--font-ptem` the same, for the SF fonts' tracking): 17 strings (Latin
with an accent above, below, two stacked, a double breve and a tie, an
overlay, Vietnamese written composed, apart and stacked, IPA, Cyrillic
with stress marks and two accents, Greek with a macron and an acute, a
breathing in a kerned pair, an accent between V and A, an enclosing
circle, and two strings with no mark) in the 224 faces of
`/System/Library/Fonts` and its `Supplemental` folder that map ten or
more combining marks and whose `GDEF` classes no glyph or that have no
`GPOS`, which a scan of their tables picked out. 2568 of the 3808
shapings are HarfBuzz's glyph for glyph in font units, 1623 before; where
each glyph lands (pen and offset, kerning split between a pair or not)
and the run's width, 2782 are, 1798 before, and no string that matched
before differs now. Of the 1026 that differ, 714 have a mark the font
lacks, 220 are in Hiragino and AquaKana (accents a mark and a spacing
character share), 51 an accent between V and A that `kerx` or Apple's
`kern` kerns as Core Text does, 26 a Vietnamese letter the font lacks,
which HarfBuzz 15.2 decomposes and composes again (ờ as ò and a horn),
and 15 are in LastResort, in fonts with `morx` and `GSUB`, or in Apple
Chancery and Skia (`kern` formats stipple doesn't read). Core Text (each
glyph's position in a `CTLine`) draws 2442 of the shapings with the font
itself: where each glyph lands across, and the width, 1309 are Core
Text's (825 before, HarfBuzz's 1263); across and up, 798 (801 before,
HarfBuzz's 790), Core Text placing marks by a rule of its own (see
[Limits](#limits)). The three fewer are four of Georgia's faces'
молоко́, against one more in AppleMyungjo: Georgia's `cmap` gives U+0301,
U+0308 and U+030C its spacing accents, which its `GDEF` classes as
bases; Core Text draws them after the letter with their advance,
HarfBuzz and stipple on the letter. Hebrew and Arabic with and without
points and vowels (8 strings) in 22 of Apple's fonts without `GPOS`
(Geeza Pro, Al Bayan, Baghdad, Damascus, Nadeem, Raanana, New Peninim,
Corsiva Hebrew …): 56 of 88 shapings are Core Text's, 17 HarfBuzz's, as
before. Eight Malayalam words in Malayalam MN and Malayalam Sangam MN,
regular and bold: 32 of 32 Core Text's, as before. Drawn at 48 px with
the software renderer, x̄́, q̃, n̈, ə̃, ɛ̃, t̪, H̄̄, p̣ and V́A in Helvetica
have their marks on the letter and stacked, as Core Text draws them but
for the gap, where they overlapped each other or crossed the letter
before; in Georgia those it has the marks for, where its spacing accents
stood beside the letter before, as Core Text draws them still.
Unit tests build fonts by hand for the joining forms (FARSI YEH and KEHEH,
a ZWNJ, Syriac's ALAPH), a mark inside a ligature, tracking, Telugu and
Kannada vowel signs, accents and Hebrew points composed and ordered,
conjoining jamo, Bengali's `init` and Khmer's COENG RO, glyph classes made
from the characters (a kerning lookup skipping the accent between two
letters, and not where `GDEF` classes it), marks placed by fallback
(above, below, stacked, not with a `GPOS`) and a mark stacked on a mark
alone, each checked against `hb-shape`, classes with `morx` and `GSUB` as
without, no marks placed right to left; they check the classes of
substituted glyphs, the `GDEF` made or rewritten, the classes marks are
placed by and HarfBuzz's rule for when marks lose their room; they check
the normalization's tables against `intl`'s, the Indic reordering
(Devanagari's reph, a vowel sign drawn before after a visible VIRAMA,
Malayalam's DOT REPH) and the Khmer syllables on their own, and Apple's
Khmer, Lao, Sinhala, Myanmar, Kannada (Noto Sans Kannada), Telugu
(Kohinoor Telugu) and Devanagari (Kohinoor Devanagari) fonts where they
are installed, and the Thai mark test runs with `.ThonburiUI`.

On Android: drawn on the API 33 emulator, a Thai mark was stacked on the
marks of the letter before it (in ที่นี่ the vowel and tone mark of นี่ sat
over the ท). `oxideav-ttf` looks back for the mark to stack one on with
the lookup's own flags, and Noto Sans Thai's mark-to-mark lookup skips
bases, so the search went past the mark's own consonant. Stipple now
clears those flags in the copy of the font's tables it shapes with: the
search ends at the base, as HarfBuzz's does. Shaped on the host against
`hb-shape` with the fonts pulled from the API 33 and 35 emulators, the
Thai (Noto Sans Thai UI and Noto Sans Thai), Arabic, Hebrew, Bengali,
Tamil and Japanese lines `androiddemo` draws then get HarfBuzz's glyphs
and positions, and Devanagari's differs in one glyph (the short i's width
variant); API 30's Thai, Arabic, Hebrew and CJK fonts give the same. On
the API 24, 30, 33 and 35 emulators `androiddemo`'s self-test (above),
which checks Thai marks over their consonant and full-width punctuation
an em wide among the rest, passes, and the screenshots show it.

`examples/shapecheck` keeps that comparison as a check. `shapecheck FONT
TEXT` prints stipple's glyphs as `hb-shape --no-glyph-names --no-clusters`
prints HarfBuzz's (`--json` as its JSON, `--hb` both). `shapecheck --check`
shapes the strings of `examples/shapecheck/corpus.txt` (Latin with kerning,
ligatures and combining accents, Greek, Cyrillic, Arabic, Persian, Urdu,
Hebrew with and without points, Thai, Lao, Khmer, Myanmar, the nine Indic
scripts, Sinhala, Tibetan, Georgian, Armenian, Ethiopic, Japanese, Chinese,
Korean, emoji sequences) in the fonts Ubuntu's packages install (Noto's
families for each script, Noto Sans and Serif CJK, Noto Color Emoji,
DejaVu, Liberation), compares each with `hb-shape` glyph by glyph in font
units, positions to within one unit, and fails on a difference not listed,
with its reason, in `examples/shapecheck/known-differences.txt`, or on one
listed there that is gone. Run on macOS against hb-shape 15.2.0 with the
font files of Ubuntu 24.04's packages, all 250 of its strings (in 57 fonts)
match, 180 before Arabic-script joining, Telugu and Kannada were shaped
here (all of Noto Sans, Naskh, Kufi Arabic and Nastaliq Urdu's 30, and Noto
Sans and Serif Telugu and Kannada's 12, match now), 220 before text was
normalized (all of the Latin accents written apart, the Hebrew with points
and the conjoining jamo match now), 240 before the other Indic scripts and
Khmer were shaped here (Devanagari's reph and a conjunct, Bengali's `init`
form, a Malayalam conjunct, Khmer's subscript RO match now), 249 before a
mark stacked on a mark alone (an accent over x̄ in Liberation Sans matches
now); none is listed. CI runs it on Ubuntu 24.04 with `libharfbuzz-bin`'s
hb-shape (HarfBuzz 8.3; the CI workflow's `shapecheck` job, which blocks
the build), which gave the same answers as HarfBuzz 15.2 up to the accent
over x̄ (matched since, and not run against 8.3 here).

Emoji and other color glyphs draw in their own colors in every format the
system fonts use: `sbix` bitmaps (Apple Color Emoji: PNGs on macOS, Apple's
own LZFSE-compressed `emjc` on iOS, and `flip`, another glyph's bitmap
mirrored, for its people facing right), `CBDT` bitmaps (Noto Color Emoji),
and `COLR`/`CPAL` layers (Segoe UI Emoji, Twemoji), both version 0's flat
layers and version 1's paint graphs (gradients, transforms, composites;
Noto Color Emoji from Android 13). A version 1 glyph is clipped to its clip
box (its `ClipList` entry). Its sweep (conic) gradients, `PaintSweepGradient`
and `PaintVarSweepGradient`, follow the spec: the color line runs from the
start angle to the end angle (in the font, 180° to each 1.0 of an F2DOT14,
biased by one), counter-clockwise on the glyph's y-up grid, so
counter-clockwise on screen too; each ray from the center takes the color
of its angle (0° to 360° from the x axis), padded, repeated or reflected
past the line's ends as its extend mode says, and both ends on one ray
draw nothing unless padded. `oxideav-raster` draws no sweep from the
scene graph, so a sweep is an image of its colors in the pixels the glyph
is drawn into, clipped by the outlines around it. `oxideav-ttf` folds a
`PaintVarSweepGradient`'s deltas in at the font's instance, as it does
the other `PaintVar*` paints', so the variable form draws as the plain
one. A version 1 glyph's composites combine their two sides in each
of the spec's 28 modes, Porter-Duff's and the blend modes, as the W3C's
Compositing and Blending defines them: the source and the backdrop are each
drawn into a layer of their own, in the pixels the glyph is drawn into,
combined pixel by pixel, and drawn as an image. Where the scene graph does
the same, it does it instead, in vectors: clear, either side alone, either
side over the other, and a side kept inside the other (`SrcIn`, `DestIn`)
where the other is one alpha inside an outline or everywhere (a clip and an
opacity). Noto Color Emoji uses two modes. `SrcIn` keeps groups of shapes
inside a translucent fill, which draws them at 20% to 80% (📖's lines, 📰's
map; 34 emoji), and a gradient inside a flag. Soft light shades the flag
with that gradient, the wave's light and shadow (England's, Scotland's and
Wales's in Android's build, every flag in the build on GitHub). A bitmap
is resampled to the pixels it covers at the window's scale; a layered
glyph stays vector but for its composites' and sweeps' images. Layers in
the text's color take the color it is drawn in. Both are cached, so a
screen of emoji isn't rebuilt every frame. An outline (`TextOutline`) or a
shadow (`TextShadow`) of a color glyph takes its shape: a glyph of plain
outlines (version 0's layers; version 1 outlines each filled with a solid
or a linear or radial gradient, and no clip box) has each outline stroked
as text's are; one with composites, sweeps, a clip box or other clipped
fills has its silhouette, where any of its
layers inks (the alpha it is drawn with), grown by the outline's width all
round, as a round-joined stroke grows an outline, in the pass's color.
An `sbix` bitmap glyph has no outline or shadow.
An `sbix` glyph comes from the smallest strike at least as big as the
pixels per em it is drawn at that has it, else from the biggest that has
it, as Core Text picks (Apple Color Emoji lacks some glyphs in most of its
strikes), and is scaled from that strike's size. It is drawn where the
table puts it, on the baseline and an em wide; Core Text draws the
system's Apple Color Emoji otherwise (see [Limits](#limits)).

### Emoji sequences

Many emoji are several characters drawn as one glyph: a skin tone after a
hand (👍🏽), two regional indicators making a flag (🇯🇵), a keycap (1️⃣), people
and objects joined by zero-width joiners (👩🏽‍💻, 🏳️‍🌈), tag characters
(England's flag), a selector asking for the emoji form (❤️). Shaping finds
each sequence and tries it as a whole in the color fonts, in fallback
order. The first font that joins the sequence wins. This keeps the digit,
selector and enclosing mark of a keycap together in one font.

`font.has_emoji("🇯🇵")` checks whether an available color font can draw
the whole sequence. A font can have both letters but lack the flag.
This also distinguishes a supported tag flag from a plain black flag.
The check accepts one emoji at a time, including a single pictograph
with default emoji presentation. Like `has_glyph`, it can return
`false` while a system fallback loads.

- Noto Color Emoji and Segoe UI Emoji list their sequences in `GSUB`
  (ligatures, and for Segoe UI Emoji's couples, chained substitutions into
  layers drawn over each other); the sequence is matched with and without
  its selectors, as fonts list them either way. Ligature lookups apply one
  after the other over the whole run, as OpenType specifies, so a later one
  sees an earlier one's ligatures.
- Apple Color Emoji lists them in `morx`, Apple's own (AAT) substitution
  table, read by hand in `src/render/morx.rs`: rearrangement, contextual,
  ligature, noncontextual and insertion subtables, the chains' default
  features, for horizontal text. It is read for any font that has it, in
  place of `GSUB`.

Joiners and selectors left over when the font has no glyph for a sequence
are dropped, so an unknown ZWJ sequence shows as its emoji side by side.
A lone emoji drawn as an emoji by default (😀, not ☺ without its selector)
is also drawn from the color font, even when the text font has a
monochrome one.

When system fallbacks are enabled, a sequence the app's fonts cannot join
loads the system's `emoji` family. The web has none: a page hands the app
an emoji font as a fallback in `stipple.js`'s `font` list (see
[below](#checked-on-each-systems-font) for what shows without one). On
Windows, Segoe UI Emoji has the letters of a country code but lacks national
flags. If a sequence still needs a fallback, Stipple tries Noto Color Emoji
when installed or available via `STIPPLE_FONT_DIRS`. Without a font that joins 🇯🇵, it displays as JP.
The two letters still take a single caret step. Android 13 and later keeps
the flags in a font of their own (`NotoColorEmojiFlags.ttf`, a second emoji
family in `fonts.xml`), which a flag's letters fall back to after `emoji`
(seen on the API 34 and 36 emulators).

Text without a pictograph, a regional indicator or a keycap mark skips
the search for sequences. The shaping cache remembers which runs still
need an emoji fallback.

A selector asking for the text form (U+FE0E, ❤︎) keeps the character out of
the color font where a text or symbol font has it, drawn in the text's
color.

CI checks 14 sequences through each platform's own emoji font, each one
emoji wide, in color and one caret step: `fontdemo --emoji` on Linux, macOS
and Windows, androiddemo's scripts self-test on the Android API 34, 33 and
30 emulators, touchdemo's self-test in the iOS simulator, and webdemo's
`index.html#emoji` in headless Chrome, with Noto Color Emoji handed by the
page; [Checked on each system's font](#checked-on-each-systems-font) has
the details.

### One character to the caret

A sequence is also one character to edit, whether or not the font joins
it: text is segmented into grapheme clusters (UAX #29, in
`src/render/grapheme.rs`), and a cluster is what the caret steps over, a
click lands beside, a selection covers, Delete removes and an ellipsis cuts
around. A cluster is an emoji sequence (a pictograph with its selector,
skin tone and tag characters; pictographs joined by zero-width joiners; a
pair of regional indicators; a keycap), a letter with its combining marks
(Thai and Lao's vowel AM among them), a Hangul syllable written as jamo, a
conjunct of the scripts whose virama stacks consonants (Devanagari and the
other five of India that do, and Myanmar, Khmer, Balinese, Javanese and the
rest of Unicode 17's list), or `\r\n`. The clusters are those of the
[`intl`](https://crates.io/crates/intl) crate, from Unicode's property
tables, not a list of ranges kept here: the cases Unicode's
`GraphemeBreakTest.txt` ends with are unit tests, and the whole file (766
cases of Unicode 17) passed through `grapheme.rs`, from every byte offset,
when it moved to `intl`. This holds in `EditBuffer` (text fields, the text
area), the rich editor, and `TextLayout`'s `index_at`, `caret_position`
and `selection_rects`.
Backspace takes an emoji sequence whole, and from any other cluster only
its last character, so an accent or a vowel sign just typed goes without
its letter. Lines never break inside a cluster.

The rest of the toolkit counts characters the same way wherever a reader
would: `TextView`'s selection (Shift+arrows, drags, `select`, a
double-click's word) and its find matches end at cluster edges; a password
field shows one bullet per cluster, so each bullet is one stop of the
caret; word motion takes a letter's combining accent with its word;
`TextInput::max_length` (which counts code points) never cuts a cluster; a
combo box completes only from a cluster's edge; a game's `Typewriter`
types a cluster at a time; a Wayland title bar's ellipsis and a taskbar
badge's "one or two characters" count clusters. Screen readers get a
cluster as their character too (see
[accessibility.md](accessibility.md#characters)).

One thing deliberately doesn't: what an input method asks to delete around
the caret (`Ime::DeleteSurrounding`) is deleted as it counted it, whole code
points but not whole clusters, as each platform's own fields do; see
[text-editing.md](text-editing.md#input-methods).

### Where lines break

Wrapped text (`.wrap()` on a text element, `Font::wrap`, rich text, text
[flowing around shapes](text-flow.md)) breaks where the Unicode Line
Breaking Algorithm (UAX #14) allows, whatever the script:

- after a space, which is then on neither line, and after a hyphen or a
  slash (`well-` `known`, a URL after each `/`);
- between the characters of Japanese and Chinese, but not before closing
  punctuation (`。` `、` `」` `）`), a small kana or the long vowel mark
  `ー`, nor after an opening bracket; between Korean syllables;
- at U+200B ZERO WIDTH SPACE, which draws nothing and takes no room;
- at U+00AD SOFT HYPHEN, inside a word, with a hyphen drawn at the end of
  the line (see [below](#soft-hyphens));
- never at U+00A0 NO-BREAK SPACE or U+2060 WORD JOINER (`Bonjour !` with a
  plain space stays whole too: nothing breaks before `!`, `?` or `:` after
  a space).

Thai, Lao and Khmer are written without spaces between words, and finding
the words takes a dictionary, which Stipple doesn't carry: their text
breaks at its spaces and at U+200B, so a translation can carry the marks
where a line may break (`สวัสดี\u{200B}ครับ`).

A word wider than its line (a long URL, a German compound on a phone) is
cut between two characters, wherever it stops fitting, rather than run out
of its box. Stipple doesn't hyphenate by itself (it has no dictionaries):
a text says where its long words may break with soft hyphens.

Where a line breaks with no space, the end of the line and the start of
the next are the same place in the text: the caret there is drawn at the
start of the next line.

The break opportunities come from the [`intl`](https://crates.io/crates/intl)
crate (`src/render/linebreak.rs`).

#### Soft hyphens

A soft hyphen (U+00AD) marks a place where a word may break:
`Donau\u{AD}dampf\u{AD}schiff\u{AD}fahrt`. German, Dutch, Finnish and
Turkish translations carry them in the long words that don't fit a phone's
width.

- In a line it draws nothing and takes no room, whatever the font has for
  it (often a hyphen): in wrapped text and in text on one line alike (a
  label, a button, a text field), and `Font::measure` counts it as 0.
- Where a line breaks at one, the line ends with a hyphen: U+2010 HYPHEN
  from the font's own face, or U+002D where the face has none. It is drawn
  in the look of the text there (its font, size, color, underline and
  background in rich text) and counts in what fits: a line with no room
  for its hyphen breaks at the place before, and a part with no earlier
  place is cut as a word too wide is.
- The hyphen is not a character of the text. Carets, selection, copy,
  accessibility ranges and the ellipsis keep to the text's own indices, and
  no caret position is on the hyphen: before the soft hyphen the caret is
  at the end of the line, left of the hyphen (where a click on the hyphen
  puts it), after it at the start of the next line. `Font::wrap`, which
  returns strings, returns that line with its hyphen after it.
- Right to left, the hyphen is at the left end of the line. A word of the
  other direction than its paragraph's (Hebrew ending a line of English)
  has it on the side the word goes on from.
- A break at a space after a soft hyphen is the space's, and shows no
  hyphen.

The letters on either side of a soft hyphen are shaped apart: no kerning
pair and no ligature across it, and Arabic letters don't join across it.

This holds in `Font::wrap`, wrapped text elements, rich text and text
flowing around shapes, checked by the tests beside each (`src/render/text.rs`,
`flow_tests.rs`, `linebreak.rs`) on the system font: the widths with and
without the hyphen's room, a line that goes on past a soft hyphen it has no
room to break at, the pixels of a line with a soft hyphen inside against
the same line without, where carets and clicks land around the break, text
cut to two lines with an ellipsis, and Hebrew broken at one. Copy and
accessibility ranges have no test of their own with soft hyphens: they read
the text, which the hyphen isn't in. Text with no soft hyphen wraps at the
cost it had (`bench`'s `text_layout` and `text_layout_cjk` rows, and the
instructions callgrind counts for them).

### Checked on each system's font

The same sequences (`examples/fontdemo/emoji_sequences.rs`: 😀, a skin
tone, 🇯🇵, two keycaps, people joined with skin tones (👩🏽‍💻, 🧑🏻‍🤝‍🧑🏿, 🧑🏽‍🚒), a
couple with a heart, the rainbow flag, England's tag flag, ❤️, a family and
the pirate flag) are drawn through each platform's own emoji font, and CI
requires each to be one emoji wide, in color (gray family silhouettes and a
black pirate flag allowed) and one caret step, every click landing before
or after the whole sequence:

| Where | What checks | The emoji font |
|---|---|---|
| Linux, macOS, Windows | `fontdemo --emoji --emoji-strict` (Windows: with Noto Color Emoji as Segoe's fallback; `--emoji` with Segoe alone) | Noto Color Emoji (`CBDT`), Apple Color Emoji (`sbix`, `morx`), Segoe UI Emoji (`COLR`) |
| Android, the API 34, 33 and 30 emulators | androiddemo's scripts self-test (`androiddemo: emoji ...` in logcat) | Noto Color Emoji: `COLR` v1 from Android 13 (the flags from `NotoColorEmojiFlags.ttf`), `CBDT` on Android 11 |
| iOS, the simulator | touchdemo's self-test (`touchdemo: emoji ...`) | Apple Color Emoji (`sbix` bitmaps in `emjc`, `morx`) |
| Web, headless Chrome | webdemo's `index.html#emoji`, in the wasm | Noto Color Emoji (`CBDT`) handed by the page as the font's fallback |

Everywhere but with Segoe UI Emoji alone, England's flag must also differ
from a plain black flag, and what each sequence draws must stay within its
own box (a quarter emoji either side of its advance) and fill an emoji's
worth of it: half a plain emoji's width, height and area at least, counted
on a transparent page so that white (most of 🇯🇵) counts. A sequence drawn
in pieces, as a sliver of itself or small fails. The box caught Android
13's and later flags of England, Scotland and Wales drawing their shading,
a gradient `SrcIn` keeps inside the flag, over everything within four ems
of them. Run by hand,
touchdemo's check passes in the iOS 17.5, 26.3 and 27.1 simulators, and
androiddemo's through the API 30 and 33 images' fonts as on the API 34
emulator.

The web has no system fonts, and the wasm can't read the browser's: a page
gets the system's font files only through the Local Font Access API, which
Chromium alone has and which asks the user first. Through the page's font
alone (DejaVu Sans in CI's report, not checked), an emoji the font has is
drawn in it, in the text's color (😀, ❤), and the rest as a missing box
each, side by side, their joiners, selectors and tags dropped: 👩🏽‍💻 is three
boxes. Each sequence is still one caret step.

`fontdemo --emoji` checks for visible ink and verifies that every click
lands before or after the entire sequence. It checks width and color for
supported glyphs, allowing gray family silhouettes and a black pirate flag.
On Windows with Segoe UI Emoji alone, the country flag and wider family
still have to draw and pass the caret checks. A second Windows run adds
Noto Color Emoji and uses `--emoji-strict` to check that the family fits
in one emoji width, 🇯🇵 appears in color and England’s flag differs from
the plain black flag. With Noto available, the family measured 49.8 px
at 40 px font size, down from 79.7 px with Segoe alone.

Apple Color Emoji's bitmaps were compared with Core Text's drawing of each
glyph at the size of each of the font's strikes, premultiplied as Core
Graphics keeps them: in the iOS 26.3 simulator (`emjc`), all 4,063 bitmap
glyphs at 40, 64, 96 and 160 ppem; on macOS 26 (PNG), all 3,708 at 64 and
160 ppem, and at its other strikes all but those the strike lacks. They are
the same to the bit. A strike lacks a glyph 693 times in macOS 26's font
(96 glyphs at 20 ppem, 99 at 26, 20 at 32, 152 at 40 and 48, 154 at 52, 20
at 96), and 174 times in the iOS 27.1 simulator's (154 at 40, 20 at 96);
each of the 693, drawn by Core Text from the font's file at that size, is
the PNG of the strike picked as above (the smallest bigger one that has
it) scaled by Core Graphics, to the pixel, where for 194 of them the
nearest strike is another. `tests/apple_emoji.rs` keeps six emoji
(👍🏽 🇯🇵 👩🏽‍💻 ❤️ 1️⃣ 🚶‍➡️) at those four sizes, drawn through a `Scene` and by
Core Text from the same file, on macOS and, as a test binary under `xcrun
simctl spawn`, in the iOS 26.3 and 27.1 simulators: equal there too. It
keeps six that strikes lack (🇩🇴 🛞 🇮🇳 🇨🇶 ⛓️‍💥 🤽‍♂️) at 20, 40 and 96 ppem
(40 and 96 in the simulators): drawn from another strike, each covers
what Core Text's covers to 0.3 px across and down, in the same place on
macOS, its channels off by 3.6 to 6.7 levels on average (Core Graphics
interpolates, this averages); before, they were drawn at the size of the
strike asked for, 🇩🇴 at 20 ppem 28 px wide where Core Text's is 17, 🇮🇳 at
40 ppem 28 where it is 35. The `emjc`
format is Apple's own; the decoder follows cc4966's emjc-decoder and
PoomSmart's write-up of it (EmojiFonts' `EMJC.md`), with the rounding
Core Text draws (`src/render/color_glyph/emjc.rs` says where the two
differ). It is built for macOS and iOS only, with compcol's LZFSE.
`fontdemo --emoji --emoji-strict` passes on macOS 26 and in the iOS 26.3
simulator (under `xcrun simctl spawn`), its sequences drawn there from the
simulator's Apple Color Emoji.

The unit tests build small color fonts to check fallback order and run
against installed emoji fonts. `fontdemo --emoji --emoji-sweep emoji-test.txt`
reports how many sequences of Unicode's list draw as one emoji and take
one caret step. With Noto Color Emoji this covers all 2760 sequences of
Emoji 17.0.

## Limits

- Shaping consults the fallbacks per character, and the shaper re-parses a
  face's tables for each lookup (oxideav-scribe issue #17), so long fallback
  chains make shaping new strings slower; shaped runs are cached per font and
  style. Positioning doesn't: each face's layout tables are parsed once and
  kept (a copy of those tables, 0.75 MB of Noto Sans CJK JP's 16).
- A script has one fallback family: a character that family lacks goes to
  `symbol`, not to a second font for the script. A screen that shows many
  scripts at once (a list of languages, each in its own) grows the chain
  once per text that brings a new one, and each growth reads and parses the
  faces before it again: 26 to 33 ms a time once the CJK collection is among
  them (the Android emulator), 0.14 to 0.9 s for a first frame with 25
  scripts there, 5 to 16 ms for the next.
- Android 16's `fonts.xml` calls itself deprecated (the file is still
  there, and the search above answers without it). The supported way,
  `AFontMatcher` and `ASystemFontIterator` (Android 10 and later), isn't
  used, so fonts a system update installed under `/data/fonts` and a
  vendor's `fonts_customization.xml` aren't seen.
- Kerning stops where the script changes, as it does at a change of font.
  A mark inside a ligature formed before the last stage of substitutions
  (by `ccmp`, a positional feature or a presentation form) goes on its last
  part. Text of a right-to-left script forced left to right has its marks
  placed for right to left.
- Of `morx`, only a chain's default features are applied, as HarfBuzz
  applies them. Of Apple's kerning, `kerx` format 4's control-point actions
  (which need the glyph outlines) and vertical and variation subtables
  aren't read. A font shaped with `morx` has its marks lose their advance as
  the script's marks do in other fonts, where HarfBuzz leaves them the
  font's (Apple's fonts give theirs none). Which characters are emoji is
  approximated with ranges where shaping picks the color font for a sequence
  and where Backspace takes a cluster whole (`intl` 0.4 has Unicode's emoji
  properties but keeps them to itself); the clusters themselves are exact.
- In a `COLR` version 1 glyph, a composite drawn in layers and a sweep
  gradient are images at the window's scale: drawn at a fraction of a
  pixel, or scaled, they are resampled, a little softer than the vectors
  around them, and a sweep's edge where its colors jump (its line's ends
  on one ray) isn't antialiased. Layers over 4096 pixels across draw the
  source over the backdrop; a sweep over 1024 pixels across is drawn on a
  coarser grid and scaled up. Its colors mix straight between stops, as
  the linear and radial gradients' do in `oxideav-raster`. The silhouette
  an outline or shadow pass draws of such a glyph is an image too, and a
  glyph whose silhouette would be over 4096 pixels across has its outlines
  stroked instead.
- A font whose `GDEF` classes no glyph has its glyphs classed glyph by
  glyph, where HarfBuzz classes each character: a glyph the `cmap` gives a
  mark and another character is a base (Hiragino's and AquaKana's accents),
  and a mark the font lacks is drawn as its `.notdef`, which takes room,
  where HarfBuzz places it as a mark (LastResort's marks share their
  glyphs with letters, and so take room and stay where they are drawn).
  A box read from CFF outlines is the curves' own, where HarfBuzz's takes
  their control points in: a mark whose control points stand out of its
  curve (Makinas's tilde, 488 to 734 units high with them, 556 to 669
  without) sits that much apart.
  Core Text places the marks of such fonts by a rule of its
  own, which stipple doesn't follow: centered as HarfBuzz centers them, but
  further from the letter (a fifth of the x-height from a lowercase
  letter, an eighth of the cap height from a capital, where HarfBuzz
  leaves a sixteenth of an em and moves a mark drawn higher down by half:
  Helvetica's macron over x 45 units of 2048 higher), in a font whose
  `GPOS` places no mark too (SF NS), and it doesn't kern across a mark
  where the font's lookups skip marks (SF NS's T̃o), as HarfBuzz and
  stipple do.
- Sinhala goes through the chain's own pass (oxideav-scribe 0.1.10), not
  HarfBuzz's Universal Shaping Engine, and so do the other scripts that
  engine shapes.
- Glyphs in Apple's `hvgl` table aren't drawn (PingFang in `PingFangUI.ttc`
  on macOS 26 and iOS 26: such faces aren't indexed).
- A bitmap glyph drawn at another size than its strike's is averaged down
  (or enlarged) here, where Core Graphics interpolates: its box is Core
  Text's, its pixels are not (Apple Color Emoji's, 3.6 to 6.7 levels a
  channel apart on average).
- Apple Color Emoji is drawn where its `sbix` table puts it: on the
  baseline, an em wide, advancing an em; macOS's Core Text draws the
  font's file so too. Core Text draws the system's Apple Color Emoji (the
  font it falls back to for emoji, or opens by name; the one
  `CTFontIsAppleColorEmoji` says is the system's) through a transform of
  its own: from 24 points up an em wide and 1/8 em lower; up to 16 points
  a quarter bigger and 1/4 em lower; in between, its box growing half a
  pixel and rising an eighth of a pixel a point; on iOS 0.025 em lower
  still. Its ascent, descent and advance grow with it, the advance is
  widened by the font's `trak` tracking and rounded to a whole point, and
  the box is moved right by part of that tracking (on iOS by half a point
  from 29 points up). As the interface font's fallback (the collection's
  `.Apple Color Emoji UI` face, whose tracking is wider) an emoji advances
  23 px at 17 points, where it advances 17 here, and 69 px at 64. No table
  of the font says how it is moved or scaled: its `sbix` origins are 0,
  its `glyf` boxes start on the baseline, iOS's file has macOS's metrics,
  and macOS draws the file plainly. In the iOS simulator Core Text takes
  the file for the system's, and draws it so. With no rule but Core
  Text's own numbers, this isn't done here: in a line of text an emoji
  sits higher than in native text (5 px at 40 points on macOS) and below
  24 points is smaller. `tests/apple_emoji.rs` checks the transform: after
  an H in the interface font at 12 to 64 points, Core Text's emoji is ours
  drawn at the transform's size and moved down as it says, to a pixel (the
  same to the bit at 16, 40 and 64 points on macOS, at 40 and 64 in the
  simulators).
- OpenType features can't be chosen per text yet (`tnum`, `liga` off for
  code).
- Variable fonts draw their default instance; weights come from separate
  faces or synthesis.
- Synthetic bold doesn't widen advances, so it keeps a monospaced grid.
