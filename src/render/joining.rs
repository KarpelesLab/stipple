//! Cursive joining: the form each letter of a joining script takes, worked
//! out from Unicode's `Joining_Type` (`ArabicShaping.txt`, through `intl`,
//! which keeps Unicode 17's) as HarfBuzz works it out, so the font's
//! `isol`, `init`, `medi` and `fina` (and Syriac's `fin2`, `fin3` and
//! `med2`) can be applied each to the letters that take that form.
//!
//! Marks and other transparent characters (`Joining_Type` T: what Unicode
//! lists so, and every other nonspacing or enclosing mark and format
//! character) take no form and don't stand between two letters; a ZERO
//! WIDTH JOINER joins on both sides (it is join-causing, like the tatweel)
//! and a ZERO WIDTH NON-JOINER on neither.

use intl::unicode::script::Script;
use intl::unicode::{JoiningGroup, JoiningType, joining_group, joining_type};

/// The form a letter takes, in the order HarfBuzz applies their features.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Form {
    Isol,
    Fina,
    Fin2,
    Fin3,
    Medi,
    Med2,
    Init,
}

impl Form {
    /// Every form, in the order their features are applied.
    pub(super) const ALL: [Form; 7] = [
        Form::Isol,
        Form::Fina,
        Form::Fin2,
        Form::Fin3,
        Form::Medi,
        Form::Med2,
        Form::Init,
    ];

    /// The feature that gives the form.
    pub(super) fn feature(self) -> [u8; 4] {
        match self {
            Form::Isol => *b"isol",
            Form::Fina => *b"fina",
            Form::Fin2 => *b"fin2",
            Form::Fin3 => *b"fin3",
            Form::Medi => *b"medi",
            Form::Med2 => *b"med2",
            Form::Init => *b"init",
        }
    }

    /// The glyph mask bit of the letters that take the form.
    pub(super) const fn mask(self) -> u32 {
        1 << self as u32
    }
}

/// Whether text of `script` is joined, as HarfBuzz joins it (its Arabic
/// shaper's scripts, and those of the Universal Shaping Engine that it
/// joins the same way).
pub(super) fn joins(script: Script) -> bool {
    matches!(
        script,
        Script::Arabic
            | Script::Syriac
            | Script::Mongolian
            | Script::Nko
            | Script::PhagsPa
            | Script::Mandaic
            | Script::Manichaean
            | Script::PsalterPahlavi
            | Script::Adlam
            | Script::HanifiRohingya
            | Script::Sogdian
            | Script::OldUyghur
            | Script::Chorasmian
    )
}

/// The columns of [`STATES`]: how a character joins. `None` for a
/// transparent one.
fn class(c: char) -> Option<usize> {
    const U: usize = 0;
    const L: usize = 1;
    const R: usize = 2;
    const D: usize = 3;
    const ALAPH: usize = 4;
    const DALATH_RISH: usize = 5;
    Some(match joining_type(c) {
        JoiningType::Transparent => return None,
        JoiningType::NonJoining => U,
        JoiningType::LeftJoining => L,
        JoiningType::DualJoining | JoiningType::JoinCausing => D,
        JoiningType::RightJoining => match joining_group(c) {
            JoiningGroup::Alaph => ALAPH,
            JoiningGroup::DalathRish => DALATH_RISH,
            _ => R,
        },
    })
}

/// A step of [`STATES`]: the form the letter before takes (if it
/// changes), the form this one takes, and the next state.
type Step = (Option<Form>, Option<Form>, u8);

/// HarfBuzz's joining state machine (`arabic_state_table`): in each state
/// and for each [class](class) of the next letter, the form the letter
/// before takes (if it changes), the form this one takes, and the next
/// state. States: 0, after a letter that doesn't join; 1, after one that
/// joins only on its right (or an isolated ALAPH); 2, after a letter in
/// its isolated form that would join on its left; 3, after one in its
/// final form that would; 4, after a final ALAPH; 5, after a FIN2 or FIN3
/// ALAPH; 6, after DALATH or RISH.
const STATES: [[Step; 6]; 7] = {
    use Form::*;
    const N: Option<Form> = None;
    const fn f(form: Form) -> Option<Form> {
        Some(form)
    }
    [
        // U, L, R, D, ALAPH, DALATH_RISH
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (N, f(Isol), 1),
            (N, f(Isol), 2),
            (N, f(Isol), 1),
            (N, f(Isol), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (N, f(Isol), 1),
            (N, f(Isol), 2),
            (N, f(Fin2), 5),
            (N, f(Isol), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (f(Init), f(Fina), 1),
            (f(Init), f(Fina), 3),
            (f(Init), f(Fina), 4),
            (f(Init), f(Fina), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (f(Medi), f(Fina), 1),
            (f(Medi), f(Fina), 3),
            (f(Medi), f(Fina), 4),
            (f(Medi), f(Fina), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (f(Med2), f(Isol), 1),
            (f(Med2), f(Isol), 2),
            (f(Med2), f(Fin2), 5),
            (f(Med2), f(Isol), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (f(Isol), f(Isol), 1),
            (f(Isol), f(Isol), 2),
            (f(Isol), f(Fin2), 5),
            (f(Isol), f(Isol), 6),
        ],
        [
            (N, N, 0),
            (N, f(Isol), 2),
            (N, f(Isol), 1),
            (N, f(Isol), 2),
            (N, f(Fin3), 5),
            (N, f(Isol), 6),
        ],
    ]
};

/// The form each of `chars` takes, `None` for those that take none (what
/// doesn't join, and the transparent characters). Mongolian's free
/// variation selectors take the form of the letter before them, whose
/// variant they pick in the font's lookups for that form.
pub(super) fn forms(chars: &[char], script: Script) -> Vec<Option<Form>> {
    let mut out = vec![None; chars.len()];
    let mut prev: Option<usize> = None;
    let mut state = 0usize;
    for (i, &c) in chars.iter().enumerate() {
        let Some(class) = class(c) else {
            continue;
        };
        let (before, this, next) = STATES[state][class];
        if let (Some(form), Some(p)) = (before, prev) {
            out[p] = Some(form);
        }
        out[i] = this;
        prev = Some(i);
        state = usize::from(next);
    }
    if script == Script::Mongolian {
        for i in 1..chars.len() {
            if matches!(chars[i], '\u{180B}'..='\u{180D}' | '\u{180F}') {
                out[i] = out[i - 1];
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use Form::*;

    fn of(text: &str, script: Script) -> Vec<Option<Form>> {
        forms(&text.chars().collect::<Vec<_>>(), script)
    }

    #[test]
    fn arabic_letters_join_by_their_joining_type() {
        // BEH TEH: init, fina. ALEF joins on its right only: BEH ALEF BEH
        // is init, fina, isol.
        assert_eq!(of("بت", Script::Arabic), [Some(Init), Some(Fina)]);
        assert_eq!(
            of("باب", Script::Arabic),
            [Some(Init), Some(Fina), Some(Isol)]
        );
        // Three dual-joining letters: init, medi, fina.
        assert_eq!(
            of("بتث", Script::Arabic),
            [Some(Init), Some(Medi), Some(Fina)]
        );
    }

    /// Persian and Urdu letters that have no presentation form join too.
    #[test]
    fn letters_without_presentation_forms_join() {
        // GAF (U+06AF) HEH GOAL (U+06C1) YEH BARREE (U+06D2).
        assert_eq!(
            of("\u{6AF}\u{6C1}\u{6D2}", Script::Arabic),
            [Some(Init), Some(Medi), Some(Fina)]
        );
    }

    #[test]
    fn marks_are_transparent_and_joiners_count() {
        // BEH KASRA TEH: the mark takes no form and doesn't break the join.
        assert_eq!(
            of("ب\u{650}ت", Script::Arabic),
            [Some(Init), None, Some(Fina)]
        );
        // ZWNJ between them: two isolated letters; ZWJ after the last: it
        // joins on to the joiner.
        assert_eq!(
            of("ب\u{200C}ت", Script::Arabic),
            [Some(Isol), None, Some(Isol)]
        );
        assert_eq!(of("ب\u{200D}", Script::Arabic)[0], Some(Init));
    }

    /// Syriac's ALAPH takes its own final forms after letters that join and
    /// don't, and its medial one after a final form.
    #[test]
    fn syriac_alaph_takes_its_own_forms() {
        // BETH ALAPH: BETH init, ALAPH fina. RISH ALAPH: ALAPH fin3. ALAPH
        // after a space: isol.
        assert_eq!(of("ܒܐ", Script::Syriac), [Some(Init), Some(Fina)]);
        assert_eq!(of("ܪܐ", Script::Syriac), [Some(Isol), Some(Fin3)]);
        assert_eq!(of("ܠܐ", Script::Syriac)[1], Some(Fina));
        assert_eq!(of("ܐ", Script::Syriac), [Some(Isol)]);
    }

    #[test]
    fn mongolian_variation_selectors_take_their_letters_form() {
        // A FVS1 after the first letter of a word.
        assert_eq!(
            of("ᠠ\u{180B}ᠠ", Script::Mongolian),
            [Some(Init), Some(Init), Some(Fina)]
        );
    }
}
