//! Game-system alias expansion: short user-facing syntax → canonical dice expression.
//!
//! [`expand_alias`] is called by the parser before any other processing.  If
//! the raw input matches a known alias pattern it is rewritten into a standard
//! `NdS [modifiers]` expression (or a multi-roll expression for systems that
//! need it) and parsing continues normally.
//!
//! Lookup order matters: Mothership's `+ms`/`-ms` are tried first, then the
//! parameterized patterns in `expand_parameterized_alias` (in source order),
//! then the fixed `STATIC_ALIASES` table.  `roll_syntax.md` is the full list
//! of aliases and what each expands to.  Every pattern is a `Lazy<Regex>`,
//! compiled once on first use.
//!
//! # Adding a new alias
//!
//! 1. Check `roll_syntax.md` — the new prefix must not be a prefix of, or
//!    prefixed by, any existing identifier (prefix-matching conflicts are silent
//!    and hard to debug).
//! 2. Add a `Lazy<Regex>` static near the top of this file.
//! 3. Add the expansion where it belongs in the lookup order above.
//! 4. A new game system then continues through the remaining steps in
//!    `dice/mod.rs` ("Adding a new game system"), ending with `roll_syntax.md`.

use super::ALIEN_MAX_STRESS;
use once_cell::sync::Lazy;
use regex::{Captures, Regex};
use std::cmp::Ordering;
use std::collections::HashMap;

// Every pattern is compiled once, on first use. Never compile one per call:
// see the regex note in AGENTS.md.
// Trailing math as `DH_REGEX` takes it: with only one `±N` in the pattern,
// `gbs 1d8 * 2` fell back to bare `gbs` (1d20) with the 1d8 as an extra
// operand, adding a hidden d20 to the damage. The count is optional: `gb d8`
// is one die, as everywhere else (it rolled a d20 and read `d8` as "drop 8").
// Added dice may omit the count too: `gb 1d8 + d6` rolls as `gb 1d8 + 1d6`.
static GB_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(gbs?)\s+([0-9]*)d([0-9]+)((?:\s*[-+*/]\s*(?:[0-9]*d[0-9]+|[0-9]+))*)$")
        .expect("Failed to compile GB_DICE_REGEX")
});

// Dice after a keyword that takes them (`gb 1d8`, `dh 4d10`, `wng 4d6`) that its
// alias can't read (`gb 1d8 k1`, `dh 2d10 k1`). Without a refusal the parser
// expands the bare keyword (`1d20 gb`, `1d10 dh`, `1d6 wng`) and adds the typed
// dice to it as an operand: the damage silently included a d20, and a keep
// written after the dice kept the keyword's one die.
static KEYWORD_DICE_UNREADABLE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(gbs?|dh|wng(?:\s+w[0-9]+)?(?:\s+dn[0-9]+)?)\s+[0-9]*d[0-9]")
        .expect("Failed to compile KEYWORD_DICE_UNREADABLE_REGEX")
});

// The same with a modifier in front of the dice: `gb k2 3d8`, or `wng e2 4d6`
// for `wng w2 4d6` (neighbouring keys). `dh` is left out on purpose.
static KEYWORD_MODIFIER_FIRST_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(gbs?|wng(?:\s+w[0-9]+)?(?:\s+dn[0-9]+)?)\s+(?:(?:adv|dis|irg|irx|ie|ir|rg|rx|kl|km|tl|[bdefikrt])[0-9]*\s*)+[0-9]*d[0-9]",
    )
    .expect("Failed to compile KEYWORD_MODIFIER_FIRST_REGEX")
});

// Dice after an alias that rolls its own (`hsh 3d6`, `sil 3d6`, `mm 3d6`,
// `conan 2d20`): the alias rolled its dice and the typed ones were added on top,
// so `hsh 3d6` rolled six dice and `hsk 2d6` three.
static OWN_DICE_KEYWORD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(hs[nkh]|sil|mm|mnm|conan|age)\s+[0-9]*d[0-9]")
        .expect("Failed to compile OWN_DICE_KEYWORD_REGEX")
});

static GB_SIMPLE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(gbs?)(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile GB_SIMPLE_REGEX")
});

// `wng` and `dh` take trailing math (`+ 2`, `* 1d6`). Without it in the
// pattern, `dh 4d10 + 2` fell back to bare `dh` (1d10) with the 4d10 as an
// extra operand, rolling 5 dice with no explosion. `wng` matches only its mode
// keywords after `!`: matching any word swallowed comments (`wng 4d6 !hi`).
static WNG_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^wng(?:\s+w([0-9]+))?(?:\s+dn([0-9]+))?\s+([0-9]*)d([0-9]+)((?:\s*[-+*/]\s*(?:[0-9]*d[0-9]+|[0-9]+))*)(?:\s*!\s*(soak|exempt|dmg))?$",
    )
    .expect("Failed to compile WNG_REGEX")
});

/// A Wrath & Glory pool written as a bare number (`wng 4`, `wng dn3 4 !soak`,
/// `wng 4 + 1d6`), with its wrath and difficulty, any math after it and its
/// mode: the pool is written as dice.
static WNG_BARE_POOL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^wng((?:\s+w[0-9]+)?(?:\s+dn[0-9]+)?)\s+([0-9]+)((?:\s*[-+*/]\s*[0-9]*d?[0-9]+)*)(?:\s*!\s*(soak|exempt|dmg))?$",
    )
        .expect("Failed to compile WNG_BARE_POOL_REGEX")
});

/// An operator, to space out math glued to a word
static OPERATOR_GLUE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[-+*/]").expect("Failed to compile OPERATOR_GLUE_REGEX"));

/// A Wrath & Glory difficulty written before the wrath count (`wng dn3 w2 4d6`),
/// and the rest of the roll, if any. The alias reads the wrath count first.
static WNG_SWAPPED_MODES_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^wng\s+(dn[0-9]+)\s+(w[0-9]+)(\s.+)?$")
        .expect("Failed to compile WNG_SWAPPED_MODES_REGEX")
});

/// A Wrath & Glory roll split into its wrath and difficulty, the rest, and its
/// mode, to tell a missing or spaced pool (`wng w2`, `wng w2 5 d6`) apart
static WNG_PARTS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^wng((?:\s+w[0-9]+)?(?:\s+dn[0-9]+)?)(.*?)(\s*!\s*(?:soak|exempt|dmg))?$")
        .expect("Failed to compile WNG_PARTS_REGEX")
});

/// Dice, with any space inside them (`5 d6`, `4d 6`, `d 6`), and anything after them
static SPLIT_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]*)(\s*)d(\s*)([0-9]+)(.*)$").expect("Failed to compile SPLIT_DICE_REGEX")
});

/// Dice with a space inside them anywhere in a roll (`+ 2 d6`, `+ 2d 6`). The
/// word boundary keeps the sides of `3d8 d6` from reading as a dice count.
static SLIPPED_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(?:[0-9]+\s+d\s*|[0-9]*d\s+)[0-9]+")
        .expect("Failed to compile SLIPPED_DICE_REGEX")
});

/// Math after a Wrath & Glory pool that the roll takes: added dice only
static WNG_ADDED_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?:\s*\+\s*[0-9]*d[0-9]+)*$").expect("Failed to compile WNG_ADDED_DICE_REGEX")
});

static SW_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^sw([0-9]+)$").expect("Failed to compile SW_REGEX"));

static WNG_SIMPLE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^wng(?:\s+w([0-9]+))?\s+([0-9]*)d([0-9]+)$")
        .expect("Failed to compile WNG_SIMPLE_REGEX")
});

static COD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)cod([89r]?)(?:\s*([+-]\s*[0-9]+))?$")
        .expect("Failed to compile COD_REGEX")
});

static WOD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)wod([0-9]+)(?:\s*([+-]\s*[0-9]+))?$")
        .expect("Failed to compile WOD_REGEX")
});

static WOD_CANCEL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)wod([0-9]+)c(?:\s*([+-]\s*[0-9]+))?$")
        .expect("Failed to compile WOD_CANCEL_REGEX")
});

static DH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^dh\s+([0-9]*)d([0-9]+)((?:\s*[-+*/]\s*(?:[0-9]*d[0-9]+|[0-9]+))*)$")
        .expect("Failed to compile DH_REGEX")
});

static DF_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)df$").expect("Failed to compile DF_REGEX"));

static WH_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)wh([0-9]+)\+$").expect("Failed to compile WH_REGEX"));

static DD_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^dd([0-9])([0-9])$").expect("Failed to compile DD_REGEX"));

static ADV_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([+-])d([0-9]+)$").expect("Failed to compile ADV_REGEX"));

static PERC_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)d%$").expect("Failed to compile PERC_REGEX"));

static SR_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^sr([0-9]+)$").expect("Failed to compile SR_REGEX"));

static SP_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^sp([0-9]+)(?:t([0-9]+))?$").expect("Failed to compile SP_REGEX"));

static YZ_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)yz$").expect("Failed to compile YZ_REGEX"));

static SNM_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^snm([0-9]+)$").expect("Failed to compile SNM_REGEX"));

static D6S_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^d6s([0-9]+)(\s*\+\s*[0-9]+)?$").expect("Failed to compile D6S_REGEX")
});

static HS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+(?:\.[0-9]+)?)hs([nkh])$").expect("Failed to compile HS_REGEX")
});

static HS_FRAC_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)hs([nkh])([0-9]+)$").expect("Failed to compile HS_FRAC_REGEX")
});

static EX_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^ex([0-9]+)(?:t([0-9]+))?$").expect("Failed to compile EX_REGEX"));

static OL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ol([0-9]{1,2})(?:\s*([ad])([0-9]+))?$").expect("Failed to compile OL_REGEX")
});

// Two advantage or disadvantage levels on one Open Legend roll (`ol5a2 d1`)
static OL_TWO_LEVELS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?:[0-9]+\s*[-+*/]\s*)*ol([0-9]{1,2})\s*([ad])([0-9]+)\s*(a|d|adv|dis)([0-9]+)")
        .expect("Failed to compile OL_TWO_LEVELS_REGEX")
});

// Exalted with custom target and double success: ex5t8ds10 → 5d10 t8ds10
static EX_T_DS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ex([0-9]+)t([0-9]+)ds([0-9]+)$").expect("Failed to compile EX_T_DS_REGEX")
});

// Custom target + double (short form): ex5t8d9 → 5d10 t8ds9
static EX_T_D_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ex([0-9]+)t([0-9]+)d([0-9]+)$").expect("Failed to compile EX_T_D_REGEX")
});

// Exalted with double success short form: ex7d8 → 7d10 t7ds8
static EX_D_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^ex([0-9]+)d([0-9]+)$").expect("Failed to compile EX_D_REGEX"));

static EX_DS_FULL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ex([0-9]+)d([0-9]+)t([0-9]+)$").expect("Failed to compile EX_DS_FULL_REGEX")
});

static EX_DS_SIMPLE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ex([0-9]+)ds([0-9]+)$").expect("Failed to compile EX_DS_SIMPLE_REGEX")
});

static ED_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^ed([0-9]+)$").expect("Failed to compile ED_REGEX"));

static ED4E_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^ed4e([0-9]+)$").expect("Failed to compile ED4E_REGEX"));

// The same step with a space anywhere in it (`ed4 e22`, `ed 4e 22`), also after
// numbers: `5 + ed4 e22` reads `ed4` as its dice, past the alias refusals
static ED4E_SPACED_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?:[0-9]+\s*[-+*/]\s*)*(ed\s*4\s*e\s*[0-9]+)")
        .expect("Failed to compile ED4E_SPACED_REGEX")
});

static DND_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(attack|skill|save)(\s*[+-]\s*[0-9]+)?$").expect("Failed to compile DND_REGEX")
});

// Any number of edge and trouble words: `mm e e e` is three edges. Capping it at
// two left a third `e` to the parser, which read every `e` as a generic explode
// the Marvel roller ignores, so `mm e e e` rolled with no edge at all.
static MM_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^mm(?:\s+[0-9]*[et])*$").expect("Failed to compile MM_REGEX"));

// A Marvel roll followed by math, spaced or glued: `mm e + 5`, `mm e +5`, `mm 2e-1d4`.
// Splitting only on ` + ` left `mm e +5` to the parser, which read the `e` as a
// generic explode the Marvel roller ignores, so the edge was silently lost. The
// math stops before any `;` or `!`: aliases are expanded on the whole input, so
// taking later `;` parts into the math errored or dropped them, and taking the
// `! comment` in lowercased it (`mm +5 ! Fire` showed "fire"). Edges and troubles
// written in the math (`mm + 5 e`, `mm + 5 e + 2`) are taken out of it by
// `split_marvel_words`: left in, the parser read that `e` as a generic explode
// and the edge was lost.
static MM_MATH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(mm(?:\s+[0-9]*[et])*)\s*([-+*/][^;!]*?)\s*$")
        .expect("Failed to compile MM_MATH_REGEX")
});

static CPR_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^cpr(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile CPR_REGEX"));

// Cyberpunk Red damage: cpd3 -> 3d6 cpd. Distinct from `cpr` (the 1d10 skill
// check) at the third character, so neither is a prefix of the other.
static CPD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^cpd([0-9]+)(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile CPD_REGEX")
});

static WIT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^wit(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile WIT_REGEX"));

// Warhammer Fantasy Roleplay 4e: wfrp67 -> 1d100 wfrp67. Difficulty modifiers
// adjust the target rather than the roll (WFRP is roll-under), so `wfrp67 + 20`
// folds into a target of 87 at expansion time rather than reaching the total.
static WFRP_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^wfrp([0-9]+)(?:\s*([+-])\s*([0-9]+))?$").expect("Failed to compile WFRP_REGEX")
});

static TBE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^tbe([0-9]+)(e[0-9]+)?(.*)$").expect("Failed to compile TBE_REGEX"));

static TBE_OPTION_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(?:\s*(simple|easy|medium|challenging|hard|severe)\b|\s*([+-])\s*([0-9]+)|\s+favor([0-9]+)\b)",
    )
    .expect("Failed to compile TBE_OPTION_REGEX")
});

static CS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^cs\s+([0-9]+)(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile CS_REGEX")
});

static BNW_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^bnw([0-9]+)$").expect("Failed to compile BNW_REGEX"));

// A Hero System roll with its dice count after it (`hsn 6`)
static HERO_SPACED_COUNT_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^hs([nkh])\s+([0-9]+(?:\.[0-9]+)?)(?:$|[\s+*/-])")
        .expect("Failed to compile HERO_SPACED_COUNT_REGEX")
});

// The words that start an A5E, Broken Empires, Cypher or Warhammer roll, for
// a roll that starts with one but matched no alias (`alias_shape_refusal`)
static A5E_START_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[+-]?a5e").expect("Failed to compile A5E_START_REGEX"));
// Only with a difficulty word or a spaced expertise (`tbe65 e4`), which plain
// parsing can't read: other Broken Empires mistakes have their own message
// (`favor4`, a repeated `favor`).
static TBE_START_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tbe[0-9].*\b(?:simple|easy|medium|challenging|hard|severe|e[0-9]+)\b")
        .expect("Failed to compile TBE_START_REGEX")
});
static CS_START_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^cs\s+[0-9]").expect("Failed to compile CS_START_REGEX"));
static WH_START_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)wh([0-9]+)\+").expect("Failed to compile WH_START_REGEX"));

// An alias written with a space before its number (`ms 45`, `cd 4`, `conan 4`,
// `sil 3`). Each of these aliases also rolls bare, and a bare number after a roll
// is read as `+ N`, so the spaced form rolled without its number: `ms 45` against
// the default 50, `cd 4` as one die + 4. Only a whole number is glued: in
// `conan 2d20` the number starts a dice term.
static SPACED_ALIAS_NUMBER_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(ms|cd|conan|sil)\s+([0-9]+)\b")
        .expect("Failed to compile SPACED_ALIAS_NUMBER_REGEX")
});

// Exalted's target and double suffixes written apart from the pool (`ex7 t8`,
// `ex7 d8`, `ex7 t8 ds9`): read as general modifiers, `t8` counted on top of the
// pool's own target 7 and `d8` dropped eight dice.
static SPACED_EXALTED_SUFFIX_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(ex[0-9]+)((?:\s*(?:t|ds?)[0-9]+)+)\b")
        .expect("Failed to compile SPACED_EXALTED_SUFFIX_REGEX")
});

// A Conan combined attack written apart (`conan3 cd5`, and `conan 3 cd 5` once
// its numbers are glued): read as a skill roll plus a raw combat token, it
// rolled the d20s and dropped the combat dice without a word.
static SPACED_CONAN_ATTACK_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(conan[0-9]+)\s+(cd[0-9]+)\b")
        .expect("Failed to compile SPACED_CONAN_ATTACK_REGEX")
});

// Open Legend's advantage or disadvantage apart from the score (`ol5 d1`):
// `OL_REGEX` takes it alone, but with anything after it (`ol5 d1 + 2`) only `ol5`
// was the alias, and `d1` dropped the d20.
static SPACED_OPEN_LEGEND_LEVEL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"\b(ol[0-9]{1,2})\s+([ad][0-9]+)([-+*/;!\s]|$)")
        .expect("Failed to compile SPACED_OPEN_LEGEND_LEVEL_REGEX")
});

/// `dice_text` with spaced alias numbers and suffixes written as the one-word
/// alias they mean: `ms 45` is `ms45`, `ex7 t8` is `ex7t8`, `ol5 d1` is `ol5d1`,
/// `conan3 cd5` is `conan3cd5`. Only for dice text: a label or comment is never rewritten.
pub(crate) fn glue_spaced_alias_numbers(dice_text: &str) -> String {
    let glued = SPACED_ALIAS_NUMBER_REGEX.replace_all(dice_text, "$1$2");
    let glued = SPACED_CONAN_ATTACK_REGEX.replace_all(&glued, "$1$2");
    let glued = SPACED_OPEN_LEGEND_LEVEL_REGEX.replace_all(&glued, "$1$2$3");
    SPACED_EXALTED_SUFFIX_REGEX
        .replace_all(&glued, |captures: &regex::Captures| {
            let suffixes: String = captures[2].split_whitespace().collect();
            format!("{}{suffixes}", &captures[1])
        })
        .into_owned()
}

// The d20 count of a Conan roll, in range or not (`conan12`, `conan 12` glued)
static CONAN_COUNT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^conan([0-9]+)").expect("Failed to compile CONAN_COUNT_REGEX"));

static CONAN_SKILL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^conan([1-9])$").expect("Failed to compile CONAN_SKILL_REGEX"));

// Packed skill test: conan tn12f3 written as one token (conan2tn12f3 = 2d20 tn12f3)
static CONAN_TN_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^conan([1-9])?(tn[0-9]+(?:f[0-9]+)?(?:c[0-9]+)?)$")
        .expect("Failed to compile CONAN_TN_REGEX")
});

/// Whether `input` is a packed Conan skill test (`conan2tn12f3`). Its roll ignores
/// math written after it (a known gap), so a roll set of it with math is refused
/// rather than rolled without the number.
pub(crate) fn is_conan_skill_test(input: &str) -> bool {
    CONAN_TN_REGEX.is_match(input)
}

static CONAN_COMBAT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^cd([0-9]+)$").expect("Failed to compile CONAN_COMBAT_REGEX"));

/// A Conan Target Number with its Focus or Complication range split off by a
/// space (`conan tn12 f3`, `conan4 tn14 f5 c19`), or a number split from its
/// letters (`conan tn 12 f3`, `conan tn12 f 3`), and the rest of the roll
static CONAN_SPACED_OPTIONS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(conan[1-9]?(?:cd[0-9]+)?\s*)(tn\s*[0-9]+(?:f\s*[0-9]+)?(?:c\s*[0-9]+)?)((?:\s+(?:f\s*[0-9]+(?:c\s*[0-9]+)?|c\s*[0-9]+))*)((?:\s|[-+*/]).*)?$",
    )
    .expect("Failed to compile CONAN_SPACED_OPTIONS_REGEX")
});

// Combined attack patterns (conan3cd4 = 3d20 skill + 4d6 combat)
static CONAN_COMBINED_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^conan([1-9])cd([0-9]+)$").expect("Failed to compile CONAN_COMBINED_REGEX")
});

static SIL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^sil([0-9]+)$").expect("Failed to compile SIL_REGEX"));

// D6 Legends with no dice, alone or before math (`0d6l`, `0d6l + 2`)
static D6L_ZERO_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^0+d6l(?:$|[\s+*/-])").expect("Failed to compile D6L_ZERO_REGEX"));

static D6L_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)d6l$").expect("Failed to compile D6L_REGEX"));

static VTM5_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^vtm([0-9]+)h([0-9]+)$").expect("Failed to compile VTM5_REGEX"));

static LF_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)lf([0-9]+)([lf]?)$").expect("Failed to compile LF_REGEX"));

// Daggerheart RPG system
static DAGGERHEART_PLAYER_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^dheart$").expect("Failed to compile DAGGERHEART_PLAYER_REGEX"));

static DAGGERHEART_GM_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^dheartgm$").expect("Failed to compile DAGGERHEART_GM_REGEX"));

// A5E: optional advantage/disadvantage sign, bonus, expertise die, then math
// or added dice (`a5e +5 ex1 + 1d4`): Bless adds a d4 to attack rolls and
// saving throws on top of an expertise die. The bonus may be spaced from its
// sign (`a5e + 3 ex2`), as math is everywhere else.
static A5E_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"^(?i)([+-])?a5e\s*([+-]?\s*[0-9]+)?\s*ex([1-3]|4|6|8|10|12|20|100)((?:\s*[-+*/]\s*[0-9]*d?[0-9]+)*)$",
    )
    .expect("Failed to compile A5E_REGEX")
});

static ALIEN_BASIC_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?i)alien([0-9]+)$").expect("Failed to compile ALIEN_BASIC_REGEX"));

static ALIEN_STRESS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?i)alien([0-9]+)s([0-9]+)$").expect("Failed to compile ALIEN_STRESS_REGEX")
});

static ALIEN_PUSH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(?i)alien([0-9]+)s([0-9]+)p$").expect("Failed to compile ALIEN_PUSH_REGEX")
});

static FITD_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(?i)fitd([0-9]+)$").expect("Failed to compile FITD_REGEX"));

static WILD_WORLDS_BASIC_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^ww([0-9]+)$").expect("Failed to compile WILD_WORLDS_BASIC_REGEX"));

static WILD_WORLDS_CUT_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^ww([0-9]+)c([0-9]+)$").expect("Failed to compile WILD_WORLDS_CUT_REGEX")
});

static MNM_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^mnm(?:\s*([+-]\s*[0-9]+))?$").expect("Failed to compile MNM_REGEX"));

static MS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([+-])?ms([0-9]+)?((?:\s*[+-]\s*[0-9]+)*)$").expect("Failed to compile MS_REGEX")
});

static MS_BONUS_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"([+-])\s*([0-9]+)").expect("Failed to compile MS_BONUS_REGEX"));

static DP_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)dp$").expect("Failed to compile DP_REGEX"));

// Essence20: optional Edge/Snag sign, skill die, optional specialization `s`,
// optional flat modifier — `ess1d8`, `essd8`, `ess2d8s`, `+ess3d6`, `-ess1d10 +2`
static ESS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([+-])?ess([0-9]*)d([0-9]+)(s)?(?:\s*([+-]\s*[0-9]+))?$")
        .expect("Failed to compile ESS_REGEX")
});

// The Darkest House: rating, optional Boon (`b`) / Bane (`n`), optional
// "call upon the house" (`c`), optional flat modifier —
// `tdh4`, `tdh4b`, `tdh4n`, `tdh4c`, `tdh4bc`, `tdh4 +1`
static TDH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tdh([0-9]+)([bn])?(c)?(?:\s*([+-]\s*[0-9]+))?$")
        .expect("Failed to compile TDH_REGEX")
});

// Aliases with no parameters, matched on the whole input
static STATIC_ALIASES: Lazy<HashMap<&'static str, &'static str>> = Lazy::new(|| {
    let mut aliases = HashMap::new();
    aliases.insert("age", "2d6 + 1d6");
    aliases.insert("dndstats", "6 4d6 k3");
    aliases.insert("hsn", "1d6 hsn");
    aliases.insert("hsk", "1d6 hsk");
    aliases.insert("hsh", "3d6 hsh");
    aliases.insert("conan", "2d20 conan");
    aliases.insert("cd", "1d6 cd");
    aliases.insert("sil", "1d6 sil1");
    aliases.insert("dp", "1d6 plot");
    aliases
});

pub fn expand_alias(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();

    // Handle Mothership advantage/disadvantage patterns FIRST (before parameterized)
    // This matches +ms, -ms, +ms45, -ms45, etc.
    if let Some(result) = expand_mothership_alias(&input) {
        return Some(result);
    }

    // Handle parameterized aliases
    if let Some(result) = expand_parameterized_alias(&input) {
        return Some(result);
    }

    // Check static aliases
    if let Some(&static_result) = STATIC_ALIASES.get(input.as_str()) {
        return Some(static_result.to_string());
    }

    None
}

// Helper function to reduce duplication in Hero System dice processing
fn process_hero_system_dice(
    dice_count_str: &str,
    _damage_type: &str,
    dice_type: &str,
) -> Option<String> {
    if let Ok(dice_count) = dice_count_str.parse::<f64>() {
        let whole_dice = dice_count.floor() as u32;
        let has_fractional = dice_count.fract() > 0.0;

        if whole_dice == 0 && has_fractional {
            return Some(format!("1d3 {dice_type}"));
        }

        let dice_expr = if has_fractional {
            format!("{whole_dice}d6 {dice_type} + 1d3")
        } else {
            format!("{whole_dice}d6 {dice_type}")
        };
        return Some(dice_expr);
    }
    None
}

// Helper function to reduce duplication in Exalted double-success alias processing.
// `target` is None for the short forms that use the default success target of 7.
// Output format is intentionally unchanged: {count}d10 t{target}ds{double}
fn process_exalted_pool(count: &str, target: Option<&str>, double: &str) -> Option<String> {
    // Validate dice count
    match count.parse::<u32>() {
        Ok(0) | Err(_) => return None,
        Ok(_) => {}
    }

    // Validate target
    let target_num = match target {
        Some(target) => match target.parse::<u32>() {
            Ok(num) if num > 0 && num <= 10 => num,
            _ => return None,
        },
        None => 7,
    };

    // Validate double (must be >= target)
    let double_num = match double.parse::<u32>() {
        Ok(num) if num > 0 && num <= 10 && num >= target_num => num,
        _ => return None,
    };

    Some(format!("{count}d10 t{target_num}ds{double_num}"))
}

fn expand_parameterized_alias(input: &str) -> Option<String> {
    // Handle Alien RPG aliases first
    if let Some(alien_result) = expand_alien_alias(input) {
        return Some(alien_result);
    }

    // Handle Daggerheart RPG aliases
    if DAGGERHEART_PLAYER_REGEX.is_match(input) {
        return Some("2d12 dheart".to_string());
    }

    if DAGGERHEART_GM_REGEX.is_match(input) {
        return Some("1d20".to_string());
    }

    // Handle percentile advantage/disadvantage FIRST before general advantage/disadvantage
    if input == "+d%" {
        return Some("2d10 kl1 * 10 + 1d10 - 10".to_string());
    }
    if input == "-d%" {
        return Some("2d10 k1 * 10 + 1d10 - 10".to_string());
    }

    // Handle standalone wng and dh first
    if input == "wng" {
        return Some("1d6 wng".to_string());
    }

    // Same as `dh 1d10`: without `ie10`, a bare `dh` never reached Righteous Fury
    if input == "dh" {
        return Some("1d10 ie10 dh".to_string());
    }

    // Handle Mutants & Masterminds aliases
    if let Some(captures) = MNM_REGEX.captures(input) {
        let modifier = captures.get(1).map(|m| m.as_str()).unwrap_or("");
        if modifier.is_empty() {
            return Some("1d20 mnm".to_string());
        } else {
            // Clean up the modifier string (remove extra spaces)
            let clean_modifier = modifier.replace(' ', "");
            return Some(format!("1d20{} mnm", clean_modifier));
        }
    }

    // Check for A5E (Level Up Advanced 5th Edition) aliases
    if let Some(a5e_result) = expand_a5e_alias(input) {
        return Some(a5e_result);
    }

    // Handle Wild Words RPG aliases
    if let Some(wild_words_result) = expand_wild_words_alias(input) {
        return Some(wild_words_result);
    }

    // Handle Open Legend RPG aliases
    if let Some(open_legend_result) = expand_open_legend_alias(input) {
        return Some(open_legend_result);
    }

    // Handle Essence20 aliases (before `ex`/`ed`, which share no prefix but sit
    // in the same alphabetical neighbourhood)
    if let Some(essence20_result) = expand_essence20_alias(input) {
        return Some(essence20_result);
    }

    // Handle The Darkest House aliases
    if let Some(darkest_house_result) = expand_darkest_house_alias(input) {
        return Some(darkest_house_result);
    }

    if let Some(captures) = SR_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d6 t5 shadowrun{count}"));
    }

    // Handle Hero System fractional dice properly
    if let Some(captures) = HS_REGEX.captures(input) {
        let dice_count_str = &captures[1];
        let damage_type = &captures[2];

        match damage_type {
            "n" => {
                // Normal damage - XdY
                return process_hero_system_dice(dice_count_str, damage_type, "hsn");
            }
            "k" => {
                // Killing damage - XdY
                return process_hero_system_dice(dice_count_str, damage_type, "hsk");
            }
            "h" => {
                // To hit roll - always 3d6 regardless of the number (Hero System standard)
                return Some("3d6 hsh".to_string());
            }
            _ => return None,
        }
    }

    // Godbound system - full dice expressions (gb 3d8, gbs 2d10, etc.)
    if let Some(captures) = GB_DICE_REGEX.captures(input) {
        let gb_type = &captures[1];
        let count = count_or_one(&captures[2]);
        let sides = &captures[3];
        let math = trailing_math(captures.get(4));

        return Some(format!("{count}d{sides} {gb_type}{math}"));
    }

    // Godbound system - simple modifiers (gb+5, gbs-2, etc.)
    if let Some(captures) = GB_SIMPLE_REGEX.captures(input) {
        let gb_type = &captures[1];
        let modifier = captures.get(2).map(|m| m.as_str().trim()).unwrap_or("");
        return Some(format!("1d20 {gb_type}{modifier}"));
    }

    // Wrath & Glory (wng 4d6, wng dn2 4d6, wng 4d6 !soak)
    if let Some(captures) = WNG_REGEX.captures(input) {
        let wrath_count = captures.get(1).map(|m| m.as_str()).unwrap_or("1");
        let difficulty = captures.get(2).map(|m| m.as_str());
        let count = count_or_one(&captures[3]);
        let sides = &captures[4];
        let math = trailing_math(captures.get(5));
        let special = captures.get(6).map(|m| m.as_str());

        // Soak (Determination), damage and exempt rolls count Icons with no
        // Wrath Die. Core Rulebook v2.1: Damage "Roll your ED dice pool and add
        // the Icons in the result" (p.183); Determination "Count the total
        // Icons" (p.196); the Wrath Die belongs to Skill and Attribute Tests
        // (p.162). They used to total the dice, keeping a wrath die.
        let wrath = match special {
            Some("soak" | "exempt" | "dmg") => "0",
            _ => wrath_count,
        };
        let mode = match difficulty {
            Some(dn) => format!("wngw{wrath}dn{dn}"),
            None => format!("wngw{wrath}"),
        };
        return Some(format!("{count}d{sides} {mode}{math}"));
    }

    // Simple wng pattern (wng 4d6)
    if let Some(captures) = WNG_SIMPLE_REGEX.captures(input) {
        let wrath_count = captures.get(1).map(|m| m.as_str()).unwrap_or("1");
        let count = count_or_one(&captures[2]);
        let sides = &captures[3];
        return Some(format!("{count}d{sides} wngw{wrath_count}"));
    }

    // Chronicles of Darkness (4cod -> 4d10 t8 ie10)
    if let Some(captures) = COD_REGEX.captures(input) {
        let count = &captures[1];
        let variant = captures.get(2).map_or("", |m| m.as_str());
        let modifier_part = trailing_math(captures.get(3));

        return Some(match variant {
            "8" => format!("{count}d10 t8 ie8{modifier_part}"), // 8-again
            "9" => format!("{count}d10 t8 ie9{modifier_part}"), // 9-again
            "r" => format!("{count}d10 t8 ie10 r7{modifier_part}"), // rote quality
            _ => format!("{count}d10 t8 ie10{modifier_part}"),  // standard
        });
    }

    // World of Darkness with cancel (4wod8c -> 4d10 f1 t8 c)
    if let Some(captures) = WOD_CANCEL_REGEX.captures(input) {
        let (count, difficulty) = (&captures[1], &captures[2]);
        return Some(format!(
            "{count}d10 f1 t{difficulty} c{}",
            trailing_math(captures.get(3))
        ));
    }

    // World of Darkness (4wod8 -> 4d10 f1 t8)
    if let Some(captures) = WOD_REGEX.captures(input) {
        let (count, difficulty) = (&captures[1], &captures[2]);
        return Some(format!(
            "{count}d10 f1 t{difficulty}{}",
            trailing_math(captures.get(3))
        ));
    }

    // Dark Heresy (dh 4d10 -> 4d10 ie10)
    if let Some(captures) = DH_REGEX.captures(input) {
        let count = count_or_one(&captures[1]);
        let sides = &captures[2];
        let math = trailing_math(captures.get(3));
        return Some(format!("{count}d{sides} ie{sides} dh{math}"));
    }

    // Fudge dice (3df -> 3d3 fudge)
    if let Some(captures) = DF_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d3 fudge"));
    }

    // Warhammer (3wh4+ -> 3d6 t4)
    if let Some(captures) = WH_REGEX.captures(input) {
        let count = &captures[1];
        let target = &captures[2];
        return Some(format!("{count}d6 t{target}"));
    }

    // Double digit (dd34 -> (1d3 * 10) + 1d4)
    if let Some(captures) = DD_REGEX.captures(input) {
        let tens = &captures[1];
        let ones = &captures[2];
        return Some(format!("1d{tens} * 10 + 1d{ones}"));
    }

    // General advantage/disadvantage (+d20, -d20, etc.) but NOT +d% or -d%
    if let Some(captures) = ADV_REGEX.captures(input) {
        let modifier = &captures[1];
        let sides = &captures[2];

        return Some(match modifier {
            "+" => format!("2d{sides} k1"),  // advantage
            "-" => format!("2d{sides} kl1"), // disadvantage
            _ => return None,
        });
    }

    // Simple percentile (xd% -> xd100)
    if let Some(captures) = PERC_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d100"));
    }

    // Storypath (sp4 -> 4d10 t8 ie10, sp4t7 -> 4d10 t7 ie10)
    if let Some(captures) = SP_REGEX.captures(input) {
        let count = &captures[1];
        let target = captures.get(2).map_or("8", |m| m.as_str());
        return Some(format!("{count}d10 t{target} ie10"));
    }

    // Year Zero (6yz -> 6d6 t6)
    if let Some(captures) = YZ_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d6 t6"));
    }

    // Sunsails New Millennium (snm5 -> 5d6 ie6 t4)
    if let Some(captures) = SNM_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d6 ie6 t4"));
    }

    // D6 System (d6s4 -> 1d1 d6s4: the D6System modifier rolls the real dice)
    if let Some(captures) = D6S_REGEX.captures(input) {
        let count = &captures[1];
        let pips = captures.get(2).map_or("", |m| m.as_str());

        // Use a dummy roll that triggers the D6System modifier
        return Some(format!("1d1 d6s{count}{pips}"));
    }

    // Alternative Hero System notation with explicit fractional dice (2hsk1 = 2.5d6 killing)
    if let Some(captures) = HS_FRAC_REGEX.captures(input) {
        let dice_count = &captures[1];
        let damage_type = &captures[2];
        let fraction = &captures[3];

        return Some(match (damage_type, fraction) {
            ("k" | "n", "1") => {
                // +0.5 dice: 2hsk1 = 2.5hsk and 2hsn1 = 2.5hsn, expanded the
                // same way, so `0hsk1` is ½d6 killing (`1d3 hsk`) just as
                // `0hsn1` is ½d6 normal. `hsk` goes on the main dice: written
                // after the 1d3 it was parsed as part of that operand, so BODY
                // and STUN came from the half die alone. 2hsn1 used to drop the
                // half die and roll plain 2d6.
                let kind = if damage_type == "k" { "hsk" } else { "hsn" };
                return process_hero_system_dice(&format!("{dice_count}.5"), damage_type, kind);
            }
            // Other digits after `hsn`/`hsk` mean nothing; refused by
            // hero_fraction_refusal (`2hsn2` rolled plain 2d6 and lost the digit)
            ("h", _) => {
                // Healing ignores fraction modifier
                if let Ok(count) = dice_count.parse::<u32>() {
                    format!("{count}d6 + {count}")
                } else {
                    format!("{dice_count}d6 + {dice_count}")
                }
            }
            _ => return None,
        });
    }

    // Plot dice (3dp -> 3d6 plot)
    if let Some(captures) = DP_REGEX.captures(input) {
        let count = &captures[1];
        return Some(format!("{count}d6 plot"));
    }

    // 1. Handle ex5t8ds10 → 5d10 t8ds10 (custom target + double, long form)
    if let Some(captures) = EX_T_DS_REGEX.captures(input) {
        return process_exalted_pool(&captures[1], Some(&captures[2]), &captures[3]);
    }

    // 2. Handle ex5t8d9 → 5d10 t8ds9 (custom target + double, short form)
    if let Some(captures) = EX_T_D_REGEX.captures(input) {
        return process_exalted_pool(&captures[1], Some(&captures[2]), &captures[3]);
    }

    // 3. Handle ex7d8 → 7d10 t7ds8 (simple double, short form)
    if let Some(captures) = EX_D_REGEX.captures(input) {
        return process_exalted_pool(&captures[1], None, &captures[2]);
    }

    // 4. Handle ex10d8t6 → 10d10 t6ds8 (explicit double and target, reversed)
    if let Some(captures) = EX_DS_FULL_REGEX.captures(input) {
        return process_exalted_pool(&captures[1], Some(&captures[3]), &captures[2]);
    }

    // 5. Handle ex5ds9 → 5d10 t7ds9 (simple double, long form)
    if let Some(captures) = EX_DS_SIMPLE_REGEX.captures(input) {
        return process_exalted_pool(&captures[1], None, &captures[2]);
    }

    // 6. Handle ex5, ex5t8 → old format (BACKWARD COMPATIBLE)
    if let Some(captures) = EX_REGEX.captures(input) {
        let count = &captures[1];
        let target = captures.get(2).map_or("7", |m| m.as_str());

        // Validate dice count
        if let Ok(count_num) = count.parse::<u32>() {
            if count_num == 0 {
                return None;
            }
        } else {
            return None;
        }

        // Validate target
        if let Ok(target_num) = target.parse::<u32>() {
            if target_num == 0 || target_num > 10 {
                return None;
            }
        } else {
            return None;
        }

        // IMPORTANT: Keep old format for backward compatibility!
        return Some(format!("{count}d10 t{target} t10"));
    }

    // Earthdawn system (ed1 through ed50)
    if let Some(captures) = ED_REGEX.captures(input) {
        let step: u32 = captures[1].parse().ok()?;
        if (1..=50).contains(&step) {
            return Some(get_earthdawn_step(step));
        }
    }

    // Earthdawn 4th edition (ed4e1 through ed4e100)
    if let Some(captures) = ED4E_REGEX.captures(input) {
        let step: u32 = captures[1].parse().ok()?;
        if (1..=100).contains(&step) {
            return Some(get_earthdawn_4e_step(step));
        }
    }

    // DnD style rolls with modifiers (attack +10, skill -4, save +2)
    if let Some(captures) = DND_REGEX.captures(input) {
        let _roll_type = &captures[1];
        let modifier = captures.get(2).map_or("", |m| m.as_str().trim());
        return Some(format!("1d20{modifier}"));
    }

    // Savage Worlds (sw8 -> special handling for trait + wild dice)
    if let Some(captures) = SW_REGEX.captures(input) {
        let sides: u32 = captures[1].parse().ok()?;
        // Savage Worlds uses even-sided dice from d4 to d12
        if (4..=12).contains(&sides) && sides.is_multiple_of(2) {
            // We need to create an expression that rolls both dice and keeps the highest
            // This requires a different approach than simple addition
            return Some(format!("2d1 sw{sides}"));
        }
    }

    if let Some(result) = expand_marvel_multiverse_alias(input) {
        return Some(result);
    }

    if let Some(captures) = CPR_REGEX.captures(input) {
        return Some(format!("1d10 cpr{}", trailing_math(captures.get(1))));
    }

    if let Some(captures) = CPD_REGEX.captures(input) {
        let dice_count = captures.get(1).map_or("", |m| m.as_str());
        return Some(format!(
            "{dice_count}d6 cpd{}",
            trailing_math(captures.get(2))
        ));
    }

    if let Some(captures) = WIT_REGEX.captures(input) {
        return Some(format!("1d10 wit{}", trailing_math(captures.get(1))));
    }

    if let Some(captures) = WFRP_REGEX.captures(input) {
        let base_target: i64 = captures.get(1)?.as_str().parse().ok()?;

        // A Characteristic or Skill above 100 is not a legal starting target;
        // difficulty modifiers are what push the effective target past it.
        if !(1..=100).contains(&base_target) {
            return None;
        }

        let target = match (captures.get(2), captures.get(3)) {
            (Some(sign), Some(amount)) => {
                // Checked: `wfrp100 + 9223372036854775807` overflowed here
                let amount: i64 = amount.as_str().parse().ok()?;
                if sign.as_str() == "+" {
                    base_target.checked_add(amount)?
                } else {
                    base_target.checked_sub(amount)?
                }
            }
            _ => base_target,
        };

        // A modifier can drive the target to or below zero (a Very Hard test of
        // an unskilled Characteristic). Nothing then succeeds but an 01-05.
        let target = target.clamp(0, i64::from(crate::dice::WFRP_MAX_TARGET));

        return Some(format!("1d100 wfrp{target}"));
    }

    if let Some(captures) = TBE_REGEX.captures(input) {
        let skill: u32 = captures[1].parse().ok()?;
        if skill == 0 {
            return None;
        }

        let mut difficulty = None;
        let mut custom_modifier = None;
        let mut favor = None;
        let mut remaining = captures.get(3)?.as_str();

        while !remaining.trim().is_empty() {
            let option = TBE_OPTION_REGEX.captures(remaining)?;
            if let Some(name) = option.get(1) {
                if difficulty.is_some() {
                    return None;
                }
                difficulty = Some(match name.as_str() {
                    "simple" => 20,
                    "easy" => 10,
                    "medium" => 0,
                    "challenging" => -10,
                    "hard" => -20,
                    "severe" => -30,
                    _ => return None,
                });
            } else if let (Some(sign), Some(amount)) = (option.get(2), option.get(3)) {
                if custom_modifier.is_some() {
                    return None;
                }
                let amount: i32 = amount.as_str().parse().ok()?;
                custom_modifier = Some(if sign.as_str() == "+" {
                    amount
                } else {
                    -amount
                });
            } else {
                let points: u32 = option.get(4)?.as_str().parse().ok()?;
                if favor.is_some() || !(1..=3).contains(&points) {
                    return None;
                }
                favor = Some(points);
            }

            remaining = &remaining[option.get(0)?.end()..];
        }

        // Expertise (`e#`) is passed through for the parser to validate.
        let expertise = captures.get(2).map_or("", |level| level.as_str());
        let mut expansion = format!("1d100 tbe{skill}{expertise}");
        if let Some(modifier) = difficulty.filter(|modifier| *modifier != 0) {
            expansion.push_str(&format!(" {modifier:+}"));
        }
        if let Some(modifier) = custom_modifier.filter(|modifier| *modifier != 0) {
            expansion.push_str(&format!(" {modifier:+}"));
        }
        if let Some(points) = favor {
            expansion.push_str(&format!(" favor{points}"));
        }
        return Some(expansion);
    }

    if let Some(captures) = CS_REGEX.captures(input) {
        let level = &captures[1];
        return Some(format!("1d20 cs{level}{}", trailing_math(captures.get(2))));
    }

    // Brave New World (bnw3 -> 3d6 bnw)
    if let Some(captures) = BNW_REGEX.captures(input) {
        let pool_size = &captures[1];
        return Some(format!("{pool_size}d6 bnw"));
    }

    // Handle the packed skill test first: conan2tn12f3 -> 2d20 conan2 tn12f3
    if let Some(captures) = CONAN_TN_REGEX.captures(input) {
        let dice_count = captures.get(1).map_or("2", |m| m.as_str());
        let test = &captures[2];
        return Some(format!("{dice_count}d20 conan{dice_count} {test}"));
    }

    // Handle Conan combined patterns first (most specific)
    if let Some(captures) = CONAN_COMBINED_REGEX.captures(input) {
        let skill_dice = &captures[1];
        let combat_dice = &captures[2];
        return Some(format!(
            "{skill_dice}d20 conan{skill_dice} {combat_dice}d6 cd{combat_dice}"
        ));
    }

    // Handle Conan skill dice patterns
    if let Some(captures) = CONAN_SKILL_REGEX.captures(input) {
        let dice_count = &captures[1];
        return Some(format!("{dice_count}d20 conan{dice_count}"));
    }

    // Handle Conan combat dice patterns
    if let Some(captures) = CONAN_COMBAT_REGEX.captures(input) {
        let dice_count = &captures[1];
        return Some(format!("{dice_count}d6 cd{dice_count}"));
    }

    if let Some(captures) = SIL_REGEX.captures(input) {
        let dice_count_str = &captures[1];
        let dice_count: u32 = dice_count_str.parse().unwrap_or(0);
        if dice_count == 0 || dice_count > 10 {
            return None; // Invalid dice count, don't expand
        }
        // Expand to dice notation that works with existing parser
        return Some(format!("1d6 sil{dice_count_str}"));
    }

    // D6 Legends (8d6l -> 7d6 t4 + 1d6 t4f1ie6)
    if let Some(captures) = D6L_REGEX.captures(input) {
        let count_str = &captures[1];

        // Validate dice count - must be positive
        if let Ok(count) = count_str.parse::<u32>() {
            if count == 0 {
                return None; // Invalid dice count
            }

            if count == 1 {
                // Special case: 1d6l = wild die only
                return Some("1d6 t4f1ie6".to_string());
            } else {
                // Standard case: count > 1 = (count-1) regular dice + 1 wild die
                return Some(format!("{}d6 t4 + 1d6 t4f1ie6", count - 1));
            }
        }
        return None; // Invalid count format
    }

    // VTM5 - Vampire: The Masquerade 5th Edition (vtm7h2 -> 7d10 vtm5p7h2)
    if let Some(captures) = VTM5_REGEX.captures(input) {
        let pool_size = &captures[1];
        let hunger_dice = &captures[2];

        // Validate ranges
        if let (Ok(pool), Ok(hunger)) = (pool_size.parse::<u32>(), hunger_dice.parse::<u32>())
            && pool > 0
            && pool <= 30
            && hunger <= pool
        {
            return Some(format!("{pool_size}d10 vtm5p{pool_size}h{hunger_dice}"));
        }
    }

    // Lasers & Feelings (2lf4, 2lf4l, 2lf4f)
    if let Some(captures) = LF_REGEX.captures(input) {
        let dice_count_str = &captures[1];
        let target_str = &captures[2];
        let roll_type = captures.get(3).map_or("", |m| m.as_str());

        if let (Ok(dice_count), Ok(target)) =
            (dice_count_str.parse::<u32>(), target_str.parse::<u32>())
        {
            // Validate dice count (reasonable range)
            if dice_count == 0 || dice_count > 20 {
                return None;
            }

            // Validate target (2-5 as per L&F rules)
            if !(2..=5).contains(&target) {
                return None;
            }

            // Determine roll type
            let lf_type = match roll_type {
                "l" => "l", // Explicit Lasers
                "f" => "f", // Explicit Feelings
                _ => "",    // Generic (let user decide)
            };

            return Some(format!("{dice_count}d6 lf{target}{lf_type}"));
        }
    }

    // Forged in the Dark (fitd7 -> 7d6 fitd, fitd0 -> 2d6 fitd0)
    if let Some(captures) = FITD_REGEX.captures(input) {
        let dice_count_str = &captures[1];

        if let Ok(dice_count) = dice_count_str.parse::<u32>() {
            if dice_count == 0 {
                return Some("2d6 fitd0".to_string());
            } else if dice_count <= 10 {
                return Some(format!("{dice_count}d6 fitd"));
            }
        }
        return None; // Invalid dice count
    }

    None
}

// Shared base steps for both Earthdawn editions (steps 1-18 are identical)
static EARTHDAWN_BASE_STEPS: Lazy<HashMap<u32, &'static str>> = Lazy::new(|| {
    let mut steps = HashMap::new();
    steps.insert(1, "1d4 ie - 2");
    steps.insert(2, "1d4 ie - 1");
    steps.insert(3, "1d4 ie");
    steps.insert(4, "1d6 ie");
    steps.insert(5, "1d8 ie");
    steps.insert(6, "1d10 ie");
    steps.insert(7, "1d12 ie");
    steps.insert(8, "2d6 ie");
    steps.insert(9, "1d8 ie + 1d6 ie");
    steps.insert(10, "2d8 ie");
    steps.insert(11, "1d10 ie + 1d8 ie");
    steps.insert(12, "2d10 ie");
    steps.insert(13, "1d12 ie + 1d10 ie");
    steps.insert(14, "2d12 ie");
    steps.insert(15, "1d12 ie + 2d6 ie");
    steps.insert(16, "1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(17, "1d12 ie + 2d8 ie");
    steps.insert(18, "1d12 ie + 1d10 ie + 1d8 ie");
    steps
});

// Earthdawn 1st Edition specific steps (19-50, different from 4E)
static EARTHDAWN_1E_EXTENDED_STEPS: Lazy<HashMap<u32, &'static str>> = Lazy::new(|| {
    let mut steps = HashMap::new();
    steps.insert(19, "1d20 ie + 2d6 ie");
    steps.insert(20, "1d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(21, "1d20 ie + 1d10 ie + 1d6 ie");
    steps.insert(22, "1d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(23, "1d20 ie + 2d10 ie");
    steps.insert(24, "1d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(25, "1d20 ie + 1d12 ie + 1d8 ie + 1d4 ie");
    steps.insert(26, "1d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(27, "1d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(28, "1d20 ie + 2d10 ie + 1d8 ie");
    steps.insert(29, "1d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(30, "1d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(31, "1d20 ie + 1d10 ie + 2d8 ie + 1d6 ie");
    steps.insert(32, "1d20 ie + 2d10 ie + 1d8 ie + 1d6 ie");
    steps.insert(33, "1d20 ie + 2d10 ie + 2d8 ie");
    steps.insert(34, "1d20 ie + 3d10 ie + 1d8 ie");
    steps.insert(35, "1d20 ie + 1d12 ie + 2d10 ie + 1d8 ie");
    steps.insert(36, "2d20 ie + 1d10 ie + 1d8 ie + 1d4 ie");
    steps.insert(37, "2d20 ie + 1d10 ie + 1d8 ie + 1d6 ie");
    steps.insert(38, "2d20 ie + 1d10 ie + 2d8 ie");
    steps.insert(39, "2d20 ie + 2d10 ie + 1d8 ie");
    steps.insert(40, "2d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(41, "2d20 ie + 1d10 ie + 1d8 ie + 2d6 ie");
    steps.insert(42, "2d20 ie + 1d10 ie + 2d8 ie + 1d6 ie");
    steps.insert(43, "2d20 ie + 2d10 ie + 1d8 ie + 1d6 ie");
    steps.insert(44, "2d20 ie + 3d10 ie + 1d8 ie");
    steps.insert(45, "2d20 ie + 3d10 ie + 1d8 ie");
    steps.insert(46, "2d20 ie + 1d12 ie + 2d10 ie + 1d8 ie");
    steps.insert(47, "2d20 ie + 2d10 ie + 2d8 ie + 1d4 ie");
    steps.insert(48, "2d20 ie + 2d10 ie + 2d8 ie + 1d6 ie");
    steps.insert(49, "2d20 ie + 2d10 ie + 3d8 ie");
    steps.insert(50, "2d20 ie + 3d10 ie + 2d8 ie");
    steps
});

// Earthdawn 4th Edition specific steps (19-100, different progression from 1E)
static EARTHDAWN_4E_EXTENDED_STEPS: Lazy<HashMap<u32, &'static str>> = Lazy::new(|| {
    let mut steps = HashMap::new();
    steps.insert(19, "1d20 ie + 2d6 ie");
    steps.insert(20, "1d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(21, "1d20 ie + 2d8 ie");
    steps.insert(22, "1d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(23, "1d20 ie + 2d10 ie");
    steps.insert(24, "1d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(25, "1d20 ie + 2d12 ie");
    steps.insert(26, "1d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(27, "1d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(28, "1d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(29, "1d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(30, "2d20 ie + 2d6 ie");
    steps.insert(31, "2d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(32, "2d20 ie + 2d8 ie");
    steps.insert(33, "2d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(34, "2d20 ie + 2d10 ie");
    steps.insert(35, "2d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(36, "2d20 ie + 2d12 ie");
    steps.insert(37, "2d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(38, "2d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(39, "2d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(40, "2d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(41, "3d20 ie + 2d6 ie");
    steps.insert(42, "3d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(43, "3d20 ie + 2d8 ie");
    steps.insert(44, "3d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(45, "3d20 ie + 2d10 ie");
    steps.insert(46, "3d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(47, "3d20 ie + 2d12 ie");
    steps.insert(48, "3d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(49, "3d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(50, "3d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(51, "3d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(52, "4d20 ie + 2d6 ie");
    steps.insert(53, "4d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(54, "4d20 ie + 2d8 ie");
    steps.insert(55, "4d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(56, "4d20 ie + 2d10 ie");
    steps.insert(57, "4d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(58, "4d20 ie + 2d12 ie");
    steps.insert(59, "4d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(60, "4d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(61, "4d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(62, "4d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(63, "5d20 ie + 2d6 ie");
    steps.insert(64, "5d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(65, "5d20 ie + 2d8 ie");
    steps.insert(66, "5d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(67, "5d20 ie + 2d10 ie");
    steps.insert(68, "5d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(69, "5d20 ie + 2d12 ie");
    steps.insert(70, "5d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(71, "5d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(72, "5d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(73, "5d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(74, "6d20 ie + 2d6 ie");
    steps.insert(75, "6d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(76, "6d20 ie + 2d8 ie");
    steps.insert(77, "6d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(78, "6d20 ie + 2d10 ie");
    steps.insert(79, "6d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(80, "6d20 ie + 2d12 ie");
    steps.insert(81, "6d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(82, "6d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(83, "6d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(84, "6d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(85, "7d20 ie + 2d6 ie");
    steps.insert(86, "7d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(87, "7d20 ie + 2d8 ie");
    steps.insert(88, "7d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(89, "7d20 ie + 2d10 ie");
    steps.insert(90, "7d20 ie + 1d12 ie + 1d10 ie");
    steps.insert(91, "7d20 ie + 2d12 ie");
    steps.insert(92, "7d20 ie + 1d12 ie + 2d6 ie");
    steps.insert(93, "7d20 ie + 1d12 ie + 1d8 ie + 1d6 ie");
    steps.insert(94, "7d20 ie + 1d12 ie + 2d8 ie");
    steps.insert(95, "7d20 ie + 1d12 ie + 1d10 ie + 1d8 ie");
    steps.insert(96, "8d20 ie + 2d6 ie");
    steps.insert(97, "8d20 ie + 1d8 ie + 1d6 ie");
    steps.insert(98, "8d20 ie + 2d8 ie");
    steps.insert(99, "8d20 ie + 1d10 ie + 1d8 ie");
    steps.insert(100, "8d20 ie + 2d10 ie");
    steps
});

fn get_earthdawn_step(step: u32) -> String {
    // First check base steps (1-18)
    if let Some(&step_str) = EARTHDAWN_BASE_STEPS.get(&step) {
        return step_str.to_string();
    }

    // Then check 1E extended steps (19-50)
    if let Some(&step_str) = EARTHDAWN_1E_EXTENDED_STEPS.get(&step) {
        return step_str.to_string();
    }

    "1d6".to_string() // fallback
}

fn get_earthdawn_4e_step(step: u32) -> String {
    // First check base steps (1-18)
    if let Some(&step_str) = EARTHDAWN_BASE_STEPS.get(&step) {
        return step_str.to_string();
    }

    // Then check 4E extended steps (19-100)
    if let Some(&step_str) = EARTHDAWN_4E_EXTENDED_STEPS.get(&step) {
        return step_str.to_string();
    }

    "1d6".to_string() // fallback
}

/// The math captured after an alias's dice (`+ 2`, `*1d6`), as ` + 2` to
/// append to the expansion, or empty.
fn trailing_math(captured: Option<regex::Match>) -> String {
    match captured.map(|m| m.as_str().trim()) {
        Some(math) if !math.is_empty() => format!(" {math}"),
        _ => String::new(),
    }
}

fn expand_marvel_multiverse_alias(input: &str) -> Option<String> {
    if input == "mm" {
        return Some("3d6 mm".to_string());
    }

    // IMPORTANT: Use the existing MM_REGEX first - it's stricter than our custom parsing
    if MM_REGEX.is_match(input) {
        return Some(marvel_roll(input.split_whitespace().skip(1)));
    }

    // Math after the roll (`mm 5e - 3`, `mm e +5`, `mm + 5 e`): the edges and
    // troubles before the math and within it make the Marvel roll, and the rest
    // of the math passes through.
    if let Some(captures) = MM_MATH_REGEX.captures(input) {
        let (math, in_math) = split_marvel_words(captures.get(2)?.as_str());
        let words = captures[1].split_whitespace().skip(1);
        let roll = marvel_roll(words.chain(in_math));
        return Some(format!("{roll} {math}"));
    }

    None
}

/// Split a Marvel roll's math into the math and the edge and trouble words
/// written in it (`+ 5 e + 2` is `+ 5 + 2` and `e`; they add to those before
/// the math, so `mm 2e 3t + 5 e` is net no edge). A word counts only where it
/// follows a term: after an operator (`+ e`) it is left for the parser to
/// reject, as before. One glued to the math after it (`+5 e+2`) is split off.
fn split_marvel_words(math: &str) -> (String, Vec<&str>) {
    let mut kept: Vec<&str> = Vec::new();
    let mut marvel = Vec::new();
    for word in math.split_whitespace() {
        let (head, tail) = match word.find(['+', '-', '*', '/']) {
            Some(op) if op > 0 => word.split_at(op),
            _ => (word, ""),
        };
        let is_marvel_word = head
            .strip_suffix(['e', 't'])
            .is_some_and(|digits| digits.bytes().all(|b| b.is_ascii_digit()));
        let follows_term = kept
            .last()
            .is_some_and(|last| !matches!(*last, "+" | "-" | "*" | "/"));
        if is_marvel_word && follows_term {
            marvel.push(head);
            kept.extend(Some(tail).filter(|tail| !tail.is_empty()));
        } else {
            kept.push(word);
        }
    }
    (kept.join(" "), marvel)
}

/// The Marvel roll for its edge and trouble words (`e`, `2e`, `t`, `3t`), which
/// the caller's regex has checked.
fn marvel_roll<'a>(words: impl Iterator<Item = &'a str>) -> String {
    // Summed in i64 so i32-sized counts cannot overflow. A count too big for i32
    // (the regex admits only digits, so a failed parse is an overflow) never
    // cancels: it goes to the parser as written, which rejects it. Falling back
    // to 1 made `mm 99999999999e` roll one edge.
    let mut edges = 0i64;
    let mut troubles = 0i64;
    for word in words {
        let (digits, kind) = word.split_at(word.len() - 1);
        let count = match digits {
            "" => 1,
            digits => match digits.parse::<i32>() {
                Ok(count) => i64::from(count),
                Err(_) => return format!("3d6 mm{kind}{digits}"),
            },
        };
        if kind == "e" {
            edges += count;
        } else {
            troubles += count;
        }
    }

    // Edges and troubles cancel one for one ("you only need to deal with what's
    // left") and the roller loops only over what is left, so the parser's cap
    // applies to the net count: `mm 501e 500t` is one edge.
    match edges.cmp(&troubles) {
        Ordering::Greater => format!("3d6 mme{}", edges - troubles),
        Ordering::Less => format!("3d6 mmt{}", troubles - edges),
        Ordering::Equal => "3d6 mm".to_string(),
    }
}

/// Expand A5E (Level Up Advanced 5th Edition) aliases
///
/// Concise syntax assuming d20 by default:
/// - a5e +5 ex1 → 1d20+5 + 1d4
/// - a5e ex2 → 1d20 + 1d6 (no modifier)
/// - +a5e +5 ex1 → 2d20 k1+5 + 1d4 (advantage: only the d20 is rolled twice)
/// - -a5e +5 ex1 → 2d20 kl1+5 + 1d4 (disadvantage)
/// - a5e +5 ex1 + 1d4 → 1d20+5 + 1d4 + 1d4 (math after it, as after any roll)
pub fn expand_a5e_alias(input: &str) -> Option<String> {
    let captures = A5E_REGEX.captures(input.trim())?;

    let expertise_die = match &captures[3] {
        "1" | "4" => "1d4", // Level 1 expertise, or an explicit d4
        "2" | "6" => "1d6", // Level 2 expertise, or an explicit d6
        "3" | "8" => "1d8", // Level 3 expertise, or an explicit d8
        "10" => "1d10",     // Explicit d10 (house rules)
        "12" => "1d12",     // Explicit d12 (house rules)
        "20" => "1d20",     // Explicit d20 (house rules)
        "100" => "1d100",   // Explicit d100 (house rules)
        _ => return None,
    };

    // The regex accepts the bonus unsigned (`a5e 5 ex1`), and gluing that onto
    // the dice made `1d205` or a keep of `k15`: read it as +5.
    let modifier = match captures.get(2).map(|m| m.as_str()) {
        Some(signed) if signed.starts_with(['+', '-']) => signed.replace(char::is_whitespace, ""),
        Some(unsigned) => format!("+{unsigned}"),
        None => String::new(),
    };
    let d20 = match captures.get(1).map(|m| m.as_str()) {
        Some("+") => "2d20 k1",
        Some("-") => "2d20 kl1",
        _ => "1d20",
    };
    let math = &captures[4];
    Some(format!("{d20}{modifier} + {expertise_die}{math}"))
}

/// The dice count of `gb d8`, `dh d10` or `wng d6`, which players write for one
/// die. `dh` and `wng` required a number: `dh d10 + 4` fell back to bare `dh`
/// and read the `d10` as "drop 10", always totalling 4.
fn count_or_one(count: &str) -> &str {
    if count.is_empty() { "1" } else { count }
}

/// Why a roll can't be read as the alias it starts with, before the parser
/// falls back to a different reading of it.
///
/// A refusal that tries out a corrected roll uses `parse_and_validate`, never
/// `parse_dice_string`: every hint parses the roll again, so hints inside a
/// refusal inside a hint multiplied to 160 ms for one 1000-character roll.
pub fn alias_refusal(input: &str) -> Option<String> {
    alien_push_refusal(input)
        .or_else(|| mothership_target_refusal(input))
        .or_else(|| keyword_dice_refusal(input))
        .or_else(|| godbound_split_dice_refusal(input))
        .or_else(|| wng_bare_pool_refusal(input))
        .or_else(|| wng_mode_order_refusal(input))
        .or_else(|| wng_missing_pool_refusal(input))
        .or_else(|| vtm_hunger_refusal(input))
        .or_else(|| conan_count_refusal(input))
        .or_else(|| conan_spaced_options_refusal(input))
        .or_else(|| marvel_count_order_refusal(input))
        .or_else(|| earthdawn_spaced_step_refusal(input))
        .or_else(|| open_legend_two_levels_refusal(input))
        .or_else(|| alias_range_refusal(input))
        .or_else(|| dndstats_refusal(input))
        .or_else(|| hero_spaced_count_refusal(input))
        .or_else(|| hero_fraction_refusal(input))
        .or_else(|| alias_shape_refusal(input))
        // As `0d6` and the glued `0d6l+2` say; the alias didn't match, so
        // `0d6l` said "Unable to parse combined modifier: 'l'"
        .or_else(|| {
            D6L_ZERO_REGEX
                .is_match(&input.trim().to_lowercase())
                .then(|| "Roll at least 1 die, like `5d6l`".to_string())
        })
}

/// An Exalted, Mothership or Silhouette alias with a number it can't take matched no alias
/// and said "Invalid dice expression: sil11", quoting the glued form of what was
/// typed (`sil 11`) rather than saying what is allowed.
fn alias_range_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let word = input.split_whitespace().next()?;
    if expand_alias(word).is_some() {
        return None;
    }
    let exalted = [
        &EX_T_DS_REGEX,
        &EX_T_D_REGEX,
        &EX_D_REGEX,
        &EX_DS_FULL_REGEX,
        &EX_DS_SIMPLE_REGEX,
        &EX_REGEX,
    ];
    if exalted.iter().any(|regex| regex.is_match(word)) {
        return Some(
            "Write an Exalted roll like `ex7`, `ex7t8` or `ex7t8d9`: at least 1 die, a target \
             from 1 to 10, and a double success no lower than the target"
                .to_string(),
        );
    }
    // `ms 45.5` said "Invalid dice expression: ms45.5"
    let mothership_stat = word.trim_start_matches(['+', '-']).strip_prefix("ms");
    if mothership_stat.is_some_and(|stat| {
        stat.contains('.') && stat.chars().all(|c| c.is_ascii_digit() || c == '.')
    }) {
        return Some("A Mothership stat is a whole number: `ms45`".to_string());
    }
    SIL_REGEX
        .is_match(word)
        .then(|| "Silhouette rolls 1 to 10 dice, like `sil3`".to_string())
}

/// `ol5a2 d1` read only the first level as Open Legend's: `d1` dropped the d20,
/// and `dis1` rolled a second one. The two cancel out, so the advice is the roll
/// with what is left (`ol5a1`).
fn open_legend_two_levels_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = OL_TWO_LEVELS_REGEX.captures(&input)?;
    let (score, kind, other_kind) = (&captures[1], &captures[2], &captures[4]);
    // A score past 10 (`ol11a2 d1`) has its own message
    expand_alias(&format!("ol{score}"))?;
    let level: u32 = captures[3].parse().ok()?;
    let other_level: u32 = captures[5].parse().ok()?;
    if other_kind.starts_with(kind) {
        return Some(format!(
            "Use one advantage or disadvantage on an Open Legend roll, like `ol{score}{kind}{level}`"
        ));
    }
    let left = level.abs_diff(other_level);
    let roll = match level.cmp(&other_level) {
        Ordering::Greater => format!("ol{score}{kind}{left}"),
        Ordering::Less => format!("ol{score}{}{left}", &other_kind[..1]),
        Ordering::Equal => format!("ol{score}"),
    };
    Some(format!(
        "Advantage and disadvantage cancel out: write `{roll}`"
    ))
}

/// `ed4 e22` rolled Earthdawn step 4 with an explode on 22 instead of 4th
/// edition's step 22. No player writes an explode on `ed4`, whose d6 explodes already.
fn earthdawn_spaced_step_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let typed = &ED4E_SPACED_REGEX.captures(&input)?[1];
    let step: String = typed.split_whitespace().collect();
    (typed != step).then(|| {
        if expand_alias(&step).is_some() {
            format!("Write `{step}` in one word")
        } else {
            "Earthdawn 4e steps are 1 to 100, like `ed4e15`".to_string()
        }
    })
}

/// `hsn 6` rolled one die + 6 and read BODY from that one die: a bare number
/// after a roll is `+ N`, and Hero writes its dice count in front (`6hsn`).
fn hero_spaced_count_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = HERO_SPACED_COUNT_REGEX.captures(&input)?;
    // The number after `hsh` is no dice count: a to-hit roll is always 3d6
    if &captures[1] == "h" {
        return Some("A Hero System to-hit roll is always 3d6: write `hsh`".to_string());
    }
    let count = &captures[2];
    let whole_dice = count.split('.').next().unwrap_or(count);
    match whole_dice.parse::<u32>() {
        // `0`, `0.0`: no dice, while `0.5hsn` is half a die
        _ if count.chars().all(|c| c == '0' || c == '.') => {
            return Some(format!(
                "Roll at least half a die, like `0.5hs{}`",
                &captures[1]
            ));
        }
        Ok(dice) if dice <= super::MAX_DICE => {}
        _ => return Some(format!("Roll at most {} dice at once", super::MAX_DICE)),
    }
    Some(match &captures[1] {
        "k" => format!("Write the dice count in front: `{count}hsk` is {count}d6 killing damage"),
        _ => format!("Write the dice count in front: `{count}hsn` is {count}d6 normal damage"),
    })
}

/// The only digit Hero damage takes after its letters is `1`, the half die
/// (`2hsn1` = `2.5hsn`): `2hsn2` rolled plain 2d6 and dropped the digit, and
/// `2hsk2` said "Invalid dice expression: 2hsk2".
fn hero_fraction_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    // The alias word alone: math may follow it (`2hsn2 + 3`, `2hsn2+3`)
    let word = input.split_whitespace().next()?;
    let word = word.split(['+', '-', '*', '/']).next()?;
    let captures = HS_FRAC_REGEX.captures(word)?;
    let (count, kind) = (&captures[1], &captures[2]);
    (kind != "h" && &captures[3] != "1").then(|| {
        format!(
            "Write half a die as `{count}hs{kind}1` or `{count}.5hs{kind}`; \
             no other number goes after `hs{kind}`"
        )
    })
}

/// An alias whose word was typed but whose shape wasn't fell back to plain
/// parsing and blamed a valid word: `a5e +5 ex5` said "Invalid dice
/// expression: a5e", `tbe60 hard + 5 + 2` "Unknown modifier: hard".
fn alias_shape_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    if expand_alias(&input).is_some() {
        return None;
    }
    // A Warhammer roll takes nothing after it. Re-rolls are written on the plain
    // dice it stands for: "Re-roll hit rolls of 1" (the 40k core rules use it as
    // their example ability, 02.03.01) is `r1`. Only re-rolls are pointed there:
    // math after a target goes on the success count (`10d6 t3 - 1` takes a hit
    // away), while a -1 to hit modifies each die, so pointing math there would
    // roll something else.
    if let Some(captures) = WH_START_REGEX.captures(&input) {
        let (dice, target) = (&captures[1], &captures[2]);
        return Some(format!(
            "A Warhammer roll (`{dice}wh{target}+`) takes nothing after it; for re-rolls, \
             write the dice out: `{dice}d6 t{target} r1` re-rolls 1s"
        ));
    }
    // `a5e +5 ex1 + 1 d4` was told to write the A5E roll it is
    if A5E_START_REGEX.is_match(&input)
        && let Some(advice) = slipped_dice_advice(&input, |roll| expand_alias(roll).is_some())
    {
        return Some(advice);
    }
    let shapes: [(&Lazy<Regex>, &str); 3] = [
        (
            &A5E_START_REGEX,
            "Write an A5E roll like `a5e +5 ex1`: a bonus, then expertise `ex1` to `ex3` (or a \
             die size like `ex8`), then any math",
        ),
        (
            &TBE_START_REGEX,
            "Write a Broken Empires test like `tbe55e2 hard + 10 favor2`: at most one \
             difficulty, one bonus and one Favor",
        ),
        (
            &CS_START_REGEX,
            "A Cypher task is a level from 1 to 10 with at most one bonus: `cs 3 + 1`",
        ),
    ];
    shapes
        .into_iter()
        .find(|(start, _)| start.is_match(&input))
        .map(|(_, refusal)| refusal.to_string())
}

/// `dndstats` is six sets of `4d6 k3` on its own. With anything after it, the
/// set count was read as a bonus: `dndstats + 2` rolled one `4d6 k3` + 8.
fn dndstats_refusal(input: &str) -> Option<String> {
    let rest = input.trim().to_lowercase();
    let rest = rest.strip_prefix("dndstats")?;
    (!rest.trim().is_empty()).then(|| {
        "`dndstats` rolls six sets of `4d6 k3` and takes nothing after it; roll it on its own"
            .to_string()
    })
}

/// A Conan roll outside 1-9 d20s matched no alias and said "Invalid dice
/// expression: conan12". `conan 12` is most likely a Target Number.
fn conan_count_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let count = &CONAN_COUNT_REGEX.captures(&input)?[1];
    let count = count.parse::<u32>().ok();
    if count.is_some_and(|n| (1..=super::CONAN_MAX_POOL).contains(&n)) {
        return None;
    }
    let target_hint = count
        .filter(|n| (1..=20).contains(n))
        .map(|n| format!("; a Target Number is written `tn{n}`"))
        .unwrap_or_default();
    Some(format!(
        "A Conan roll uses 1 to {} d20s, like `conan4`{target_hint}",
        super::CONAN_MAX_POOL
    ))
}

/// `conan tn12 f3`: Focus (or a Complication range) is written in the Target
/// Number's word, `tn12f3`. Spaced, the `f3` was read as a failure count and
/// refused as if Conan took no Focus, and `c19` was an unknown modifier. A
/// glued roll that still fails (`conan tn12 f9`) gets its own error.
fn conan_spaced_options_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = CONAN_SPACED_OPTIONS_REGEX.captures(&input)?;
    let typed_options = format!("{}{}", &captures[2], &captures[3]);
    // Typed in one word (`conan tn12 5d6`): nothing to glue
    if !typed_options.contains(char::is_whitespace) {
        return None;
    }
    let word: String = typed_options.split_whitespace().collect();
    // `tn12 c19 f3` glues to no Target Number word: no advice
    if !CONAN_TN_REGEX.is_match(&format!("conan{word}")) {
        return None;
    }
    let rest = captures.get(4).map_or("", |rest| rest.as_str());
    let prefix = &captures[1];
    let roll = format!("{prefix}{word}{rest}");
    // The word as the player typed it: `conan2tn12 f3` packs the count in too
    let typed = if prefix.ends_with(char::is_whitespace) {
        word
    } else {
        format!("{prefix}{word}")
    };
    Some(match super::parser::parse_and_validate(&roll) {
        Ok(_) if typed == roll => format!("Write `{typed}` in one word"),
        Ok(_) => format!("Write `{typed}` in one word: `{roll}`"),
        // `conan tn12 f3 p` has a flag to move as well
        Err(error) => {
            super::parser::flag_typed_last_hint(&roll).unwrap_or_else(|| error.to_string())
        }
    })
}

/// Marvel edges and troubles with their number last (`mm e2`, `mm 2e t2`,
/// `mm t 3`), as the player's roll with it first. The parser read `e2` as an
/// explode and `t` as a target, and blamed the `2e` that was right.
fn marvel_count_order_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let math_at = input.find(['+', '-', '*', '/']).unwrap_or(input.len());
    let (words, math) = input.split_at(math_at);
    let is_count = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
    let mut words = words.split_whitespace().peekable();
    if words.next() != Some("mm") {
        return None;
    }
    let mut fixed = String::from("mm");
    let (mut swapped, mut slipped) = (false, false);
    let is_letter = |word: &str| matches!(word, "e" | "t");
    while let Some(word) = words.next() {
        // A number and then a bare letter is the documented order with a
        // slipped space: `mm e 2 t` is `mm e 2t`
        if is_count(word) {
            let letter = words.next_if(|next| is_letter(next))?;
            slipped = true;
            fixed.push_str(&format!(" {word}{letter}"));
            continue;
        }
        let letter_at = word.find(['e', 't'])?;
        let (before, rest) = word.split_at(letter_at);
        let (letter, after) = rest.split_at(1);
        let count = match (before.is_empty(), after.is_empty()) {
            (true, false) if is_count(after) => after,
            (false, true) if is_count(before) => {
                fixed.push_str(&format!(" {word}"));
                continue;
            }
            (true, true) => {
                let mut ahead = words.clone();
                let number = ahead.next().filter(|next| is_count(next));
                // Not when that letter has its own number: `mm e 2 t 3`
                let belongs_to_next =
                    ahead.next().is_some_and(is_letter) && !ahead.next().is_some_and(is_count);
                match number {
                    Some(count) if !belongs_to_next => {
                        words.next();
                        count
                    }
                    _ => "",
                }
            }
            _ => return None,
        };
        swapped |= !count.is_empty();
        fixed.push_str(&format!(" {count}{letter}"));
    }
    if !math.is_empty() {
        fixed.push_str(&format!(" {math}"));
    }
    // Only slips (`mm 2 e`) have the general hint, unless a letter before the
    // number (`mm e 2 t`) makes it glue the wrong pair
    let misread = swapped
        || (slipped
            && !input[2..]
                .trim_start()
                .starts_with(|c: char| c.is_ascii_digit()));
    (misread && super::parser::parse_and_validate(&fixed).is_ok())
        .then(|| format!("The number of edges or troubles goes first: `{fixed}`"))
}

/// A Wrath & Glory roll with its wrath or difficulty but no dice pool (`wng
/// w2`, `wng dn3 !soak`), or with the pool split by a space (`wng w2 5 d6`,
/// `wng w2 5d 6`). Both said "Unknown modifier: `w2`", naming a token the roll
/// takes; `wng 5 d6` said `+ 5` doesn't apply, which nobody typed.
fn wng_missing_pool_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = WNG_PARTS_REGEX.captures(&input)?;
    let modes = &captures[1];
    let rest = captures[2].trim();
    let mode = captures.get(3).map_or(String::new(), |mode| {
        format!(" !{}", mode.as_str().trim().trim_start_matches('!').trim())
    });
    if let Some(refusal) = split_dice_refusal(&format!("wng{modes}"), rest, &mode) {
        return Some(refusal);
    }
    // Without a wrath or difficulty, bare `wng` rolls; anything other than
    // math after the modes is some other slip
    if modes.is_empty() || !(rest.is_empty() || rest.starts_with(['+', '-', '*', '/'])) {
        return None;
    }
    // The player's math stays in the example when the roll takes it
    let with_rest = format!("wng{modes} 4d6 {rest}{mode}");
    if !rest.is_empty() && super::parser::parse_and_validate(&with_rest).is_ok() {
        return Some(format!("Add your dice pool, like `{with_rest}`"));
    }
    // An example that is refused too (`wng w6 4d6`) is no advice: its own error
    let example = format!("wng{modes} 4d6{mode}");
    Some(match super::parser::parse_and_validate(&example) {
        Ok(_) => format!("Add your dice pool, like `{example}`"),
        Err(error) => error.to_string(),
    })
}

/// The refusal of dice split by a space after `keyword`, as the roll with them
/// in one word. A glued roll that still fails (`wng w2 5 d6 dn3`) gets its own error.
fn split_dice_refusal(keyword: &str, rest: &str, mode: &str) -> Option<String> {
    let dice = SPLIT_DICE_REGEX.captures(rest)?;
    if dice[2].is_empty() && dice[3].is_empty() {
        return None;
    }
    let after = &dice[5];
    let dice = format!("{}d{}", &dice[1], &dice[4]);
    Some(one_word_dice_advice(
        &dice,
        &format!("{keyword} {dice}{after}{mode}"),
    ))
}

/// The advice for dice with a space inside them anywhere in `input`, when
/// closing them up makes it a roll its alias can read
fn slipped_dice_advice(input: &str, readable: impl Fn(&str) -> bool) -> Option<String> {
    let glue = |dice: &str| dice.split_whitespace().collect::<String>();
    let slipped = SLIPPED_DICE_REGEX.find(input)?;
    let glued = SLIPPED_DICE_REGEX.replace_all(input, |dice: &Captures| glue(&dice[0]));
    readable(&glued).then(|| one_word_dice_advice(&glue(slipped.as_str()), &glued))
}

/// The advice to write `dice` in one word, as in `roll`, or the roll's own
/// error when it fails for another reason too
pub(super) fn one_word_dice_advice(dice: &str, roll: &str) -> String {
    match super::parser::parse_and_validate(roll) {
        Ok(_) => format!("Write `{dice}` in one word: `{roll}`"),
        Err(error) => error.to_string(),
    }
}

/// `gb 3 d8`: Godbound damage dice split by a space. Bare `gb` rolled its d20,
/// added 3 and read `d8` as a drop, so the d20 was dropped and 3 was charted.
fn godbound_split_dice_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let (keyword, rest) = input.split_once(char::is_whitespace)?;
    if !matches!(keyword, "gb" | "gbs") {
        return None;
    }
    split_dice_refusal(keyword, rest.trim_start(), "")
}

/// VtM Hunger replaces dice of the pool, so it can't outnumber them. The
/// alias simply didn't match, which said only "Invalid dice expression".
fn vtm_hunger_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = VTM5_REGEX.captures(&input)?;
    let pool = captures[1].parse::<u32>().ok()?;
    let hunger = captures[2].parse::<u32>().ok()?;
    (hunger > pool && (1..=30).contains(&pool)).then(|| {
        format!(
            "Hunger dice ({hunger}) can't be more than the pool ({pool}), like `vtm{pool}h{}`",
            pool.min(5)
        )
    })
}

/// `wng 4` added 4 to an Icon count, and the advice to add dice instead
/// (`wng + 4d6`) rolled 5 dice, since bare `wng` rolls one; `wng dn3 4` said
/// "Unknown modifier: dn3". Pools elsewhere are a bare number (`vtm7`, `6yz`),
/// so this is a pool written without its `d6`.
fn wng_bare_pool_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = WNG_BARE_POOL_REGEX.captures(&input)?;
    let pool = captures[2]
        .parse::<u32>()
        .ok()
        .filter(|pool| (1..=super::MAX_DICE).contains(pool))?;
    let modes: String = captures[1]
        .split_whitespace()
        .map(|mode| format!(" {mode}"))
        .collect();
    // Added dice stay in the advice (`wng 4 + 1d6`), and a bonus is the dice it
    // stands for (`wng 4 + 2` is `wng 4d6 + 2d6`), as the refusal of `wng 4d6 + 2`
    // says: dropped from the advice, the copied roll lost it. Other math (`- 1d6`,
    // `* 2`) keeps the general refusal.
    let spaced = OPERATOR_GLUE_REGEX.replace_all(&captures[3], " $0 ");
    let words: Vec<&str> = spaced.split_whitespace().collect();
    let mut math = String::new();
    for pair in words.chunks(2) {
        let [operator, operand] = pair else {
            return None;
        };
        if *operator != "+" {
            return None;
        }
        let dice = if operand.contains('d') {
            operand.to_string()
        } else {
            format!("{operand}d6")
        };
        math.push_str(&format!(" + {dice}"));
    }
    let comment = captures
        .get(4)
        .map(|mode| format!(" !{}", mode.as_str()))
        .unwrap_or_default();
    let roll = format!("wng{modes} {pool}d6{math}{comment}");
    // Only a roll that rolls is advice (`wng 4 + 0d6` keeps its own error)
    super::parser::parse_and_validate(&roll)
        .is_ok()
        .then(|| format!("Write the Wrath & Glory pool as dice: `{roll}`"))
}

/// `wng 4d6 dn3`: a wrath count or difficulty written after the dice, as the
/// roll with them moved in front, where the alias reads them (wrath first).
fn wng_modes_after_dice(input: &str) -> Option<String> {
    // Math glued on (`dn3+1d6`) is split off, so it reads as it does spaced
    let spaced = OPERATOR_GLUE_REGEX.replace_all(input, " $0 ");
    let tokens: Vec<&str> = spaced.split_whitespace().collect();
    let mode = |token: &str, prefix: &str| {
        token
            .strip_prefix(prefix)
            .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let dice_at = tokens.iter().position(|token| {
        token
            .trim_start_matches(|c: char| c.is_ascii_digit())
            .strip_prefix('d')
            .is_some_and(|sides| sides.starts_with(|c: char| c.is_ascii_digit()))
    })?;
    let moved: Vec<&str> = tokens[dice_at..]
        .iter()
        .copied()
        .filter(|token| mode(token, "w") || mode(token, "dn"))
        .collect();
    if moved.is_empty() {
        return None;
    }
    let (wrath, rest): (Vec<&str>, Vec<&str>) =
        tokens[1..].iter().partition(|token| mode(token, "w"));
    let (difficulty, rest): (Vec<&str>, Vec<&str>) =
        rest.into_iter().partition(|token| mode(token, "dn"));
    let roll = std::iter::once("wng")
        .chain(wrath)
        .chain(difficulty)
        .chain(rest)
        .collect::<Vec<_>>()
        .join(" ");
    // Only added dice may follow: other math is refused (W&G counts Icons), so
    // a roll with it moved would be no advice
    let captures = WNG_REGEX.captures(&roll)?;
    WNG_ADDED_DICE_REGEX.is_match(&captures[5]).then(|| {
        let moved: Vec<String> = moved.iter().map(|token| format!("`{token}`")).collect();
        format!("Write {} before the dice: `{roll}`", moved.join(" and "))
    })
}

/// `wng dn3 w2 4d6`: the difficulty written before the wrath count. The docs
/// show each alone, and the roll said "Unknown modifier: `dn3`", although both
/// are known. With them swapped the roll is advice; a roll that still fails
/// (`wng dn3 w2 4`) gets that roll's own error, which names the swapped order.
fn wng_mode_order_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let captures = WNG_SWAPPED_MODES_REGEX.captures(&input)?;
    let (difficulty, wrath) = (&captures[1], &captures[2]);
    let rest = captures.get(3).map_or("", |rest| rest.as_str());
    let roll = format!("wng {wrath} {difficulty}{rest}");
    Some(match super::parser::parse_and_validate(&roll) {
        Ok(_) => format!("Write `{wrath}` before `{difficulty}`: `{roll}`"),
        Err(error) => error.to_string(),
    })
}

/// Godbound takes dice and math after its keyword; any other modifier there
/// made the parser add a hidden d20 instead.
fn keyword_dice_refusal(input: &str) -> Option<String> {
    let input = input.trim().to_lowercase();
    let readable = |text: &str| {
        GB_DICE_REGEX.is_match(text) || DH_REGEX.is_match(text) || WNG_REGEX.is_match(text)
    };
    if readable(&input) {
        return None;
    }
    if let Some(captures) = OWN_DICE_KEYWORD_REGEX.captures(&input) {
        return Some(format!(
            "`{}` rolls its own dice; write it alone, without dice after it",
            &captures[1]
        ));
    }
    let keyword = &KEYWORD_DICE_UNREADABLE_REGEX
        .captures(&input)
        .or_else(|| KEYWORD_MODIFIER_FIRST_REGEX.captures(&input))?[1];
    // Flags written last (`gb 3d8 ul p`) go first, not after the dice. Only
    // when the flags are the whole problem: `gb 3d8 k1 ul` moved to the front
    // still fails on `k1`, so it gets the advice about modifiers instead.
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let (flags, rest): (Vec<&str>, Vec<&str>) = tokens
        .iter()
        .partition(|t| super::parser::ROLL_FLAGS.contains(t));
    let rest = rest.join(" ");
    if !flags.is_empty() && readable(&rest) {
        return Some(format!(
            "Flags go at the start of the roll: `{} {rest}`",
            flags.join(" ")
        ));
    }
    // `gb 3d8 + 2 d6` was told to write only dice and math, which it is. `dh`
    // keeps its general text.
    if keyword != "dh"
        && let Some(advice) = slipped_dice_advice(&input, readable)
    {
        return Some(advice);
    }
    if keyword.starts_with("wng")
        && let Some(advice) = wng_modes_after_dice(&input)
    {
        return Some(advice);
    }
    // A raw `gb` reads the dice before it; `dh` and `wng` need theirs after
    let before = if keyword.starts_with("gb") {
        format!("; put other modifiers before it (`3d8 k1 {keyword}`)")
    } else {
        String::new()
    };
    let example = if keyword.starts_with("gb") {
        "3d8"
    } else {
        "4d10"
    };
    let example = if keyword.starts_with("wng") {
        "4d6"
    } else {
        example
    };
    // Wrath & Glory counts Icons, so it takes no math to show
    let math = if keyword.starts_with("wng") {
        ""
    } else {
        " and math"
    };
    let tail = if keyword.starts_with("wng") {
        ""
    } else {
        " + 2"
    };
    Some(format!(
        "After `{keyword}` write only dice{math}, like `{keyword} {example}{tail}`{before}"
    ))
}

/// Why a push can't be rolled, for a push at the stress cap. Pushing adds a
/// level, so `alien4s10p` became `alien4s11`, which failed with an error about
/// a roll the user never typed.
fn alien_push_refusal(input: &str) -> Option<String> {
    let captures = ALIEN_PUSH_REGEX.captures(input.trim())?;
    let stress: u32 = captures[2].parse().ok()?;
    (stress == ALIEN_MAX_STRESS).then(|| {
        format!(
            "Stress is already {ALIEN_MAX_STRESS}, the most this bot tracks, so this roll can't be pushed"
        )
    })
}

/// `alien4s2` → `4d6 alien + 2d6 aliens2`. A pushed roll's stress dice carry
/// a `p` (`aliens2p`) so the roller knows not to offer another push.
fn alien_stress_expression(base_dice: &str, stress_level: u32, pushed: bool) -> Option<String> {
    let base_count: u32 = base_dice.parse().ok()?;
    if base_count == 0 || base_count > 20 {
        return None; // Invalid base dice count
    }
    if stress_level == 0 || stress_level > ALIEN_MAX_STRESS {
        return None; // Invalid stress level
    }
    let push_marker = if pushed { "p" } else { "" };
    Some(format!(
        "{base_dice}d6 alien + {stress_level}d6 aliens{stress_level}{push_marker}"
    ))
}

fn expand_alien_alias(input: &str) -> Option<String> {
    // Check for push roll first (alien4s3p -> 4d6 alien + 4d6 aliens4p)
    if let Some(captures) = ALIEN_PUSH_REGEX.captures(input) {
        let current_stress: u32 = captures[2].parse().ok()?;
        // At the cap the push isn't expanded; alien_push_refusal explains why
        if current_stress >= ALIEN_MAX_STRESS {
            return None;
        }
        let new_stress = current_stress.checked_add(1)?; // Push adds 1 stress
        return alien_stress_expression(&captures[1], new_stress, true);
    }

    // Check for stress dice (alien4s2 -> 4d6 alien + 2d6 aliens2)
    if let Some(captures) = ALIEN_STRESS_REGEX.captures(input) {
        let stress_level: u32 = captures[2].parse().ok()?;
        return alien_stress_expression(&captures[1], stress_level, false);
    }

    // Check for basic alien roll (alien4 -> 4d6 alien)
    if let Some(captures) = ALIEN_BASIC_REGEX.captures(input) {
        let base_dice = &captures[1];

        // Validate input
        let base_count: u32 = base_dice.parse().ok()?;
        if base_count == 0 || base_count > 20 {
            return None; // Invalid base dice count
        }

        return Some(format!("{base_dice}d6 alien"));
    }

    None
}

fn expand_wild_words_alias(input: &str) -> Option<String> {
    // Check for cutting dice first (ww4c2 -> 4d6 wwc2)
    if let Some(captures) = WILD_WORLDS_CUT_REGEX.captures(input) {
        let dice_count = &captures[1];
        let cut_count = &captures[2];

        // Validate inputs
        let dice_num: u32 = dice_count.parse().ok()?;
        let cut_num: u32 = cut_count.parse().ok()?;

        // Validate ranges
        if dice_num == 0 || dice_num > 20 {
            return None; // Invalid dice count
        }
        if cut_num == 0 || cut_num >= dice_num {
            return None; // Can't cut 0 or more than available dice
        }

        return Some(format!("{dice_count}d6 wwc{cut_count}"));
    }

    // Check for basic Wild Words roll (ww4 -> 4d6 ww)
    if let Some(captures) = WILD_WORLDS_BASIC_REGEX.captures(input) {
        let dice_count = &captures[1];

        // Validate input
        let dice_num: u32 = dice_count.parse().ok()?;
        if dice_num == 0 || dice_num > 20 {
            return None; // Invalid dice count
        }

        return Some(format!("{dice_count}d6 ww"));
    }

    None
}

/// Open Legend attribute dice, per the SRD Attribute Overview table.
/// Score 0 grants no attribute dice — the d20 is rolled alone.
fn open_legend_attribute_dice(score: u32) -> Option<(u32, u32)> {
    match score {
        1 => Some((1, 4)),
        2 => Some((1, 6)),
        3 => Some((1, 8)),
        4 => Some((1, 10)),
        5 => Some((2, 6)),
        6 => Some((2, 8)),
        7 => Some((2, 10)),
        8 => Some((3, 8)),
        9 => Some((3, 10)),
        10 => Some((4, 8)),
        _ => None,
    }
}

/// `ol5` → `1d20 ie20 + 2d6 ie6`, `ol5a2` → advantage 2, `ol5d1` → disadvantage 1.
///
/// Advantage/disadvantage rolls extra *attribute* dice and drops the surplus
/// before explosions, which is what `adv#`/`dis#` do. With no attribute dice
/// (score 0) the SRD instead rolls 2d20 and keeps the better/worse, and caps
/// the level at 1 — `adv1`/`dis1` on the d20 expresses exactly that.
fn expand_open_legend_alias(input: &str) -> Option<String> {
    let captures = OL_REGEX.captures(input)?;

    let score: u32 = captures[1].parse().ok()?;
    if score > 10 {
        return None;
    }

    let level: u32 = match captures.get(3) {
        Some(digits) => digits.as_str().parse().ok()?,
        None => 0,
    };
    let modifier_name = match captures.get(2).map(|m| m.as_str()) {
        Some("a") => "adv",
        Some("d") => "dis",
        _ => "",
    };

    let Some((count, sides)) = open_legend_attribute_dice(score) else {
        // No attribute dice: advantage/disadvantage applies to the d20 and
        // cannot exceed 1 (SRD: "Advantage and Disadvantage Without Attribute Dice")
        return Some(match level {
            0 => "1d20 ie20".to_string(),
            _ => format!("1d20 ie20 {modifier_name}1"),
        });
    };

    let attribute_dice = match level {
        0 => format!("{count}d{sides} ie{sides}"),
        _ => format!("{count}d{sides} ie{sides} {modifier_name}{level}"),
    };

    Some(format!("1d20 ie20 + {attribute_dice}"))
}

/// Essence20 (Renegade Game Studios) skill test: `1d20` plus a skill die.
///
/// `ess1d8` → `1d20 ess4`, `ess1d8s` (specialization) → `1d20 esss4`,
/// `+ess1d8` (Edge) → `2d20 k1 ess4`, `-ess1d8` (Snag) → `2d20 kl1 ess4`.
///
/// The skill die is carried as its rank number rather than as dice notation so
/// the modifier token stays free of the `d` that the parser uses to recognise
/// dice expressions.  `1d2` is a legal rank, so the count may be omitted
/// (`essd8`) but only ranks on the ladder expand.
fn expand_essence20_alias(input: &str) -> Option<String> {
    let captures = ESS_REGEX.captures(input)?;

    let count: u32 = match captures.get(2).map(|m| m.as_str()).unwrap_or("") {
        "" => 1,
        digits => digits.parse().ok()?,
    };
    let sides: u32 = captures[3].parse().ok()?;
    let rank = super::essence20_rank_number(count, sides)?;

    let skill_die = match captures.get(4) {
        Some(_) => format!("esss{rank}"),
        None => format!("ess{rank}"),
    };

    // Edge rolls 2d20 and keeps the higher, Snag keeps the lower
    let d20 = match captures.get(1).map(|m| m.as_str()) {
        Some("+") => "2d20 k1",
        Some("-") => "2d20 kl1",
        _ => "1d20",
    };

    let modifier = match captures.get(5) {
        Some(m) => format!(" {}", m.as_str().replace(' ', "")),
        None => String::new(),
    };

    Some(format!("{d20} {skill_die}{modifier}"))
}

/// The Darkest House (Monte Cook Games) — `2d6 + Rating` plus the House Die.
///
/// A Boon rolls a third die and discards the lowest; a Bane discards the
/// highest, which is exactly what `adv1` / `dis1` already do.  `c` marks
/// "calling upon the house", where the House Die is added to the result.
/// The rating and any flat modifier (proficiency, armour, …) are folded into a
/// single addition.
fn expand_darkest_house_alias(input: &str) -> Option<String> {
    let captures = TDH_REGEX.captures(input)?;

    let rating: i64 = captures[1].parse().ok()?;
    let flat_modifier: i64 = match captures.get(4) {
        Some(matched) => matched.as_str().replace(' ', "").parse().ok()?,
        None => 0,
    };
    // Checked: `tdh9223372036854775807 +1` overflowed here
    let total = rating.checked_add(flat_modifier)?;

    let dice = match captures.get(2).map(|m| m.as_str()) {
        Some("b") => "2d6 adv1",
        Some("n") => "2d6 dis1",
        _ => "2d6",
    };

    let house_die = match captures.get(3) {
        Some(_) => "tdhc",
        None => "tdh",
    };

    let modifier = match total {
        0 => String::new(),
        positive if positive > 0 => format!(" + {positive}"),
        // unsigned_abs: negating i64::MIN overflows
        negative => format!(" - {}", negative.unsigned_abs()),
    };

    Some(format!("{dice} {house_die}{modifier}"))
}

/// The target after folding a Mothership roll's Skill bonuses into its stat
/// (Player's Survival Guide §5), or None when it has no bonus. Without a stat
/// the bonuses go on the default target of 50.
fn mothership_folded_target(captures: &regex::Captures) -> Option<i64> {
    let bonuses = captures.get(3).map_or("", |m| m.as_str());
    if bonuses.trim().is_empty() {
        return None;
    }
    let mut target: i64 = captures
        .get(2)
        .map_or(Some(50), |stat| stat.as_str().parse().ok())?;
    for term in MS_BONUS_REGEX.captures_iter(bonuses) {
        let amount: i64 = term[2].parse().ok()?;
        target = if &term[1] == "+" {
            target.checked_add(amount)?
        } else {
            target.checked_sub(amount)?
        };
    }
    Some(target)
}

/// Why a Mothership roll can't be made, for a bonus that takes the target
/// below 1. Its expansion (`ms-10`) parsed as a bare `ms`, so `ms20 - 30` was
/// silently judged against the default 50.
fn mothership_target_refusal(input: &str) -> Option<String> {
    // Lowercased like expand_alias: `Ms20 - 30` (a phone's capital) skipped it
    let input = input.trim().to_lowercase();
    let captures = MS_REGEX.captures(&input)?;
    let target = mothership_folded_target(&captures)?;
    (target < 1)
        .then(|| format!("That makes the Mothership target {target}; it must be at least 1"))
}

fn expand_mothership_alias(input: &str) -> Option<String> {
    if let Some(captures) = MS_REGEX.captures(input) {
        let advantage_sign = captures.get(1).map(|m| m.as_str());

        // A Skill adds its bonus to the Stat you roll under (Player's
        // Survival Guide §5), so `ms45 + 10` is a target of 55. The bonus was
        // ignored, judging the roll against 45. Without a stat it stays as is.
        // Bonuses can stack (Tactics, Command), so every `± N` term folds in.
        // A target below 1 is refused by mothership_target_refusal.
        let has_bonus = captures
            .get(3)
            .is_some_and(|m| !m.as_str().trim().is_empty());
        let folded;
        let stat_value = match mothership_folded_target(&captures) {
            // A bonus too big to read must not vanish into the bare stat
            None if has_bonus => return None,
            Some(target) if target < 1 => return None,
            Some(target) => {
                folded = target.to_string();
                Some(folded.as_str())
            }
            None => captures.get(2).map(|m| m.as_str()),
        };

        // We need to create modifiers that DON'T use +/- suffixes
        // Instead, use a different marker that won't be confused with operators
        match (advantage_sign, stat_value) {
            (Some("+"), Some(stat)) => {
                // Use 'a' suffix for advantage
                return Some(format!("2d100 ms{}a", stat));
            }
            (Some("-"), Some(stat)) => {
                // Use 'd' suffix for disadvantage
                return Some(format!("2d100 ms{}d", stat));
            }
            (Some("+"), None) => {
                return Some("2d100 msa".to_string());
            }
            (Some("-"), None) => {
                return Some("2d100 msd".to_string());
            }
            (None, Some(stat)) => {
                return Some(format!("1d100 ms{}", stat));
            }
            (None, None) => {
                return Some("1d100 ms".to_string());
            }
            _ => return None,
        }
    }

    None
}
