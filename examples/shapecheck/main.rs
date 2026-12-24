//! Text shaped as stipple shapes it, compared with HarfBuzz (`hb-shape`)
//! glyph by glyph, in font units.
//!
//! `shapecheck FONT TEXT...` prints stipple's shaping of each TEXT in the
//! font file FONT, a line each, as `hb-shape --no-glyph-names --no-clusters`
//! prints it: `[gid@dx,dy+ax|...]`, the offsets left out where both are 0.
//! `--json` prints it as `hb-shape --output-format=json --no-clusters` does.
//! `--face N` shapes face N of a collection (`.ttc`). `--hb` adds hb-shape's
//! line, with its clusters, and whether the two agree. Stipple's glyphs
//! carry no clusters.
//!
//! `shapecheck --check` shapes each string of the corpus (`corpus.txt`
//! beside this file) in each of its fonts, found by file name under
//! `--fonts DIR` (repeatable; default `/usr/share/fonts`), with stipple and
//! with hb-shape (`$HB_SHAPE`, else `hb-shape` on the PATH), and prints for
//! each string whether the glyphs match, differ, or match with positions
//! more than `--tolerance` font units apart (default 1), with a short diff;
//! then how many strings match in each font. The differences listed in
//! `known-differences.txt` are expected. It exits with 1 on a difference
//! that isn't listed, a listed one that no longer shows (prune it) or now
//! shows as the other kind, and a corpus font it can't find
//! (`--allow-missing` skips those); with 2 when it can't run at all.
//! `--corpus FILE` and `--known FILE` read other files, `--only TEXT` checks
//! only the fonts and labels containing TEXT, and `-v` prints every
//! string's shaping, matching or not.
//!
//! Both shape at the font's units per em, so positions are in font units,
//! and with no language (`--language=und` for hb-shape): each script's
//! default language system. HarfBuzz returns a right-to-left run's glyphs
//! in visual order and stipple in the text's, positioned for being drawn
//! last to first, so stipple's are reversed before they're compared.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use stipple::render::Font;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let result = if args.iter().any(|a| a == "--check") {
        check(&args)
    } else {
        print(&args)
    };
    match result {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("shapecheck: {e}");
            ExitCode::from(2)
        }
    }
}

const USAGE: &str = "usage: shapecheck [--json] [--face N] [--hb] FONT TEXT...
       shapecheck --check [--fonts DIR]... [--corpus FILE] [--known FILE]
                  [--tolerance UNITS] [--only TEXT] [--allow-missing] [-v]";

// --- Glyphs ---------------------------------------------------------------

/// One glyph as both shapers' output is compared: its id, advance and
/// offsets in font units (y up), and HarfBuzz's cluster where it gives one.
#[derive(Clone, Debug, Default, PartialEq)]
struct Glyph {
    gid: u32,
    ax: f64,
    dx: f64,
    dy: f64,
    cl: Option<u32>,
}

/// A number as hb-shape prints it: a whole number of font units without a
/// fraction, anything else with two decimals.
fn num(v: f64) -> String {
    if (v - v.round()).abs() < 0.005 {
        format!("{}", v.round() as i64)
    } else {
        format!("{v:.2}")
    }
}

/// `g` in hb-shape's text format (`--no-glyph-names`): `gid=cl@dx,dy+ax`.
fn text_glyph(g: &Glyph) -> String {
    let mut s = g.gid.to_string();
    if let Some(cl) = g.cl {
        s += &format!("={cl}");
    }
    if num(g.dx) != "0" || num(g.dy) != "0" {
        s += &format!("@{},{}", num(g.dx), num(g.dy));
    }
    s + "+" + &num(g.ax)
}

fn text_run(glyphs: &[Glyph]) -> String {
    let parts: Vec<String> = glyphs.iter().map(text_glyph).collect();
    format!("[{}]", parts.join("|"))
}

/// `glyphs` as hb-shape's JSON output (`--no-glyph-names`).
fn json_run(glyphs: &[Glyph]) -> String {
    let parts: Vec<String> = glyphs
        .iter()
        .map(|g| {
            let cl = g.cl.map(|c| format!("\"cl\":{c},")).unwrap_or_default();
            format!(
                "{{\"g\":{},{cl}\"dx\":{},\"dy\":{},\"ax\":{},\"ay\":0}}",
                g.gid,
                num(g.dx),
                num(g.dy),
                num(g.ax)
            )
        })
        .collect();
    format!("[{}]", parts.join(","))
}

/// One line of `hb-shape --output-format=json --no-glyph-names`:
/// `[{"g":82,"cl":0,"dx":0,"dy":0,"ax":1139,"ay":0},...]`.
fn parse_hb_json(line: &str) -> Result<Vec<Glyph>, String> {
    let bad = || format!("unexpected hb-shape output: {line}");
    let inner = line
        .trim()
        .strip_prefix('[')
        .and_then(|l| l.strip_suffix(']'))
        .ok_or_else(bad)?;
    let mut out = Vec::new();
    for obj in inner.split('}') {
        let obj = obj.trim().trim_start_matches(',').trim();
        let Some(obj) = obj.strip_prefix('{') else {
            if obj.is_empty() {
                continue;
            }
            return Err(bad());
        };
        let mut g = Glyph::default();
        for field in obj.split(',') {
            let (key, value) = field.split_once(':').ok_or_else(bad)?;
            let value: f64 = value.trim().parse().map_err(|_| bad())?;
            match key.trim().trim_matches('"') {
                "g" => g.gid = value as u32,
                "cl" => g.cl = Some(value as u32),
                "dx" => g.dx = value,
                "dy" => g.dy = value,
                "ax" => g.ax = value,
                _ => {}
            }
        }
        out.push(g);
    }
    Ok(out)
}

// --- Shaping --------------------------------------------------------------

/// The font file at `path`, face `face` of it: a collection's face is
/// taken out into a font of its own, since stipple loads every face of a
/// collection into the family and draws with the one it judges best.
fn load_face(path: &Path, face: u32) -> Result<Font, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let bytes = if bytes.starts_with(b"ttcf") {
        face_of_collection(&bytes, face)
            .ok_or_else(|| format!("{}: no face {face} in this collection", path.display()))?
    } else if face == 0 {
        bytes
    } else {
        return Err(format!("{}: not a collection", path.display()));
    };
    Font::from_bytes(bytes).map_err(|e| format!("{}: {e}", path.display()))
}

/// Face `index` of a font collection as a font file of its own: its table
/// directory, then each table it lists, copied.
fn face_of_collection(bytes: &[u8], index: u32) -> Option<Vec<u8>> {
    let be32 = |at: usize| Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?));
    let be16 = |at: usize| Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?));
    if index >= be32(8)? {
        return None;
    }
    let start = be32(12 + 4 * index as usize)? as usize;
    let tables = be16(start + 4)? as usize;
    let directory = 12 + 16 * tables;
    let mut out = bytes.get(start..start + 12)?.to_vec();
    let mut data = Vec::new();
    for t in 0..tables {
        let record = start + 12 + 16 * t;
        let (offset, len) = (be32(record + 8)? as usize, be32(record + 12)? as usize);
        out.extend_from_slice(bytes.get(record..record + 8)?); // tag, checksum
        out.extend_from_slice(&((directory + data.len()) as u32).to_be_bytes());
        out.extend_from_slice(&(len as u32).to_be_bytes());
        data.extend_from_slice(bytes.get(offset..offset + len)?);
        data.resize(data.len().next_multiple_of(4), 0);
    }
    out.extend(data);
    Some(out)
}

/// Whether text that starts as `text` does is set right to left by
/// HarfBuzz, which takes the direction of the first letter's script.
fn is_rtl(text: &str) -> bool {
    text.chars().find(|c| c.is_alphabetic()).is_some_and(|c| {
        matches!(c as u32,
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFE
            | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
    })
}

/// `text` as stipple shapes it in `font`, in HarfBuzz's order; and whether
/// a glyph came from another face than the font's own.
fn stipple_shape(font: &Font, text: &str) -> (Vec<Glyph>, bool) {
    let shaped = font.shaped_in_font_units(text);
    let other_face = shaped.iter().any(|g| g.0 != 0);
    let mut glyphs: Vec<Glyph> = shaped
        .iter()
        .map(|&(_, gid, ax, dx, dy)| Glyph {
            gid: gid as u32,
            ax: ax as f64,
            dx: dx as f64,
            dy: dy as f64,
            cl: None,
        })
        .collect();
    if is_rtl(text) {
        glyphs.reverse();
    }
    (glyphs, other_face)
}

/// The hb-shape to run: `$HB_SHAPE`, else `hb-shape` on the PATH.
fn hb_shape_command() -> PathBuf {
    std::env::var_os("HB_SHAPE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("hb-shape"))
}

/// Each of `texts` shaped by hb-shape in face `face` of `font`, in one run
/// of it (a line of input each).
fn hb_shape(hb: &Path, font: &Path, face: u32, texts: &[&str]) -> Result<Vec<Vec<Glyph>>, String> {
    let mut child = Command::new(hb)
        .arg("--output-format=json")
        .arg("--no-glyph-names")
        .arg("--language=und")
        .arg(format!("--face-index={face}"))
        .arg(format!("--font-file={}", font.display()))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run {}: {e}", hb.display()))?;
    let input: String = texts.iter().map(|t| format!("{t}\n")).collect();
    let mut stdin = child.stdin.take().ok_or("no stdin for hb-shape")?;
    let writer = std::thread::spawn(move || stdin.write_all(input.as_bytes()));
    let out = child
        .wait_with_output()
        .map_err(|e| format!("hb-shape: {e}"))?;
    let _ = writer.join();
    if !out.status.success() {
        return Err(format!(
            "hb-shape failed on {}: {}",
            font.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        ));
    }
    let stdout = String::from_utf8_lossy(&out.stdout);
    let lines: Vec<&str> = stdout.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.len() != texts.len() {
        return Err(format!(
            "hb-shape gave {} lines for {} strings in {}",
            lines.len(),
            texts.len(),
            font.display()
        ));
    }
    lines.iter().map(|l| parse_hb_json(l)).collect()
}

// --- Comparing ------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    /// Different glyphs, or as many in another order.
    Glyphs,
    /// The same glyphs, placed more than the tolerance apart.
    Positions,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Glyphs => "glyphs",
            Kind::Positions => "positions",
        }
    }
}

/// How stipple's glyphs (`ours`) differ from HarfBuzz's (`hb`): `None` when
/// they don't, else the kind of difference and a short diff to print.
fn compare(
    hb: &[Glyph],
    ours: &[Glyph],
    other_face: bool,
    tolerance: f64,
) -> Option<(Kind, String)> {
    let same_ids = hb.len() == ours.len() && hb.iter().zip(ours).all(|(a, b)| a.gid == b.gid);
    if !same_ids || other_face {
        let first = hb
            .iter()
            .zip(ours)
            .position(|(a, b)| a.gid != b.gid)
            .unwrap_or(hb.len().min(ours.len()));
        let from = first.saturating_sub(3);
        let window = |g: &[Glyph]| {
            let to = (first + 6).min(g.len());
            let mut s = text_run(&g[from.min(g.len())..to]);
            if from > 0 {
                s.insert_str(1, "… ");
            }
            if to < g.len() {
                s.insert_str(s.len() - 1, " …");
            }
            s
        };
        let mut diff = format!(
            "      hb      {} ({} glyphs)\n      stipple {} ({} glyphs)\n      from glyph {first}",
            window(hb),
            hb.len(),
            window(ours),
            ours.len()
        );
        if other_face {
            diff += "; some of stipple's glyphs come from another face";
        }
        return Some((Kind::Glyphs, diff));
    }
    let off = |a: f64, b: f64| (a - b).abs() > tolerance;
    let moved: Vec<String> = hb
        .iter()
        .zip(ours)
        .enumerate()
        .filter(|(_, (a, b))| off(a.ax, b.ax) || off(a.dx, b.dx) || off(a.dy, b.dy))
        .map(|(i, (a, b))| {
            let ours = Glyph {
                cl: a.cl,
                ..b.clone()
            };
            format!(
                "glyph {i}: hb {} stipple {}",
                text_glyph(a),
                text_glyph(&ours)
            )
        })
        .collect();
    if moved.is_empty() {
        return None;
    }
    let shown: Vec<&str> = moved.iter().take(6).map(String::as_str).collect();
    let more = match moved.len() {
        n if n > 6 => format!("\n      ({} more)", n - 6),
        _ => String::new(),
    };
    Some((
        Kind::Positions,
        format!("      {}{more}", shown.join("\n      ")),
    ))
}

// --- Print mode -----------------------------------------------------------

fn print(args: &[String]) -> Result<bool, String> {
    let (mut json, mut with_hb, mut face) = (false, false, 0u32);
    let mut rest = Vec::new();
    let mut it = args.iter();
    while let Some(a) = it.next() {
        match a.as_str() {
            "--json" => json = true,
            "--hb" => with_hb = true,
            "--face" => {
                face = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .ok_or("--face takes a number")?
            }
            "-h" | "--help" => {
                println!("{USAGE}");
                return Ok(true);
            }
            _ => rest.push(a.as_str()),
        }
    }
    let [font_path, texts @ ..] = rest.as_slice() else {
        return Err(USAGE.into());
    };
    if texts.is_empty() {
        return Err(USAGE.into());
    }
    let font = load_face(Path::new(font_path), face)?;
    let texts: Vec<String> = texts
        .iter()
        .map(|t| unescape(t))
        .collect::<Result<_, _>>()?;
    let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
    let hb = if with_hb {
        Some(hb_shape(
            &hb_shape_command(),
            Path::new(font_path),
            face,
            &refs,
        )?)
    } else {
        None
    };
    let mut all_match = true;
    for (i, text) in texts.iter().enumerate() {
        let (ours, other_face) = stipple_shape(&font, text);
        let run = |g: &[Glyph]| if json { json_run(g) } else { text_run(g) };
        match &hb {
            None => println!("{}", run(&ours)),
            Some(hb) => {
                println!("stipple {}", run(&ours));
                println!("hb      {}", run(&hb[i]));
                match compare(&hb[i], &ours, other_face, 1.0) {
                    None => println!("match"),
                    Some((kind, diff)) => {
                        all_match = false;
                        println!("{} differ\n{diff}", kind.name());
                    }
                }
            }
        }
    }
    Ok(all_match)
}

// --- The corpus and the known differences ---------------------------------

/// A font of the corpus: a file name, and the face of a collection.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct FontSpec {
    file: String,
    face: u32,
}

impl FontSpec {
    fn parse(s: &str) -> Result<Self, String> {
        match s.rsplit_once(':') {
            Some((file, face)) => Ok(FontSpec {
                file: file.to_string(),
                face: face.parse().map_err(|_| format!("bad face index in {s}"))?,
            }),
            None => Ok(FontSpec {
                file: s.to_string(),
                face: 0,
            }),
        }
    }
}

impl std::fmt::Display for FontSpec {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.face == 0 && !self.file.ends_with(".ttc") && !self.file.ends_with(".otc") {
            write!(f, "{}", self.file)
        } else {
            write!(f, "{}:{}", self.file, self.face)
        }
    }
}

/// A string of the corpus.
#[derive(Clone, Debug, PartialEq)]
struct Sample {
    label: String,
    text: String,
}

/// The corpus: fonts, each with the strings shaped in it, in file order.
///
/// ```text
/// # A comment.
/// [DejaVuSans.ttf NotoSansCJK-Regular.ttc:1]
/// label: the text, with \u{200D}-style escapes
/// ```
fn parse_corpus(src: &str) -> Result<Vec<(FontSpec, Vec<Sample>)>, String> {
    let mut sections: Vec<(Vec<FontSpec>, Vec<Sample>)> = Vec::new();
    for (n, line) in src.lines().enumerate() {
        let at = |e: String| format!("corpus line {}: {e}", n + 1);
        let line = line.trim_end();
        if line.trim().is_empty() || line.trim_start().starts_with('#') {
            continue;
        }
        if let Some(fonts) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            let fonts = fonts
                .split_whitespace()
                .map(FontSpec::parse)
                .collect::<Result<Vec<_>, _>>()
                .map_err(at)?;
            if fonts.is_empty() {
                return Err(at("a section with no font".into()));
            }
            sections.push((fonts, Vec::new()));
            continue;
        }
        let (label, text) = line
            .split_once(": ")
            .ok_or_else(|| at("expected `label: text`".into()))?;
        let label = label.trim();
        if label.is_empty() || label.contains(char::is_whitespace) {
            return Err(at(format!("bad label `{label}`")));
        }
        let (_, samples) = sections
            .last_mut()
            .ok_or_else(|| at("a string before any [fonts] line".into()))?;
        samples.push(Sample {
            label: label.to_string(),
            text: unescape(text).map_err(at)?,
        });
    }
    // Font by font, each with its strings from every section naming it.
    let mut fonts: Vec<(FontSpec, Vec<Sample>)> = Vec::new();
    for (specs, samples) in sections {
        for spec in specs {
            match fonts.iter_mut().find(|(f, _)| *f == spec) {
                Some((_, all)) => all.extend(samples.iter().cloned()),
                None => fonts.push((spec, samples.clone())),
            }
        }
    }
    for (font, samples) in &fonts {
        let mut seen = HashSet::new();
        for s in samples {
            if !seen.insert(&s.label) {
                return Err(format!("label {} twice for {font}", s.label));
            }
        }
    }
    Ok(fonts)
}

/// `\u{XXXX}` escapes (and `\\`) replaced by what they stand for.
fn unescape(s: &str) -> Result<String, String> {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(i) = rest.find('\\') {
        out.push_str(&rest[..i]);
        let tail = &rest[i + 1..];
        if let Some(t) = tail.strip_prefix('\\') {
            out.push('\\');
            rest = t;
        } else if let Some(t) = tail.strip_prefix("u{") {
            let end = t
                .find('}')
                .ok_or_else(|| format!("unclosed escape in {s}"))?;
            let c = u32::from_str_radix(&t[..end], 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| format!("bad escape in {s}"))?;
            out.push(c);
            rest = &t[end + 1..];
        } else {
            return Err(format!("unknown escape in {s}"));
        }
    }
    out.push_str(rest);
    Ok(out)
}

/// A listed difference.
#[derive(Clone, Debug)]
struct Known {
    kind: Kind,
    reason: String,
}

/// The known differences, by font and label: `FONT LABEL KIND REASON...`,
/// KIND `glyphs` or `positions`, a line each.
fn parse_known(src: &str) -> Result<BTreeMap<(FontSpec, String), Known>, String> {
    let mut out = BTreeMap::new();
    for (n, line) in src.lines().enumerate() {
        let at = |e: &str| format!("known differences line {}: {e}", n + 1);
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.splitn(4, char::is_whitespace);
        let (Some(font), Some(label), Some(kind), Some(reason)) =
            (words.next(), words.next(), words.next(), words.next())
        else {
            return Err(at("expected `FONT LABEL KIND REASON`"));
        };
        let kind = match kind {
            "glyphs" => Kind::Glyphs,
            "positions" => Kind::Positions,
            _ => return Err(at("KIND is `glyphs` or `positions`")),
        };
        let reason = reason.trim().to_string();
        if reason.is_empty() {
            return Err(at("no reason"));
        }
        let key = (
            FontSpec::parse(font).map_err(|e| at(&e))?,
            label.to_string(),
        );
        if out.insert(key, Known { kind, reason }).is_some() {
            return Err(at("listed twice"));
        }
    }
    Ok(out)
}

/// Every font file under `dirs`, by file name (the first found, in path
/// order, where two have the same name).
fn font_files(dirs: &[PathBuf]) -> HashMap<String, PathBuf> {
    fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            match std::fs::symlink_metadata(&path) {
                Ok(m) if m.is_dir() => walk(&path, out),
                Ok(_) => out.push(path),
                Err(_) => {}
            }
        }
    }
    let mut paths = Vec::new();
    for dir in dirs {
        walk(dir, &mut paths);
    }
    paths.sort();
    let mut out = HashMap::new();
    for path in paths {
        let is_font = path.extension().and_then(|e| e.to_str()).is_some_and(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "ttf" | "otf" | "ttc" | "otc"
            )
        });
        if let (true, Some(name)) = (is_font, path.file_name().and_then(|n| n.to_str())) {
            out.entry(name.to_string()).or_insert(path);
        }
    }
    out
}

// --- Check mode -----------------------------------------------------------

/// What a run found, for the summary.
#[derive(Default)]
struct Tally {
    strings: usize,
    matched: usize,
    known: usize,
    new: usize,
    changed: usize,
    prune: usize,
    missing: Vec<String>,
}

fn check(args: &[String]) -> Result<bool, String> {
    let here = Path::new(env!("CARGO_MANIFEST_DIR")).join("examples/shapecheck");
    let mut corpus_path = here.join("corpus.txt");
    let mut known_path = here.join("known-differences.txt");
    let mut dirs = Vec::new();
    let (mut tolerance, mut only, mut allow_missing, mut verbose) = (1.0, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = || it.next().cloned().ok_or(format!("{a} takes a value"));
        match a.as_str() {
            "--check" => {}
            "--fonts" => dirs.push(PathBuf::from(value()?)),
            "--corpus" => corpus_path = PathBuf::from(value()?),
            "--known" => known_path = PathBuf::from(value()?),
            "--tolerance" => {
                tolerance = value()?.parse().map_err(|_| "--tolerance takes a number")?
            }
            "--only" => only = Some(value()?),
            "--allow-missing" => allow_missing = true,
            "-v" | "--verbose" => verbose = true,
            _ => return Err(format!("unknown argument {a}\n{USAGE}")),
        }
    }
    if dirs.is_empty() {
        dirs.push(PathBuf::from("/usr/share/fonts"));
    }
    let read = |p: &Path| std::fs::read_to_string(p).map_err(|e| format!("{}: {e}", p.display()));
    let corpus = parse_corpus(&read(&corpus_path)?)?;
    let mut known = parse_known(&read(&known_path)?)?;
    let hb = hb_shape_command();
    let version = Command::new(&hb)
        .arg("--version")
        .output()
        .map_err(|e| format!("can't run {}: {e}", hb.display()))?;
    let version = String::from_utf8_lossy(&version.stdout);
    println!(
        "shapecheck: stipple against {} ({}), tolerance {} font units",
        hb.display(),
        version.lines().next().unwrap_or("?").trim(),
        num(tolerance)
    );
    let files = font_files(&dirs);
    let mut tally = Tally::default();
    let mut per_font: Vec<(String, usize, usize)> = Vec::new();
    let mut seen_keys = HashSet::new();
    for (spec, samples) in &corpus {
        let name = spec.to_string();
        let samples: Vec<&Sample> = samples
            .iter()
            .filter(|s| {
                only.as_ref()
                    .is_none_or(|o| name.contains(o.as_str()) || s.label.contains(o.as_str()))
            })
            .collect();
        if samples.is_empty() {
            continue;
        }
        for s in &samples {
            seen_keys.insert((spec.clone(), s.label.clone()));
        }
        let Some(path) = files.get(&spec.file) else {
            println!("\n{name}: not found under {}", show_dirs(&dirs));
            tally.missing.push(name);
            continue;
        };
        println!("\n{name} ({})", path.display());
        let font = load_face(path, spec.face)?;
        let texts: Vec<&str> = samples.iter().map(|s| s.text.as_str()).collect();
        let hb_runs = hb_shape(&hb, path, spec.face, &texts)?;
        let mut matched = 0;
        for (sample, hb_run) in samples.iter().zip(&hb_runs) {
            tally.strings += 1;
            let (ours, other_face) = stipple_shape(&font, &sample.text);
            let outcome = compare(hb_run, &ours, other_face, tolerance);
            let listed = known.get(&(spec.clone(), sample.label.clone()));
            let (status, show_diff) = match (&outcome, listed) {
                (None, None) => {
                    matched += 1;
                    tally.matched += 1;
                    ("match".to_string(), false)
                }
                (None, Some(k)) => {
                    matched += 1;
                    tally.matched += 1;
                    tally.prune += 1;
                    (
                        format!(
                            "MATCHES NOW, listed as a {} difference: prune it",
                            k.kind.name()
                        ),
                        false,
                    )
                }
                (Some((kind, _)), Some(k)) if *kind == k.kind => {
                    tally.known += 1;
                    (
                        format!("{} differ (known: {})", kind.name(), k.reason),
                        verbose,
                    )
                }
                (Some((kind, _)), Some(k)) => {
                    tally.changed += 1;
                    (
                        format!(
                            "{} DIFFER, listed as a {} difference: update the list",
                            kind.name().to_uppercase(),
                            k.kind.name()
                        ),
                        true,
                    )
                }
                (Some((kind, _)), None) => {
                    tally.new += 1;
                    (format!("{} DIFFER (new)", kind.name().to_uppercase()), true)
                }
            };
            println!("  {:<14} {status}", sample.label);
            if verbose {
                println!("      text    {}", sample.text);
            }
            if let Some((_, diff)) = outcome.as_ref().filter(|_| show_diff) {
                println!("{diff}");
            }
            if verbose {
                println!("      hb      {}", text_run(hb_run));
                println!("      stipple {}", text_run(&ours));
            }
        }
        per_font.push((name, matched, samples.len()));
    }
    // Listed differences the corpus doesn't have.
    known.retain(|key, _| !seen_keys.contains(key));
    let stale: Vec<String> = match &only {
        Some(_) => Vec::new(),
        None => known.keys().map(|(f, l)| format!("{f} {l}")).collect(),
    };
    println!("\nshapecheck: strings whose glyphs and positions match HarfBuzz's, per font:");
    for (name, matched, total) in &per_font {
        println!("  {name:<40} {matched:>3} of {total}");
    }
    for name in &tally.missing {
        println!("  {name:<40} not found");
    }
    for s in &stale {
        println!("shapecheck: listed as a known difference but not in the corpus: {s}");
    }
    println!(
        "shapecheck: {} of {} strings match in {} fonts; {} known differences, {} new, {} changed, {} to prune; {} fonts missing",
        tally.matched,
        tally.strings,
        per_font.len(),
        tally.known,
        tally.new,
        tally.changed,
        tally.prune,
        tally.missing.len()
    );
    let ok = tally.new == 0
        && tally.changed == 0
        && tally.prune == 0
        && stale.is_empty()
        && (allow_missing || tally.missing.is_empty());
    println!("shapecheck: {}", if ok { "ok" } else { "FAILED" });
    Ok(ok)
}

fn show_dirs(dirs: &[PathBuf]) -> String {
    let dirs: Vec<String> = dirs.iter().map(|d| d.display().to_string()).collect();
    dirs.join(", ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_hb_json() {
        let line = r#"[{"g":82,"cl":0,"dx":0,"dy":0,"ax":1139,"ay":0},{"g":5,"cl":1,"dx":-12,"dy":340,"ax":0,"ay":0}]"#;
        let glyphs = parse_hb_json(line).unwrap();
        assert_eq!(glyphs.len(), 2);
        assert_eq!(text_run(&glyphs), "[82=0+1139|5=1@-12,340+0]");
        assert_eq!(parse_hb_json("[]").unwrap(), Vec::new());
        assert!(parse_hb_json("[82=0+1139]").is_err());
    }

    #[test]
    fn prints_as_hb_shape_does() {
        let g = Glyph {
            gid: 7,
            ax: 600.0,
            dx: 0.0,
            dy: 0.0,
            cl: None,
        };
        assert_eq!(text_run(std::slice::from_ref(&g)), "[7+600]");
        assert_eq!(json_run(&[g]), r#"[{"g":7,"dx":0,"dy":0,"ax":600,"ay":0}]"#);
    }

    #[test]
    fn compares_glyphs_then_positions() {
        let g = |gid, ax| Glyph {
            gid,
            ax,
            ..Glyph::default()
        };
        let hb = [g(1, 500.0), g(2, 600.0)];
        assert!(compare(&hb, &[g(1, 500.4), g(2, 601.0)], false, 1.0).is_none());
        let kind = |ours: &[Glyph]| compare(&hb, ours, false, 1.0).map(|(k, _)| k);
        assert_eq!(kind(&[g(1, 500.0), g(2, 603.0)]), Some(Kind::Positions));
        assert_eq!(kind(&[g(1, 500.0), g(3, 600.0)]), Some(Kind::Glyphs));
        assert_eq!(kind(&[g(1, 500.0)]), Some(Kind::Glyphs));
        assert_eq!(
            compare(&hb, &hb, true, 1.0).map(|(k, _)| k),
            Some(Kind::Glyphs)
        );
    }

    #[test]
    fn reads_the_corpus() {
        let src = "# c\n[A.ttf B.ttc:2]\nx: a\\u{200D}b\n[A.ttf]\ny: z: w\n";
        let fonts = parse_corpus(src).unwrap();
        assert_eq!(fonts.len(), 2);
        assert_eq!(fonts[0].0.to_string(), "A.ttf");
        assert_eq!(fonts[0].1.len(), 2);
        assert_eq!(fonts[0].1[0].text, "a\u{200D}b");
        assert_eq!(fonts[0].1[1].text, "z: w");
        assert_eq!(fonts[1].0.to_string(), "B.ttc:2");
        assert!(parse_corpus("[A.ttf]\nx: a\n[A.ttf]\nx: b\n").is_err());
        assert!(parse_corpus("x: a\n").is_err());
    }

    #[test]
    fn reads_the_known_differences() {
        let known = parse_known("# c\nA.ttf x glyphs the reason\n").unwrap();
        let k = &known[&(FontSpec::parse("A.ttf").unwrap(), "x".to_string())];
        assert_eq!((k.kind, k.reason.as_str()), (Kind::Glyphs, "the reason"));
        assert!(parse_known("A.ttf x glyphs\n").is_err());
        assert!(parse_known("A.ttf x other why\n").is_err());
    }

    #[test]
    fn right_to_left_by_the_first_letter() {
        assert!(is_rtl("مرحبا"));
        assert!(is_rtl("12 שלום"));
        assert!(!is_rtl("abc مرحبا"));
        assert!(!is_rtl("ไทย"));
    }

    #[test]
    fn takes_a_face_out_of_a_collection() {
        // A collection of two faces of one table each.
        let mut ttc = b"ttcf\0\x01\0\0\0\0\0\x02".to_vec();
        ttc.extend(20u32.to_be_bytes());
        ttc.extend(48u32.to_be_bytes());
        for (at, tag) in [(76u32, b"AAAA"), (80, b"BBBB")] {
            ttc.extend(b"\0\x01\0\0\0\x01\0\x10\0\0\0\0");
            ttc.extend(tag);
            ttc.extend(0u32.to_be_bytes());
            ttc.extend(at.to_be_bytes());
            ttc.extend(3u32.to_be_bytes());
        }
        ttc.extend(b"abc\0xyz\0");
        let face = face_of_collection(&ttc, 1).unwrap();
        assert_eq!(&face[12..16], b"BBBB");
        assert_eq!(&face[20..24], &28u32.to_be_bytes());
        assert_eq!(&face[28..], b"xyz\0");
        assert!(face_of_collection(&ttc, 2).is_none());
    }
}
