//! Dice expression parser: text → `Vec<DiceRoll>`.
//!
//! The public entry point is [`parse_dice_string`].  It accepts a free-form
//! string typed by a Discord user and returns a list of [`DiceRoll`] values
//! that the roller can execute.
//!
//! # Parsing pipeline
//!
//! ```text
//! raw input
//!   │
//!   ├─ alias expansion (aliases::expand_alias)
//!   ├─ semicolon split → multiple independent rolls
//!   ├─ roll-set detection  "N <expr>"  (e.g. "6 4d6 k3")
//!   └─ parse_single_dice_expression
//!         ├─ label extraction   "(Attack) …"
//!         ├─ comment extraction "… ! Fire damage"
//!         ├─ flags (p, s, nr, ul)
//!         ├─ dice core  NdS  or  d%
//!         └─ split_combined_modifiers → Vec<Modifier>
//! ```
//!
//! # Prefix-matching hazards
//!
//! Modifiers are matched in the order of the `SPLIT_MODIFIER_PATTERNS`,
//! `COMBINED_MODIFIER_PATTERNS` and `MODIFIER_START_PATTERNS` lists.
//! **Multi-character prefixes must appear before their single-character
//! counterparts** — e.g. `ie`/`irg`/`irx`/`ir` before `e`/`r`, `km`/`kl` before
//! `k`, `tl` before `t`.  Before adding a new modifier prefix, check
//! `roll_syntax.md` for conflicts.
//!
//! # Limits
//!
//! | Constraint          | Value       |
//! |---------------------|-------------|
//! | Max input length    | 1 000 chars |
//! | Max dice per pool   | 500         |
//! | Max sides per die   | 1 000       |
//! | Roll-set count      | 2 – 20      |
//! | Multi-roll segments | up to 4     |
//!
//! All regex patterns are compiled once, on first use, via `once_cell::Lazy`.

use super::{
    ALIEN_MAX_STRESS, CONAN_MAX_FOCUS, CONAN_MAX_POOL, DiceRoll, ESSENCE20_RANKS, HeroSystemType,
    LaserFeelingsType, MAX_DICE, MOTHERSHIP_MAX_TARGET, Modifier, WFRP_MAX_TARGET,
};
use anyhow::{Result, anyhow};
use once_cell::sync::Lazy;
use regex::Regex;

const MAX_INPUT_LENGTH: usize = 1000;
const MAX_SIDES: u32 = 1000;

// Every pattern is compiled once, on first use. Never compile one per call:
// see the regex note in AGENTS.md.
static SET_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)\s+(.+)$").expect("Failed to compile SET_REGEX"));

static DICE_ONLY_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^([0-9]+)?d([0-9]+|%)$").expect("Failed to compile DICE_ONLY_REGEX"));

static LABEL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\(([^)]*)\)\s*").expect("Failed to compile LABEL_REGEX"));

static COMMENT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"!\s*(.*)$").expect("Failed to compile COMMENT_REGEX"));

// An advantage/disadvantage alias with one trailing number: `+d20+5`, `-d% * 2`
static ADV_WITH_SIMPLE_MOD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([+-])d([0-9]+|%)\s*([+\-*/])\s*([0-9]+)$")
        .expect("Failed to compile ADV_WITH_SIMPLE_MOD_REGEX")
});

static NUMBER_DIV_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^[0-9]+\s*/\s*(d[0-9]+.*|d%.*|[0-9]*d[0-9]+.*)$")
        .expect("Failed to compile NUMBER_DIV_DICE_REGEX")
});

static STANDARD_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]*d[0-9]+|d%|[0-9]*d%)").expect("Failed to compile STANDARD_DICE_REGEX")
});

static ADVANTAGE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[+-]d([0-9]+|%)").expect("Failed to compile ADVANTAGE_REGEX"));

static WHITESPACE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\s+").expect("Failed to compile WHITESPACE_REGEX"));

/// Numbers and an operator, then an advantage roll with nothing or only math
/// after it (`5 + +d20`, `5++d20+1`, `10 - 2 - -d8`). A modifier after it
/// (`5 + +d20 kl1`) is left to be refused, as `+d20 kl1` is.
static LEADING_ADVANTAGE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+(?:\s*[-+*/]\s*[0-9]+)*\s*[-+*/]\s*)([+-])d([0-9]+)(\s*(?:[-+*/].*)?)$")
        .expect("Failed to compile LEADING_ADVANTAGE_REGEX")
});

/// `+ -5` or `- -5`: an operator followed by a negative number, as a modifier
/// copied off a character sheet reads (see [`fold_negative_operands`]).
static NEGATIVE_OPERAND_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"([+-])(\s*)-\s*([0-9])").expect("Failed to compile NEGATIVE_OPERAND_REGEX")
});

/// Text that ends in a Warhammer pool without its closing `+` (`3wh4`): that
/// `+` belongs to the alias, not to the math after it.
static WARHAMMER_POOL_END_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[0-9]wh[0-9]+$").expect("Failed to compile WARHAMMER_POOL_END_REGEX")
});

/// Internal operator token for `number / dice`, emitted by the tokenizer ahead of
/// the number. It contains a space so no whitespace-split user token can equal it.
const NUMBER_DIVIDED_BY_ROLL_OP: &str = "÷ roll";

// Two or more numbers and their operators glued in front of the dice, with no
// space anywhere: `20/2/2d1`, `10/0+1d1+2`
static GLUED_LEADING_NUMBERS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+(?:[-+*/][0-9]+)+)([-+*/])([0-9]*d[^ ]*)$")
        .expect("Failed to compile GLUED_LEADING_NUMBERS_REGEX")
});

static OPERATOR_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[-+*/]").expect("Failed to compile OPERATOR_REGEX"));

static NUMBER_OP_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)\s*([+\-*/])\s+(d[0-9]+.*|d%.*|[0-9]*d[0-9]+.*)$")
        .expect("Failed to compile NUMBER_OP_DICE_REGEX")
});

static DICE_WITH_REMAINDER_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]*d[0-9]+|d%|d[0-9]+)(.*)$")
        .expect("Failed to compile DICE_WITH_REMAINDER_REGEX")
});

static NUMBER_SLASH_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)/(\S+)(.*)$").expect("Failed to compile NUMBER_SLASH_DICE_REGEX")
});

static BASIC_DICE_SPLIT_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]*d[0-9]+)(.*)$").expect("Failed to compile BASIC_DICE_SPLIT_REGEX")
});

static TARGET_DS_SIDES_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^t([0-9]+)ds([0-9]+)$").expect("Failed to compile TARGET_DS_SIDES_REGEX")
});

static TARGET_DS_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^t([0-9]+)ds$").expect("Failed to compile TARGET_DS_REGEX"));

static TARGET_LOWER_DS_SIDES_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tl([0-9]+)ds([0-9]+)$").expect("Failed to compile TARGET_LOWER_DS_SIDES_REGEX")
});

static TARGET_LOWER_DS_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^tl([0-9]+)ds$").expect("Failed to compile TARGET_LOWER_DS_REGEX"));

/// `tn12`, `tn12f3`, `tn12f3c19` - Conan / 2d20 target number, Focus and
/// Complication range. Matched as one whole token, the way `tl6ds5` is, so the
/// `f` and `c` inside it can never be mistaken for the `f#` failure or `c`
/// cancel modifiers.
static TWO_D20_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tn([0-9]+)(?:f([0-9]+))?(?:c([0-9]+))?$")
        .expect("Failed to compile TWO_D20_REGEX")
});

static WWC_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^wwc([0-9]+)$").expect("Failed to compile WWC_REGEX"));

/// Dice-with-modifier shapes checked by `is_valid_dice_expression`.
/// Order is not significant — the check is a plain "any match".
static DICE_WITH_MODIFIERS_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^[0-9]*d[0-9]+\s+[kdie]+[0-9]*.*$", // "4d6 k3", "2d6 e6", "1d20 d1"
        r"^[0-9]*d[0-9]+\s*[+\-*/]\s*[0-9]+.*$", // "4d6 + 3", "2d6 - 1", "1d20 * 2"
        r"^[0-9]*d%\s+[kdie]+[0-9]*.*$",      // "d% k1", "2d% e6"
        r"^[0-9]*d%\s*[+\-*/]\s*[0-9]+.*$",   // "d% + 10", "2d% - 5"
    ]
    .iter()
    .map(|pattern| {
        Regex::new(pattern).expect("Failed to compile DICE_WITH_MODIFIERS_PATTERNS entry")
    })
    .collect()
});

/// Parse the optional threshold on an explode modifier: `e`/`ie` explode on the
/// die's maximum, `e6`/`ie6` on the given value. `part` is only used to quote
/// the original token back in the error.
fn parse_explode_threshold(stripped: &str, part: &str) -> Result<Option<u32>> {
    if stripped.is_empty() {
        return Ok(None);
    }

    // `1d20+5 ex1` is an A5E roll missing its word, `10d10 ex7` an Exalted pool
    if let Some(level) = stripped.strip_prefix('x') {
        let a5e_level = matches!(
            level,
            "1" | "2" | "3" | "4" | "6" | "8" | "10" | "12" | "20" | "100"
        );
        // `a5e_word_hint` names the player's own roll where it can
        return Err(if a5e_level {
            anyhow!(
                "To add an expertise die, write it as an A5E roll with your bonus, like \
                 `a5e +5 {part}`; for Exalted, roll `{part}` on its own"
            )
        } else {
            anyhow!("For Exalted, roll `{part}` on its own")
        });
    }
    let threshold: u32 = stripped
        .parse()
        .map_err(|_| unreadable_number(part, if part.starts_with("ie") { "ie6" } else { "e6" }))?;
    if threshold == 0 {
        let example = if part.starts_with("ie") { "ie6" } else { "e6" };
        return Err(must_be_positive(part, example));
    }
    Ok(Some(threshold))
}

/// Parse and range-check a Mothership stat value (`ms45`, `ms45a`, `ms45d`).
fn parse_mothership_stat(stat_str: &str, part: &str) -> Result<u32> {
    let stat: u32 = stat_str
        .parse()
        .map_err(|_| unreadable_number(part, "ms45"))?;
    if !(1..=MOTHERSHIP_MAX_TARGET).contains(&stat) {
        return Err(anyhow!(
            "A Mothership stat is 1 to {MOTHERSHIP_MAX_TARGET}, like `ms45`"
        ));
    }
    Ok(stat)
}

/// Expand the advantage/disadvantage alias in a roll-set expression, keeping any
/// trailing simple numeric modifier (`+d20-1`, `+d20 * 2`). Returns `expression`
/// unchanged when it is neither an alias nor an advantage pattern.
fn expand_roll_set_expression(expression: &str) -> String {
    if let Some(expanded) = super::aliases::expand_alias(expression) {
        // Direct alias match (like "+d20" -> "2d20 k1")
        return expanded;
    }

    // Advantage/disadvantage with modifiers (like "+d20-1" or "+d20 * 2")
    let Some(captures) = ADV_WITH_SIMPLE_MOD_REGEX.captures(expression) else {
        return expression.to_string();
    };

    let advantage_sign = &captures[1];
    let sides = &captures[2];
    let operator = &captures[3];
    let number = &captures[4];

    // Expand the advantage/disadvantage part, then recombine with the modifier
    let adv_alias = format!("{advantage_sign}d{sides}");
    match super::aliases::expand_alias(&adv_alias) {
        Some(expanded_adv) => format!("{expanded_adv} {operator} {number}"),
        None => expression.to_string(),
    }
}

/// Clone `dice` into the `count` labelled copies that make up a roll set:
/// "Set 1", "Set 2", … or, with the user's label, "Attack 1", "Attack 2", ….
/// The user's label was replaced by "Set N", so `(Attack) 2 1d20 + 5` showed it
/// nowhere. An empty label (`() 2 1d6`) keeps "Set": it showed as `** 1**`.
fn build_roll_set(dice: &DiceRoll, count: u32) -> Vec<DiceRoll> {
    let name = dice
        .label
        .as_deref()
        .filter(|l| !l.is_empty())
        .unwrap_or("Set");
    (0..count)
        .map(|i| {
            let mut set_dice = dice.clone();
            set_dice.label = Some(format!("{name} {}", i + 1));
            set_dice
        })
        .collect()
}

/// Parse `input` as a roll set (`4 4d6`), transferring `metadata` (flags, label,
/// comment) onto each set when given.
///
/// `Ok(None)` means "not a roll set", and the caller falls through to
/// single-expression parsing — that fall-through is what lets an input like
/// `6 6` still parse as plain arithmetic. An out-of-range set count is an
/// error rather than a fall-through, so the user is told why it was rejected.
fn try_parse_roll_set(input: &str, metadata: Option<&DiceRoll>) -> Result<Option<Vec<DiceRoll>>> {
    let Some(captures) = SET_REGEX.captures(input) else {
        return Ok(None);
    };

    let expression = &captures[2];

    // `3 dndstats` would nest one roll set inside another; it used to roll three
    // single rolls of `6 + 4d6 k3` instead. Checked without any label, comment
    // or flags, which kept `3 dndstats ! hi` from matching the alias.
    let mut scratch = create_default_dice_roll();
    let bare = parse_flags(&mut scratch, expression);
    let bare = parse_label(&mut scratch, bare);
    let bare = parse_flags(&mut scratch, bare);
    let bare = parse_comment(&mut scratch, bare).trim();

    // A set's own parse errors are swallowed below (it falls back to other
    // readings), so refusals surface here: `3 ms20 - 30` said "Invalid dice
    // expression: 3".
    if let Some(refusal) = super::aliases::alias_refusal(bare) {
        return Err(anyhow!(refusal));
    }
    // With math or modifiers after it too (`3 dndstats + 2`, `3 dndstats k2`):
    // the alias part is still a set.
    let alias = alias_before_math(bare)
        .or_else(|| {
            bare.split_whitespace()
                .next()
                .filter(|word| super::aliases::expand_alias(word).is_some())
        })
        .unwrap_or(bare);
    if let Some(expanded) = super::aliases::expand_alias(alias)
        && let Some(inner) = SET_REGEX.captures(&expanded)
        && is_valid_roll_set_expression(&inner[2])
    {
        return Err(anyhow!(
            "`{}` already rolls {} sets; roll it on its own",
            alias,
            &inner[1]
        ));
    }

    // `3 3 1d6` said "Invalid dice expression: 3"
    if let Some(inner) = SET_REGEX.captures(bare)
        && is_valid_roll_set_expression(&inner[2])
    {
        // `6 4 d6 k3` is `6 4d6 k3` with a slipped space: told to use one set
        // count, the player got `6 d6 k3`, six sets of a single die
        if let Some(sides) = split_dice_sides(&inner[2]) {
            return Err(anyhow!(super::aliases::one_word_dice_advice(
                &format!("{}{sides}", &inner[1]),
                &format!("{} {}{}", &captures[1], &inner[1], &inner[2]),
            )));
        }
        return Err(anyhow!(
            "Use one roll set count, like `{} {}`",
            &captures[1],
            &inner[2]
        ));
    }

    // A Conan skill test drops math, so a set of them with math is no set
    // (see is_valid_roll_set_expression), and it said "Invalid dice
    // expression: 3". The single roll says why.
    if bare.starts_with("conan")
        && bare.contains(['+', '-', '*', '/'])
        && !is_valid_roll_set_expression(bare)
        && let Err(error) = parse_and_validate(bare)
    {
        return Err(error);
    }

    // Checked without the label too: `3 (Attack) ex5 + 2` has no `d` before the
    // alias, so it read as no roll set where `3 ex5 + 2` was one
    if !is_valid_roll_set_expression(expression) && !is_valid_roll_set_expression(bare) {
        return Ok(None);
    }

    let Ok(count) = captures[1].parse::<u32>() else {
        return Ok(None);
    };
    if !(2..=20).contains(&count) {
        return Err(anyhow!("Roll 2 to 20 sets, like `3 1d20`"));
    }

    // A set member that fails to parse is an error, not a cue to read the
    // input another way: falling through turned `3 +d20+1d4` into one roll
    // with the set count added as `+ 3`.
    let mut dice = parse_single_dice_expression(&expand_roll_set_expression(expression))?;
    if let Some(meta) = metadata {
        transfer_dice_metadata(meta, &mut dice);
    }
    Ok(Some(build_roll_set(&dice, count)))
}

pub fn parse_dice_string(input: &str) -> Result<Vec<DiceRoll>> {
    parse_and_validate(input).map_err(|err| {
        parenthesis_hint(input)
            .or_else(|| slipped_space_hint(input))
            .or_else(|| flag_typed_last_hint(input))
            .or_else(|| a5e_word_hint(input))
            .or_else(|| daggerheart_advantage_hint(input))
            .map_or(err, |hint| anyhow!(hint))
    })
}

/// One `;` part's dice, without its comment: the hints leave a comment out of
/// their advice, since it may hold a backtick.
fn dice_before_comment(part: &str) -> &str {
    part.split_once('!').map_or(part, |(dice, _)| dice).trim()
}

/// Advantage or disadvantage written as a word on a Daggerheart roll
/// (`dheart adv`, `p dheart + 3 advantage`, `dheart adv 1`): groups the roll
/// before the word (with any flags, label or set count), the word's kind, and
/// the roll after it. A level, glued or spaced, is part of the word.
static DAGGERHEART_ADVANTAGE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^(\s*(?:(?:p|s|nr|ul|[0-9]+)\s+|\([^)]*\)\s*)*dheart\b.*?)\s*\b(adv|dis)(?:antage|advantage)?[0-9]*(?:\s+[0-9]+)?\b(.*)$",
    )
        .expect("Failed to compile DAGGERHEART_ADVANTAGE_REGEX")
});

/// The player's own Daggerheart rolls with advantage as the d6 the rules add
/// (`dheart + 1d6`, roll_syntax.md). The general advice named `adv1`, which a
/// Daggerheart roll refuses. As with the A5E hint, each `;` part is fixed on
/// its own, only rolls that parse are named, and a comment is left out.
fn daggerheart_advantage_hint(input: &str) -> Option<String> {
    let mut fixed: Vec<String> = Vec::new();
    let parts: Vec<String> = input
        .split(';')
        .map(|part| {
            let dice = dice_before_comment(part);
            let Some(captures) = DAGGERHEART_ADVANTAGE_REGEX.captures(dice) else {
                return part.trim().to_string();
            };
            let sign = if captures[2].eq_ignore_ascii_case("dis") {
                "-"
            } else {
                "+"
            };
            // In the word's place, so math after it still comes after the d6
            let roll = format!("{} {sign} 1d6 {}", &captures[1], &captures[3]);
            let roll = roll.split_whitespace().collect::<Vec<_>>().join(" ");
            fixed.push(format!("`{roll}`"));
            roll
        })
        .collect();
    (!fixed.is_empty() && parse_and_validate(&parts.join("; ")).is_ok()).then(|| {
        format!(
            "Daggerheart advantage adds a d6 and disadvantage takes one away: {}",
            fixed.join(", ")
        )
    })
}

/// A d20 roll with an expertise die but no `a5e` word: `1d20 + 3 ex1`, or with
/// advantage `2d20 k1 + 4 ex1`. Groups: the d20 (`1d20`, `+d20`, `2d20 k1`),
/// the bonus, the expertise die, then any math after it.
static A5E_WITHOUT_WORD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(
        r"(?i)^\s*(1?d20|[+-]d20|2d20\s*kl?1)\s*(?:([+-])\s*([0-9]+))?\s+(ex[0-9]+)((?:\s*[+-].*)?)$",
    )
    .expect("Failed to compile A5E_WITHOUT_WORD_REGEX")
});

/// The player's own rolls written as A5E, for d20 rolls that took an expertise
/// die without the `a5e` word. The general advice showed `a5e +5 ex1`, and
/// `1d20 + 3 ex1` copied from it rolled +5. Only rolls that parse are named,
/// each `;` part on its own so a roll gets the same advice alone or in a list,
/// and a comment is left out of them as other hints leave it out.
fn a5e_word_hint(input: &str) -> Option<String> {
    let mut fixed: Vec<(String, String)> = Vec::new();
    let parts: Vec<String> = input
        .split(';')
        .map(|part| match a5e_roll(part) {
            Some((roll, expertise)) => {
                fixed.push((roll.clone(), expertise));
                roll
            }
            None => part.trim().to_string(),
        })
        .collect();
    let (_, expertise) = fixed.first()?;
    let rolls: Vec<String> = fixed.iter().map(|(roll, _)| format!("`{roll}`")).collect();
    parse_and_validate(&parts.join("; ")).is_ok().then(|| {
        format!(
            "To add an expertise die, write the A5E roll: {}; for Exalted, roll `{expertise}` \
             on its own",
            rolls.join(", ")
        )
    })
}

/// One `;` part as an A5E roll, with its expertise word, when it is a d20 roll
/// with an expertise die and no `a5e` word.
fn a5e_roll(part: &str) -> Option<(String, String)> {
    let dice = dice_before_comment(part);
    let captures = A5E_WITHOUT_WORD_REGEX.captures(dice)?;
    let d20 = captures[1].to_ascii_lowercase().replace(' ', "");
    let advantage = match d20.as_str() {
        "+d20" | "2d20k1" => "+",
        "-d20" | "2d20kl1" => "-",
        _ => "",
    };
    let bonus = match (captures.get(2), captures.get(3)) {
        (Some(sign), Some(number)) => format!(" {}{}", sign.as_str(), number.as_str()),
        _ => String::new(),
    };
    let expertise = captures[4].to_ascii_lowercase();
    let rest = captures[5].trim_end();
    Some((
        format!("{advantage}a5e{bonus} {expertise}{rest}"),
        expertise,
    ))
}

/// Dice math inside parentheses (`2d6+3`, `1d8 + 3`, `4d10 t7`): what the Ruby
/// bot grouped and this one reads as a label.
static PAREN_DICE_MATH_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^\s*(?:[0-9]+\s*[-+*/]\s*)*[0-9]*d(?:[0-9]+|%)[^()]*$")
        .expect("Failed to compile PAREN_DICE_MATH_REGEX")
});

/// One item a roll may start with, kept in front of a fix: a flag, a set
/// count or a label (`p `, `3 `, `(Attack) `).
static PAREN_PREFIX_ITEM_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(?:(?:p|s|nr|ul)\s+|([0-9]+)\s+|\(([^()]*)\)\s*)")
        .expect("Failed to compile PAREN_PREFIX_ITEM_REGEX")
});

/// `(X)` and anything after it, at the start of a roll (after the prefix).
static PAREN_GROUP_FIRST_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\(([^()]*)\)\s*(.*)$").expect("Failed to compile PAREN_GROUP_FIRST_REGEX")
});

/// `N + (X)` or `N * (X)` and anything after it, at the start of a roll.
static PAREN_GROUP_AFTER_NUMBER_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)\s*([+*])\s*\(([^()]*)\)\s*(.*)$")
        .expect("Failed to compile PAREN_GROUP_AFTER_NUMBER_REGEX")
});

/// `(X)` written as math, after `+ - * /`.
static PAREN_MATH_GROUP_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"[-+*/]\s*\(([^()]*)\)").expect("Failed to compile PAREN_MATH_GROUP_REGEX")
});

/// Dice math in parentheses, for a roll that failed. Parentheses mark a label
/// here, so `(2d6+3)*2` said "Start the roll with dice, like `2d6`, not `*`",
/// `(1d8+3)` said "Type some dice", and `2 * (1d6 + 1)` "Close the label".
/// The Ruby bot grouped with them; this bot works math out left to right, so
/// a group at the start needs only its parentheses taken away, and `N + (X)`
/// or `N * (X)` becomes `X + N` or `X * N`. As with the other hints, each `;`
/// part is fixed on its own, a comment is left out, and a fix is named only
/// when the whole roll parses with it. A group anywhere else gets the rule
/// without a fix.
fn parenthesis_hint(input: &str) -> Option<String> {
    if input.chars().count() > MAX_INPUT_LENGTH {
        return None;
    }
    let is_dice_math = |text: &str| PAREN_DICE_MATH_REGEX.is_match(text);
    // Math after a group, with its operator spaced: `*2` is ` * 2`
    let then = |rest: &str| match rest.trim().split_at_checked(1) {
        Some((operator, after)) if "+-*/".contains(operator) => {
            Some(format!(" {operator} {}", after.trim()))
        }
        _ => rest.trim().is_empty().then(String::new),
    };
    let mut fixed: Vec<String> = Vec::new();
    let mut grouped_elsewhere = false;
    let parts: Vec<String> = input
        .split(';')
        .map(|part| {
            let dice = dice_before_comment(part);
            let (prefix, roll) = dice.split_at(paren_prefix_end(dice));
            let fix = if let Some(captures) = PAREN_GROUP_FIRST_REGEX.captures(roll)
                && is_dice_math(&captures[1])
            {
                then(&captures[2]).map(|math| format!("{}{math}", captures[1].trim()))
            } else if let Some(captures) = PAREN_GROUP_AFTER_NUMBER_REGEX.captures(roll)
                && is_dice_math(&captures[3])
            {
                then(&captures[4]).map(|math| {
                    format!(
                        "{} {} {}{math}",
                        captures[3].trim(),
                        &captures[2],
                        &captures[1]
                    )
                })
            } else {
                None
            };
            match fix {
                Some(fix) => {
                    grouped_elsewhere |= has_dice_math_group(&fix);
                    let roll = format!("{prefix}{fix}");
                    let roll = roll.split_whitespace().collect::<Vec<_>>().join(" ");
                    fixed.push(format!("`{roll}`"));
                    roll
                }
                None => {
                    // A group at the start may be a real label (`(2d6) 1d20`)
                    grouped_elsewhere |= has_dice_math_group(roll);
                    dice.to_string()
                }
            }
        })
        .collect();
    const RULE: &str =
        "parentheses mark a label, like `(Attack) 1d20`, and math runs left to right";
    if !fixed.is_empty() && parse_and_validate(&parts.join("; ")).is_ok() {
        return Some(format!("Write {}: {RULE}", fixed.join(", ")));
    }
    grouped_elsewhere.then(|| {
        "Parentheses don't group math: they mark a label, like `(Attack) 1d20`. \
         Math runs left to right, so start with what to work out first: \
         `1d6 + 2 * 3` is (1d6 + 2) × 3"
            .to_string()
    })
}

/// Where a roll's leading flags, set count and label end. A number followed by
/// math (`2 * (1d6 + 1)`) is not a set count, and a label of dice math is the
/// group a fix takes the parentheses from.
fn paren_prefix_end(dice: &str) -> usize {
    let mut end = 0;
    while let Some(captures) = PAREN_PREFIX_ITEM_REGEX.captures(&dice[end..]) {
        let item_end = end + captures.get(0).map_or(0, |m| m.end());
        let rest = dice[item_end..].trim_start();
        let math_after_number = captures.get(1).is_some() && rest.starts_with(['+', '-', '*', '/']);
        let dice_math_label = captures
            .get(2)
            .is_some_and(|label| PAREN_DICE_MATH_REGEX.is_match(label.as_str()));
        if math_after_number || dice_math_label {
            break;
        }
        end = item_end;
    }
    end
}

/// Whether `text` uses dice math in parentheses as math (`1d20 + (1d4 + 2)`):
/// a group after `+ - * /` that rolls on its own. A note after a roll
/// (`1d20 (d20 check)`) keeps its own advice.
fn has_dice_math_group(text: &str) -> bool {
    PAREN_MATH_GROUP_REGEX.captures_iter(text).any(|group| {
        PAREN_DICE_MATH_REGEX.is_match(&group[1]) && parse_and_validate(&group[1]).is_ok()
    })
}

/// A flag typed at the end of a roll that failed (`2d6 + 3 p`), as the
/// player's own roll with the flag moved first. The error named only an example
/// (`p 1d20`). This only rewords an error, and only with a roll that parses, so
/// `2d6 p s` keeps the general advice. The advice names only the `;` parts it
/// fixed, so a roll gets the same advice alone or in a list.
pub(super) fn flag_typed_last_hint(input: &str) -> Option<String> {
    if input.chars().count() > MAX_INPUT_LENGTH {
        return None;
    }
    let mut moved: Vec<String> = Vec::new();
    let mut suffixes = String::new();
    let parts: Vec<String> = input
        .split(';')
        .map(|part| {
            let (dice, comment) = part.split_once('!').unwrap_or((part, ""));
            let dice = dice.trim();
            let Some((rest, flag)) = last_flag(dice) else {
                return dice.to_string();
            };
            let flag_lower = flag.to_lowercase();
            // A comment is left out of the advice, since it may hold a
            // backtick, unless it is a Wrath & Glory mode: `p wng 4d6` without
            // `!soak` rolls another roll
            let mode = wrath_glory_mode(&rest.to_lowercase(), Some(comment))
                .map(|mode| format!(" !{mode}"))
                .unwrap_or_default();
            let fixed = format!("{flag} {rest}{mode}");
            moved.push(format!("`{fixed}`"));
            // `alien4s2 p` may be a push with a slipped space, and `ess1d8 s` a
            // specialization: `s ess1d8` alone dropped it
            let last = rest.rsplit(char::is_whitespace).next().unwrap_or(rest);
            let glued = format!("{last}{flag}");
            let word = last.to_lowercase();
            let meaning = if flag_lower == "p" && word.starts_with("alien") {
                Some("To push")
            } else if flag_lower == "s" && word.trim_start_matches(['+', '-']).starts_with("ess") {
                Some("For a specialization")
            } else {
                None
            };
            if let Some(meaning) = meaning
                && super::aliases::expand_alias(&glued.to_lowercase()).is_some()
            {
                let advice = format!(". {meaning}, write `{glued}`");
                if !suffixes.contains(&advice) {
                    suffixes.push_str(&advice);
                }
            }
            fixed
        })
        .collect();
    (!moved.is_empty() && parse_and_validate(&parts.join("; ")).is_ok()).then(|| {
        format!(
            "Flags go at the start of the roll: {}{}",
            moved.join(", "),
            suffixes
        )
    })
}

/// The flag typed last in one roll's dice, and the dice before it: spaced
/// (`2d6 + 3 p`), or glued onto dice or a number (`1d20p`, `2d6+3s`), which
/// said "Unable to parse combined modifier". A glued flag is read only after a
/// word that starts with a digit, so `d6s` (D6 System) and `alien4s` keep their
/// own advice, and only where the dice don't read with it (`alien4s2p` pushes).
fn last_flag(dice: &str) -> Option<(&str, &str)> {
    let digit = |c: char| c.is_ascii_digit();
    let (before, last) = dice.rsplit_once(char::is_whitespace).unwrap_or(("", dice));
    if ROLL_FLAGS.contains(&last.to_lowercase().as_str()) {
        let before = before.trim_end();
        return (!before.is_empty()).then_some((before, last));
    }
    if !last
        .trim_start_matches(['+', '-', '*', '/'])
        .starts_with(digit)
        || parse_and_validate(dice).is_ok()
    {
        return None;
    }
    ROLL_FLAGS.iter().find_map(|flag| {
        let at = dice.len().checked_sub(flag.len())?;
        let (rest, glued) = (dice.get(..at)?, dice.get(at..)?);
        // `4d6s` may be D6 System (`d6s4`): d6_system_spelling names both
        let d6_system = flag == &"s" && rest.to_ascii_lowercase().ends_with("d6");
        (glued.eq_ignore_ascii_case(flag) && rest.ends_with(digit) && !d6_system)
            .then_some((rest.trim_end(), glued))
    })
}

/// A game-system word typed with a slipped space, for a roll that already
/// failed: `alien 4`, `sw 8` and `vtm 7h2` said "Invalid dice expression:
/// alien", and `cs3` (the Cypher task is written `cs 3`) "Invalid dice
/// expression: cs3". The rolls that roll spaced (`ms 45`, `sil 3`) are glued
/// before parsing (`glue_spaced_alias_numbers`); this only rewords an error,
/// so no roll that rolls can change: `3 dp` stays three plot dice. A word that
/// is an alias on its own keeps its own message (`4cod 8`, `tdh4 c`).
///
/// Each fix costs one parse of the corrected roll, at most four.
fn slipped_space_hint(input: &str) -> Option<String> {
    // Over the limit, the length is the one thing to fix
    if input.chars().count() > MAX_INPUT_LENGTH {
        return None;
    }
    let mut hints: Vec<SlippedSpace> = Vec::new();
    let mut text = input.to_string();
    // A roll has at most four `;` parts, so four fixes cover a slip in each
    for fixes_left in (0..4).rev() {
        let Some(fix) = slipped_space_fix(&text) else {
            break;
        };
        let parsed = parse_and_validate(&fix.text);
        // A word like `cs4` can be wrong for another reason (`1d20 cs4 cs4`
        // repeats it); a space that doesn't fix the roll is no advice, unless
        // the slips after it do: `mm 2 e 3 t` needs both `2e` and `3t`. The
        // roll's own error follows any advice already given, as it does when
        // no slip is left: `tbe65 e4; alien 4` said only "Write `alien4`"
        if parsed.is_err() && !fix.always_wrong && !slips_fix_roll(&fix.text, fixes_left) {
            if hints.is_empty() {
                break;
            }
            let rest = parse_and_validate(&text).err()?;
            return Some(format!("{}. {rest}", join_hints(&hints)));
        }
        // `alien 4; alien 4` needs the advice once, and `alien5 s 2` only the
        // whole word: "Write `s2`" then "Write `alien5s2`" said the same twice.
        // Only a word the new fix rewrites goes: `alien 4; alien4 s 2` keeps
        // `alien4` though `alien4s2` contains it
        hints.retain(|hint| {
            hint.hint != fix.hint
                && !(hint.span.start < fix.old.end && fix.old.start < hint.span.end)
        });
        for hint in &mut hints {
            if hint.span.start >= fix.old.end {
                let len = hint.span.len();
                hint.span.start = hint.span.start - fix.old.len() + fix.span.len();
                hint.span.end = hint.span.start + len;
            }
        }
        let fixed = fix.text.clone();
        hints.push(fix);
        match parsed {
            Ok(_) => return Some(join_hints(&hints)),
            Err(next) if slipped_space_fix(&fixed).is_none() => {
                // `ess 1d8 s`: the flag typed last has its own advice too
                let next = flag_typed_last_hint(&fixed).unwrap_or_else(|| next.to_string());
                return Some(format!("{}. {next}", join_hints(&hints)));
            }
            Err(_) => text = fixed,
        }
    }
    (!hints.is_empty()).then(|| join_hints(&hints))
}

fn join_hints(hints: &[SlippedSpace]) -> String {
    let hints: Vec<&str> = hints.iter().map(|hint| hint.hint.as_str()).collect();
    hints.join(". ")
}

/// Whether fixing the slipped spaces left in `text`, at most `fixes` more,
/// makes it roll
fn slips_fix_roll(text: &str, fixes: usize) -> bool {
    if parse_and_validate(text).is_ok() {
        return true;
    }
    fixes > 0 && slipped_space_fix(text).is_some_and(|fix| slips_fix_roll(&fix.text, fixes - 1))
}

/// A slipped space fixed: the roll as it should have been typed, and how.
struct SlippedSpace {
    text: String,
    hint: String,
    /// Where the fixed word was in the text before the fix (`alien 4`), and
    /// where it is after it (`alien4`)
    old: std::ops::Range<usize>,
    span: std::ops::Range<usize>,
    /// Only a count glued to its letters (`dn 3`), tried after every other slip
    count_only: bool,
    /// A word that is no alias and no modifier on its own (`alien` in `alien 4`)
    /// is wrong wherever it stands, so the advice holds even when the fixed roll
    /// fails for another reason, whose error then follows it
    always_wrong: bool,
}

/// The first slipped space in `input`'s dice text, as the roll with it fixed
/// and the hint that says how.
fn slipped_space_fix(input: &str) -> Option<SlippedSpace> {
    let expands = |text: &str| super::aliases::expand_alias(text).is_some();
    let words = dice_words(input);
    // `alien 4`: the word alone is no alias, glued to the next one it is
    let joined: Vec<SlippedSpace> = words
        .windows(2)
        .filter_map(|pair| {
            let [(run, first_range, first), (next_run, next_range, next)] = pair else {
                return None;
            };
            // Math glued on (`sw 8+2`) is no part of the alias word
            let glued = format!("{first}{}", before_math(next));
            // `a5e ex1` is written with its space: the alias takes it either way
            let spaced = format!("{first} {}", before_math(next));
            let bare_word = first.starts_with(|c: char| c.is_ascii_alphabetic()) && !expands(first);
            // `+ess 1d8s`: the sign is part of the alias word. It was told to move
            // the `s` as a flag, or to drop the `+`, which loses the Edge. Of the
            // dice only `+d20` and `+d%`: `5 +d 6` is 5 plus a d6, and `5 +d6`
            // rolls 5 sets with advantage
            let signed_word = first.strip_prefix(['+', '-']).is_some_and(|word| {
                word.starts_with(|c: char| c.is_ascii_alphabetic())
                    && (word != "d" || matches!(before_math(next), "20" | "%"))
            }) && !expands(first);
            // `2lf4 f`, `4cod r`: a whole alias, then the letters that end another
            // one. A flag is left out (`alien4s2 p` may be private or a push, and
            // its own advice offers both), and so is a number (`4cod 8` has its own)
            // Conan takes its Target Number spaced or packed (`conan tn12`,
            // `conantn12`), so the space is never the slip: `conan tn0` was told
            // to write `conantn0`, refused for the same out-of-range number
            // With math after it (`ess1d8 s + 2`) the letter ends the word: a flag
            // typed late goes last
            let math_follows = before_math(next).len() < next.len()
                || input[next_range.end..]
                    .trim_start()
                    .starts_with(['+', '-', '*', '/']);
            let suffix = expands(first)
                && next.starts_with(|c: char| c.is_ascii_alphabetic())
                && (math_follows || !ROLL_FLAGS.contains(&before_math(next)))
                && !super::aliases::is_conan_skill_test(&glued);
            // `6 yz`, `4 cod`: a pool split from its alias word
            let pool = first.bytes().all(|b| b.is_ascii_digit())
                && next.starts_with(|c: char| c.is_ascii_alphabetic());
            let alias = (bare_word || signed_word || suffix || pool)
                && !expands(&spaced)
                && expands(&glued);
            // `conan tn 12`, `4d10 t 8`: a modifier split from its number
            let number = before_math(next);
            // Not `3 d 6`: that is spaced dice, and `3 d6` would roll a set
            let modifier = bare_word
                && first != "d"
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
                && parse_modifier_token(first).is_err()
                && parse_modifier_token(&glued).is_ok();
            // `cod 5`, `yz 6`: a pool typed after a word that takes it in front.
            // The general hint said "like `4cod`", not the player's `5cod`. Not
            // when the word has a number too: `wod 4 8` (pool 4, difficulty 8)
            // was told to write `8wod4`, which swaps them. The 6 of `d6l` is its name
            let number_first = format!("{number}{first}");
            if run == next_run
                && bare_word
                && (first == "d6l" || first.bytes().all(|b| b.is_ascii_alphabetic()))
                && !number.is_empty()
                && number.bytes().all(|b| b.is_ascii_digit())
                && !expands(&glued)
                && !expands(&spaced)
                && expands(&number_first)
            {
                let first_typed = &input[first_range.clone()];
                let after_number = &input[next_range.start + number.len()..];
                return Some(SlippedSpace {
                    text: format!(
                        "{}{number}{first_typed}{after_number}",
                        &input[..first_range.start]
                    ),
                    hint: format!("Write `{number_first}`: the number goes first"),
                    old: first_range.start..next_range.start + number.len(),
                    span: first_range.start..first_range.start + number_first.len(),
                    count_only: false,
                    // Only when it rolls: `cod 0` isn't fixed by `0cod`
                    always_wrong: false,
                });
            }
            // `wng dn 3`, `mm 2 e`, `alien5 s 2`: a count split from the letters
            // of a system's own token (no alias word, no modifier). Uncertain,
            // so told only when gluing makes the roll roll; not `d` (`3 d 6`)
            let letters =
                |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_alphabetic());
            let digits = |word: &str| !word.is_empty() && word.bytes().all(|b| b.is_ascii_digit());
            // Not a set count before its alias either (`3 mm 2 e`)
            let count = (bare_word && letters(first) && first != "d" && digits(number))
                || (digits(first) && letters(next) && next != "d" && !expands(next));
            (run == next_run && (alias || modifier || count)).then(|| SlippedSpace {
                text: format!(
                    "{}{}",
                    &input[..first_range.end],
                    &input[next_range.start..]
                ),
                hint: format!("Write `{glued}` in one word"),
                old: first_range.start..next_range.start + number.len(),
                span: first_range.start..first_range.start + glued.len(),
                count_only: !(alias || modifier),
                // A word that is no alias, or a suffix that is no modifier on its
                // own (`r` of `4cod r`), is wrong wherever it stands, so the advice
                // holds beside another slip (`4cod r; alien 4`). A pool number
                // (`6 yz`), a modifier's number (`tn 12`) or `tbe65 e4` (could be
                // an explode) is told to glue only when that fixes the roll.
                always_wrong: alias
                    && !pool
                    && (bare_word
                        || signed_word
                        || parse_modifier_token(before_math(next)).is_err()),
            })
        })
        .collect();
    // A certain slip first: an uncertain one that doesn't fix the roll ends the
    // advice, and `tbe65 e4; alien 4` lost the `alien4` hint. A count glued to
    // its letters comes last: `p 10 - cod 5` was told nothing for `p10`
    let certain = joined
        .iter()
        .position(|fix| fix.always_wrong)
        .or_else(|| joined.iter().position(|fix| !fix.count_only))
        .unwrap_or(0);
    let joined = joined.into_iter().nth(certain);
    // `cs3`: the alias writes a space after its word
    let split = || {
        words.iter().find_map(|(_, range, word)| {
            let word = before_math(word);
            let letters = word.find(|c: char| !c.is_ascii_alphabetic())?;
            if letters == 0 || expands(word) {
                return None;
            }
            let spaced = format!("{} {}", &word[..letters], &word[letters..]);
            expands(&spaced).then(|| {
                let at = range.start + letters;
                SlippedSpace {
                    text: format!("{} {}", &input[..at], &input[at..]),
                    hint: format!("Write `{spaced}` with a space"),
                    old: range.start..range.start + word.len(),
                    span: range.start..range.start + spaced.len(),
                    count_only: false,
                    always_wrong: false,
                }
            })
        })
    };
    joined.or_else(split)
}

/// The words of `input`'s dice text, lowercased, each with the run it is in
/// and its byte range in `input`. A label, comment or `;` starts a new run, so
/// words on either side of one are never read as one word.
fn dice_words(input: &str) -> Vec<(usize, std::ops::Range<usize>, String)> {
    let mut words = Vec::new();
    let mut run = 0;
    let mut start = None;
    let push = |words: &mut Vec<_>, run, range: std::ops::Range<usize>| {
        let word = input[range.clone()].to_ascii_lowercase();
        words.push((run, range, word));
    };
    for ((index, ch), (_, part)) in input.char_indices().zip(text_parts(input)) {
        // A `;` ends a roll as a label or comment does, glued or not (`alien 4; 1d6`)
        let boundary = part != TextPart::Dice || ch == ';';
        if let Some(begin) = start
            && (boundary || ch.is_whitespace())
        {
            push(&mut words, run, begin..index);
            start = None;
        }
        if boundary {
            run += 1;
        } else if start.is_none() && !ch.is_whitespace() {
            start = Some(index);
        }
    }
    if let Some(begin) = start {
        push(&mut words, run, begin..input.len());
    }
    words
}

/// `word` up to any math glued onto it: `8` of `8+2`.
fn before_math(word: &str) -> &str {
    word.split(['+', '-', '*', '/']).next().unwrap_or(word)
}

/// `input` parsed with its own errors, without the hints `parse_dice_string` adds
pub(super) fn parse_and_validate(input: &str) -> Result<Vec<DiceRoll>> {
    let mut rolls = parse_rolls(input)?;
    for roll in &mut rolls {
        place_cancel_after_counts(roll);
    }
    for roll in &rolls {
        validate_number_divided_by_roll(roll)?;
        validate_dice_math_on_success_pool(roll)?;
        validate_single_use_modifiers(roll)?;
        validate_zero_dice_forged_dark(roll)?;
        validate_no_math_on_dice_count(roll)?;
        validate_plot_operands(roll)?;
        validate_system_rolls(roll)?;
        validate_math_after_failure_count(roll)?;
        validate_math_between_targets(roll)?;
        validate_cancel_has_failures(roll)?;
        validate_godbound_operands(roll)?;
        validate_implosion_readers(roll)?;
        validate_scaled_implosion(roll)?;
        // Each hides what the other shows: `s 3 nr 1d6` replied with nothing
        if roll.simple && roll.no_results {
            return Err(anyhow!(
                "`s` shows only the result and `nr` only the dice; use one of them"
            ));
        }
    }
    Ok(rolls)
}

/// The plot roller reads every pooled die as a plot face, so an added `+ 1d6`
/// is one more plot die. Any other dice operand was read as faces too: the d20
/// in `dp + 1d20 + 5` errored on a 20 and showed a 5 as an Opportunity. The
/// Cosmere test die is rolled beside the plot die, so the error says how.
fn validate_plot_operands(roll: &DiceRoll) -> Result<()> {
    if !roll
        .modifiers
        .iter()
        .any(|m| matches!(m, Modifier::PlotDie))
    {
        return Ok(());
    }
    let foreign_dice = roll.modifiers.iter().any(|m| match m {
        Modifier::AddDice(operand) => operand.sides != 6,
        Modifier::SubtractDice(_) | Modifier::MultiplyDice(_) | Modifier::DivideDice(_) => true,
        _ => false,
    });
    if foreign_dice {
        return Err(anyhow!(
            "Plot dice only add more plot dice (`+ 1d6`); roll other dice beside them: `1d20 + 5; dp`"
        ));
    }
    Ok(())
}

/// What a game system's roller reads of a roll. The rest used to be dropped
/// without a word (`conan t12`, `sw8 ie4`, `cd4 + 1d6`, `ms45 * 2`, `5d6 sil`,
/// `tdh4 * 2` doubling only the dice), so it is refused: a roll rolls what it
/// says or errors.
struct SystemRoll {
    name: &'static str,
    /// The alias that writes this roll, for the error
    alias: &'static str,
    /// The dice its alias writes. The roller rolls its own, so other dice
    /// written in front of a raw system token were ignored.
    own_dice: fn(&DiceRoll, &Modifier) -> bool,
    /// The keep, drop, explode, reroll and success-counting modifiers its
    /// roller ignores or can't read, and how the error names them
    ignores_rule: fn(&Modifier) -> bool,
    rule_refusal: &'static str,
    /// `+ 1d6`-style dice operands, by operator
    ignores_operand: fn(&DiceRoll, &Modifier) -> bool,
    /// Numbers: `+ 2`, `* 2`
    ignores_number: fn(&DiceRoll, &Modifier) -> bool,
    /// Said when a number is refused
    number_advice: &'static str,
    /// What it says when added dice are refused, in place of "can't take
    /// added dice"
    operand_refusal: Option<&'static str>,
    /// What it says when its own dice are refused, in place of "rolls its own
    /// dice": `wng 4d10` writes its dice after the word, not in front
    own_dice_refusal: Option<&'static str>,
}

fn any_dice(_: &DiceRoll, _: &Modifier) -> bool {
    true
}

fn nothing(_: &DiceRoll, _: &Modifier) -> bool {
    false
}

fn everything(_: &DiceRoll, _: &Modifier) -> bool {
    true
}

/// `*` and `/`: these systems add a bonus to the die but apply other math
/// to their dice alone (`wit + 3 * 2` was 9 * 2 + 3).
fn scaling(_: &DiceRoll, modifier: &Modifier) -> bool {
    matches!(
        modifier,
        Modifier::Multiply(_)
            | Modifier::Divide(_)
            | Modifier::MultiplyDice(_)
            | Modifier::DivideDice(_)
    )
}

fn has_modifier(roll: &DiceRoll, is: fn(&Modifier) -> bool) -> bool {
    roll.modifiers.iter().any(is)
}

/// The rules for `modifier` if it is a system whose roller reads only part of
/// a roll.
fn system_roll(modifier: &Modifier) -> Option<SystemRoll> {
    let rules = |name, alias, own_dice| SystemRoll {
        name,
        alias,
        own_dice,
        ignores_rule: is_dice_rule,
        rule_refusal: EVERY_DICE_RULE,
        ignores_operand: nothing,
        ignores_number: nothing,
        number_advice: "",
        operand_refusal: None,
        own_dice_refusal: None,
    };
    Some(match modifier {
        Modifier::Silhouette(_) => rules("Silhouette", "sil3", |roll, _| {
            roll.count == 1 && roll.sides == 6
        }),
        Modifier::SavageWorlds(_) => rules("Savage Worlds", "sw8", |roll, _| {
            roll.count == 2 && roll.sides == 1
        }),
        Modifier::BraveNewWorld(_) => rules("Brave New World", "bnw3", |roll, _| roll.sides == 6),
        Modifier::MarvelMultiverse(..) => rules("Marvel Multiverse", "mm 2e", |roll, _| {
            roll.count == 3 && roll.sides == 6
        }),
        // It totals the dice written (`1d1 mnm` is a fixed roll)
        Modifier::MutantsMasterminds => rules("Mutants & Masterminds", "mnm", any_dice),
        Modifier::D6System(_) => rules("D6 System", "d6s4", |roll, _| {
            roll.count == 1 && roll.sides == 1
        }),
        Modifier::Mothership(..) => SystemRoll {
            ignores_operand: everything,
            ignores_number: everything,
            number_advice: "; a skill bonus goes on the target (`ms45 + 10`)",
            ..rules("Mothership", "ms45", |roll, _| {
                (1..=2).contains(&roll.count) && roll.sides == 100
            })
        },
        Modifier::Wfrp(_) => SystemRoll {
            ignores_operand: everything,
            ignores_number: everything,
            number_advice: "; one bonus goes on the target (`wfrp45 + 20`)",
            ..rules("Warhammer Fantasy", "wfrp45", |roll, _| {
                roll.count == 1 && roll.sides == 100
            })
        },
        // A skill test counts successes and drops math; a combined attack
        // without a Target Number adds it to the damage (`conan3cd5 + 2`).
        // Added d6s are combat dice. Other added dice were shown but never
        // scored (`conan tn12 + 1d20`): extra d20s go in the count.
        Modifier::ConanSkill(_) => SystemRoll {
            ignores_operand: |_, operand| !matches!(operand, Modifier::AddDice(dice) if dice.sides == 6),
            operand_refusal: Some(
                "take only added d6s, as combat dice; write extra d20s in the count, like \
                 `conan3 tn12`",
            ),
            ignores_number: |roll, _| {
                !has_modifier(roll, |m| matches!(m, Modifier::ConanCombat(_)))
                    || has_modifier(roll, |m| matches!(m, Modifier::TwoD20Test { .. }))
            },
            number_advice: "; a Conan skill test counts successes",
            ..rules(
                "Conan",
                "conan tn12",
                |roll, modifier| matches!(modifier, Modifier::ConanSkill(n) if roll.count == *n && roll.sides == 20),
            )
        },
        Modifier::ConanCombat(_) => SystemRoll {
            // A combined attack's combat dice are an operand of its d20s
            ignores_operand: |roll, _| {
                !has_modifier(roll, |m| matches!(m, Modifier::ConanSkill(_)))
            },
            ..rules("Conan combat dice", "cd4", |roll, modifier| {
                let Modifier::ConanCombat(n) = modifier else {
                    return false;
                };
                // With skill dice, the combat dice are the operand `conan3cd5`
                // writes: a separate token (`conan cd4`) was dropped
                if has_modifier(roll, |m| matches!(m, Modifier::ConanSkill(_))) {
                    roll.modifiers.iter().any(|m| {
                        matches!(m, Modifier::AddDice(operand) if operand.count == *n && operand.sides == 6)
                    })
                } else {
                    roll.count == *n && roll.sides == 6
                }
            })
        },
        // Its number is the pool a glitch is read against: raw `10d6 t5
        // shadowrun2` glitched on 2 of its 10 dice
        Modifier::Shadowrun(_) => SystemRoll {
            ignores_rule: no_rule,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            ..rules(
                "Shadowrun",
                "sr6",
                |roll, modifier| matches!(modifier, Modifier::Shadowrun(n) if roll.count == *n && is_d6_face(roll.sides)),
            )
        },
        // Righteous Fury is the die exploding on its maximum, which the alias
        // writes for any dice (`dh 1d5` is `1d5 ie5 dh`): raw `4d6 dh`, with no
        // explosion, was plain dice.
        Modifier::DarkHeresy => SystemRoll {
            ignores_rule: no_rule,
            ..rules("Dark Heresy", "dh 2d10", |roll, _| {
                roll.modifiers.iter().any(
                    |m| matches!(m, Modifier::ExplodeIndefinite(Some(on)) if *on == roll.sides),
                )
            })
        },
        // It rolls a fresh pool of d10s and counts it, so every dice rule and
        // added die was dropped: `vtm5h1 ir9` still showed 1s, `vtm5h1 + 2d10`
        // counted 5 dice, and raw `5d6 vtm5p5h1` rolled d10s.
        Modifier::VampireMasquerade5(..) => SystemRoll {
            ignores_operand: everything,
            operand_refusal: Some("can't take added dice; count them in the pool instead"),
            ..rules(
                "Vampire",
                "vtm7h2",
                |roll, modifier| matches!(modifier, Modifier::VampireMasquerade5(pool, _) if roll.count == *pool && roll.sides == 10),
            )
        },
        Modifier::Fudge => SystemRoll {
            ignores_rule: no_rule,
            ignores_operand: everything,
            ignores_number: scaling,
            number_advice: "; add or subtract a number instead, like `4df + 2`",
            ..rules("Fudge", "4df", any_dice)
        },
        // A target read the faces as numbers: with math before it (`dp + 2
        // t5`) a face past 6 failed only when it came up
        Modifier::PlotDie => SystemRoll {
            ignores_rule: is_success_rule,
            rule_refusal: SUCCESS_RULES,
            ignores_number: scaling,
            number_advice: "; add or subtract a number instead, like `3dp + 2`",
            ..rules("Plot dice", "3dp", any_dice)
        },
        Modifier::Witcher => SystemRoll {
            ignores_rule: success_or_explode,
            rule_refusal: SUCCESS_OR_EXPLODE,
            ignores_number: scaling,
            number_advice: "; add or subtract a number instead, like `wit + 2`",
            ..rules("Witcher", "wit", any_dice)
        },
        Modifier::CyberpunkRed => SystemRoll {
            ignores_rule: success_or_explode,
            rule_refusal: SUCCESS_OR_EXPLODE,
            ignores_number: scaling,
            number_advice: "; add or subtract a number instead, like `cpr + 2`",
            ..rules("Cyberpunk Red", "cpr", any_dice)
        },
        // Dice after `*` or `/` scaled only part of the roll, as a number
        // did: `ess1d8 * 1d4` multiplied the d20 and then added the skill die
        Modifier::Essence20(..) => SystemRoll {
            ignores_rule: no_rule,
            ignores_number: scaling,
            ignores_operand: scaling,
            operand_refusal: Some(
                "can't be multiplied or divided by dice; add or subtract them (`ess1d8 + 1d4`)",
            ),
            number_advice: "; add or subtract a number instead, like `ess1d8 + 2`",
            ..rules("Essence20", "ess1d8", any_dice)
        },
        // A count read the dice with the Rating added to each (`tdh4 t5`)
        Modifier::DarkestHouse(_) => SystemRoll {
            ignores_rule: is_success_rule,
            rule_refusal: SUCCESS_RULES,
            ignores_number: scaling,
            ignores_operand: scaling,
            operand_refusal: Some(
                "can't be multiplied or divided by dice; add or subtract them (`tdh4 + 1d6`)",
            ),
            number_advice: "; add or subtract a number instead, like `tdh4 + 2`",
            ..rules("The Darkest House", "tdh4", any_dice)
        },
        // These read their own result (the highest die, Hope and Fear, BODY
        // and STUN, the damage chart): a target or failure count was ignored
        // (`fitd2 t5`, `gb t5`) or printed a count beside a result it
        // contradicted (`dheart t5`, `3hsh tl12` counted every die).
        Modifier::ForgedDark => SystemRoll {
            ignores_rule: is_success_rule,
            rule_refusal: SUCCESS_RULES,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            own_dice_refusal: Some(D6_DICE),
            ..rules("Forged in the Dark", "fitd2", d6_pool)
        },
        Modifier::WildWords(_) => SystemRoll {
            ignores_rule: is_success_rule,
            rule_refusal: SUCCESS_RULES,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            own_dice_refusal: Some(D6_DICE),
            ..rules("Wild Words", "ww4", d6_pool)
        },
        // The half die is a d3: added (`2.5hsn` is `2d6 hsn + 1d3`) or on its
        // own (`0.5hsk` is `1d3 hsk`). Only plain added dice: BODY is read from
        // every die shown, so `2hsn - 1d6` added the subtracted die's BODY,
        // `2hsk * 1d6` multiplied BODY by a die, `2hsn + 2d6 k1` counted the
        // dropped die, and `2hsn + 1d6 hsn` noted the damage twice.
        Modifier::HeroSystem(kind) => {
            let hero = SystemRoll {
                ignores_rule: is_success_rule,
                rule_refusal: SUCCESS_RULES,
                ignores_operand: |_, operand| match operand {
                    Modifier::AddDice(dice) => {
                        !is_hero_die(dice.sides) || !dice.modifiers.is_empty()
                    }
                    other => is_dice_operand(other),
                },
                own_dice_refusal: Some("rolls d6s, or a d3 for the half die"),
                ..rules("Hero System", "", |roll, _| is_hero_die(roll.sides))
            };
            match kind {
                // Normal damage reads BODY from every die rolled, dropped ones
                // too (`4d6 hsn kl2`), and `* 2` scaled STUN but not BODY
                HeroSystemType::Normal => SystemRoll {
                    alias: "2hsn",
                    ignores_rule: |modifier| is_success_rule(modifier) || drops_dice(modifier),
                    rule_refusal: DROP_OR_SUCCESS_RULES,
                    ignores_number: scaling,
                    number_advice: "; BODY can't be scaled, so add or subtract a number instead, like `2hsn + 1`",
                    operand_refusal: Some(
                        "take only plain added d6s (`+ 1d6`), or a d3 for the half die (`2.5hsn`)",
                    ),
                    ..hero
                },
                HeroSystemType::Killing => SystemRoll {
                    alias: "3hsk",
                    operand_refusal: Some(
                        "take only plain added d6s (`+ 1d6`), or a d3 for the half die (`2.5hsk`)",
                    ),
                    ..hero
                },
                HeroSystemType::Hit => SystemRoll {
                    alias: "3hsh",
                    operand_refusal: Some("take only plain added d6s (`+ 1d6`)"),
                    ..hero
                },
            }
        }
        Modifier::Godbound(_) => SystemRoll {
            ignores_rule: is_success_rule,
            rule_refusal: SUCCESS_RULES,
            ..rules("Godbound", "gb 3d8", any_dice)
        },
        // Read as exactly two dice: an explosion added a third and the roll
        // failed only when a die came up at its maximum (`dheart e`), and a
        // keep or drop (`dheart k1`) took Fear off the total but not the note
        Modifier::ForgedDarkZero => SystemRoll {
            ignores_rule: changes_two_dice,
            rule_refusal: TWO_DICE_RULES,
            own_dice_refusal: Some(D6_DICE),
            ..rules("Forged in the Dark", "fitd0", d6_pool)
        },
        // These count or read each d6 (sixes, the target, Icons) and nothing
        // else about the roll
        Modifier::Alien | Modifier::AlienStress { .. } => SystemRoll {
            ignores_rule: no_rule,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            own_dice_refusal: Some(D6_DICE),
            ..rules("Alien", "alien4", d6_pool)
        },
        Modifier::LaserFeelings(..) => SystemRoll {
            ignores_rule: no_rule,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            own_dice_refusal: Some(D6_DICE),
            ..rules("Lasers & Feelings", "2lf4", d6_pool)
        },
        Modifier::WrathGlory(..) => SystemRoll {
            ignores_rule: no_rule,
            ignores_operand: non_d6_operand,
            operand_refusal: Some(D6_OPERANDS),
            own_dice_refusal: Some(D6_DICE),
            ..rules("Wrath & Glory", "wng 4d6", d6_pool)
        },
        Modifier::Daggerheart => SystemRoll {
            ignores_rule: changes_two_dice,
            rule_refusal: TWO_DICE_RULES,
            ..rules("Daggerheart", "dheart", any_dice)
        },
        _ => return None,
    })
}

/// For systems that read each die as a d6: an added d10 was read the same
/// way, so `ww3 + 1d10` and `2lf4 + 1d20` errored only when it came up 7 or
/// more, and `fitd2 + 1d10` said UNKNOWN.
const D6_OPERANDS: &str = "take only added d6s (`+ 1d6`)";
const D6_DICE: &str = "rolls d6s";

/// The dice of a system that reads each die as a d6. Raw `2d10 fitd` said
/// UNKNOWN whenever a die came up 7 or more. A d1 always shows a face a d6
/// has, and pins the roll in tests (`4d1 wngt + 2`).
fn d6_pool(roll: &DiceRoll, _: &Modifier) -> bool {
    is_d6_face(roll.sides)
}

fn non_d6_operand(_: &DiceRoll, operand: &Modifier) -> bool {
    operand_dice(operand).is_some_and(|dice| !is_d6_face(dice.sides))
}

fn is_d6_face(sides: u32) -> bool {
    matches!(sides, 6 | 1)
}

fn is_hero_die(sides: u32) -> bool {
    is_d6_face(sides) || sides == 3
}

const EVERY_DICE_RULE: &str = "keep, drop, explode, reroll or success-counting modifiers";
const SUCCESS_RULES: &str = "target, failure or botch counts";
const SUCCESS_OR_EXPLODE: &str = "exploding dice or target, failure or botch counts";
const TWO_DICE_RULES: &str =
    "keep, drop, advantage or exploding dice, or target, failure or botch counts";
const DROP_OR_SUCCESS_RULES: &str = "keep, drop or advantage, or target, failure or botch counts";

fn no_rule(_: &Modifier) -> bool {
    false
}

/// Witcher and Cyberpunk Red read one d10: an exploded die broke the roll,
/// and only on the rolls where it came up.
fn success_or_explode(modifier: &Modifier) -> bool {
    is_success_rule(modifier)
        || matches!(
            modifier,
            Modifier::Explode(_) | Modifier::ExplodeIndefinite(_)
        )
}

/// Daggerheart and a zero-dice Forged in the Dark roll read exactly two dice
/// (Hope and Fear, the lower of two): anything that adds or drops one breaks it.
fn changes_two_dice(modifier: &Modifier) -> bool {
    success_or_explode(modifier) || drops_dice(modifier)
}

/// Keep, drop and advantage: they set dice aside, which a roller that reads
/// every die shown still counts.
fn drops_dice(modifier: &Modifier) -> bool {
    matches!(
        modifier,
        Modifier::KeepHigh(_)
            | Modifier::KeepLow(_)
            | Modifier::KeepMiddle(_)
            | Modifier::Drop(_)
            | Modifier::Advantage(_)
            | Modifier::Disadvantage(_)
    )
}

/// Generic success counting; a system's own test (Conan's `tn12`) is not one.
fn is_success_rule(modifier: &Modifier) -> bool {
    (modifier.is_target() && !matches!(modifier, Modifier::TwoD20Test { .. }))
        || matches!(modifier, Modifier::Cancel)
}

/// Keep, drop, explode, implode, reroll, advantage and success counting.
fn is_dice_rule(modifier: &Modifier) -> bool {
    modifier_kind(modifier) == ModifierKind::PlainDice || is_success_rule(modifier)
}

fn is_dice_operand(modifier: &Modifier) -> bool {
    operand_dice(modifier).is_some()
}

fn is_number(modifier: &Modifier) -> bool {
    matches!(
        modifier,
        Modifier::Add(_)
            | Modifier::Subtract(_)
            | Modifier::Multiply(_)
            | Modifier::Divide(_)
            | Modifier::NumberDividedByRoll(_)
    )
}

/// Imploded dice of a `*` or `/` operand come off that operand before it
/// scales the roll, which the reply's flat list of dice groups can't show.
fn validate_scaled_implosion(roll: &DiceRoll) -> Result<()> {
    let scaled_implosion = roll.modifiers.iter().any(|m| match m {
        Modifier::MultiplyDice(operand) | Modifier::DivideDice(operand) => operand
            .modifiers
            .iter()
            .any(|m| matches!(m, Modifier::Implode(_))),
        _ => false,
    });
    if scaled_implosion {
        return Err(anyhow!(
            "Dice after `*` or `/` can't implode (`i`); implode the dice you add or subtract"
        ));
    }
    Ok(())
}

fn validate_system_rolls(roll: &DiceRoll) -> Result<()> {
    let systems: Vec<(&Modifier, SystemRoll)> = roll
        .modifiers
        .iter()
        .filter_map(|m| system_roll(m).map(|system| (m, system)))
        .collect();
    // Every system's own dice first: a combined attack written apart (`2d20
    // conan2 3d8 cd3`) said why before its stray dice were refused
    for (system_modifier, system) in &systems {
        if !(system.own_dice)(roll, system_modifier) {
            if matches!(system_modifier, Modifier::ConanCombat(_))
                && has_modifier(roll, |m| matches!(m, Modifier::ConanSkill(_)))
            {
                return Err(anyhow!(
                    "Write a combined attack as one word with its d20 count: `conan3cd5`"
                ));
            }
            return Err(match system.own_dice_refusal {
                Some(refusal) => anyhow!("{} {refusal}: write `{}`", system.name, system.alias),
                None => anyhow!(
                    "{} rolls its own dice: write `{}` without dice in front",
                    system.name,
                    system.alias
                ),
            });
        }
    }
    for (_, system) in &systems {
        let SystemRoll { name, alias, .. } = system;
        for other in &roll.modifiers {
            if is_dice_operand(other) && (system.ignores_operand)(roll, other) {
                return Err(match system.operand_refusal {
                    Some(refusal) => anyhow!("{name} rolls (`{alias}`) {refusal}"),
                    None => anyhow!("{name} rolls (`{alias}`) can't take added dice"),
                });
            }
            let refused = if is_number(other) {
                (system.ignores_number)(roll, other).then_some("this math")
            } else if (system.ignores_rule)(other) {
                Some(system.rule_refusal)
            } else {
                None
            };
            if let Some(what) = refused {
                let advice = if is_number(other) {
                    system.number_advice
                } else {
                    ""
                };
                return Err(anyhow!(
                    "{name} rolls (`{alias}`) can't take {what}{advice}"
                ));
            }
        }
    }
    // A dice operand is rolled with its own modifiers: `1d20 + 5d6 sil`
    operands(roll).try_for_each(validate_system_rolls)
}

/// The roller cancels where `c` is written, so a `c` before the counts it
/// cancels (`4d10 t8 c f1`) found no failures yet, did nothing, and noted
/// that `f#` was missing. It goes after the last count, as in `4d10 t8 f1 c`.
fn place_cancel_after_counts(roll: &mut DiceRoll) {
    let cancel = roll
        .modifiers
        .iter()
        .position(|m| matches!(m, Modifier::Cancel));
    let last_count = roll.modifiers.iter().rposition(Modifier::is_target);
    if let (Some(cancel), Some(last_count)) = (cancel, last_count)
        && cancel < last_count
    {
        let modifier = roll.modifiers.remove(cancel);
        roll.modifiers.insert(last_count, modifier);
    }
}

/// The dice operands of `roll` (`+ 2d6`, `* 1d4`).
fn operands(roll: &DiceRoll) -> impl Iterator<Item = &DiceRoll> {
    roll.modifiers.iter().filter_map(operand_dice)
}

/// The dice of a `+ 2d6`-style dice operand.
fn operand_dice(modifier: &Modifier) -> Option<&DiceRoll> {
    match modifier {
        Modifier::AddDice(operand)
        | Modifier::SubtractDice(operand)
        | Modifier::MultiplyDice(operand)
        | Modifier::DivideDice(operand) => Some(operand),
        _ => None,
    }
}

/// Whether `roll` or one of its dice operands has a modifier `is` matches.
fn has_anywhere(roll: &DiceRoll, is: fn(&Modifier) -> bool) -> bool {
    roll.modifiers.iter().any(is) || operands(roll).any(|operand| has_anywhere(operand, is))
}

/// Godbound written on an added operand charted that operand on its own: `1d1
/// gb + 3d1 gb` noted two charts, and `1d8 + 1d6 gb` charted only the d6. The
/// roll's `gb` already takes the operand in (`gb 1d8 + 1d6`).
fn validate_godbound_operands(roll: &DiceRoll) -> Result<()> {
    let operand_godbound =
        operands(roll).any(|operand| has_anywhere(operand, |m| matches!(m, Modifier::Godbound(_))));
    if operand_godbound {
        return Err(anyhow!(
            "Write `gb` once, before the dice, for the whole roll: `gb 1d8 + 1d6`"
        ));
    }
    Ok(())
}

/// Hero System reads BODY from every dice group, and Wild Words cuts dice by
/// finding them in a group, so an imploded group was read as dice rolled:
/// `2hsn + 2d6 i6` gained BODY from the dice that came off.
fn validate_implosion_readers(roll: &DiceRoll) -> Result<()> {
    let reads_groups = has_anywhere(roll, |m| {
        matches!(m, Modifier::HeroSystem(_) | Modifier::WildWords(_))
    });
    if reads_groups && has_anywhere(roll, |m| matches!(m, Modifier::Implode(_))) {
        return Err(anyhow!(
            "Hero System and Wild Words rolls can't implode (`i`)"
        ));
    }
    // Conan reads its added dice as rolled: implosion on them, and a target or
    // failure count of their own, changed nothing (`conan3cd5 + 2d6 i3`,
    // `conan tn12 + 2d20 t4`). Keep, explode and reroll do apply.
    let conan = has_modifier(roll, |m| {
        matches!(m, Modifier::ConanSkill(_) | Modifier::ConanCombat(_))
    });
    let unread = |m: &Modifier| matches!(m, Modifier::Implode(_)) || is_success_rule(m);
    if conan && operands(roll).any(|operand| operand.modifiers.iter().any(unread)) {
        return Err(anyhow!(
            "Dice added to a Conan roll can't take `i`, `t` or `f`"
        ));
    }
    Ok(())
}

/// A cancel (`c`) without a failure count did nothing but leave a note. It
/// reads the failures of its own roll: an `f#` on an operand (`5d6l c`) didn't
/// feed the roll's `c`. An operand's `c` reads its own `f#`, or the roll's when
/// the operand counts with a target (`4wod8c + 2d10 t8 c`), and gives way to
/// the roll's `c`.
fn validate_cancel_has_failures(roll: &DiceRoll) -> Result<()> {
    let has = |dice: &DiceRoll, is: fn(&Modifier) -> bool| dice.modifiers.iter().any(is);
    let is_cancel = |m: &Modifier| matches!(m, Modifier::Cancel);
    let is_failure = |m: &Modifier| matches!(m, Modifier::Failure(_));
    let roll_failure = has(roll, is_failure);
    let roll_cancel = has(roll, is_cancel);
    let operand_unfed = operands(roll).any(|operand| {
        let inherits = roll_failure && has(operand, Modifier::sets_success_count);
        has(operand, is_cancel) && !roll_cancel && !has(operand, is_failure) && !inherits
    });
    if (roll_cancel && !roll_failure) || operand_unfed {
        return Err(anyhow!(
            "`c` cancels the 1s a failure count finds, so add one, like `4d10 t8 f1 c`"
        ));
    }
    Ok(())
}

/// Math between two counting modifiers (`4d10 t7 + 2 t8`, `4d10 t7 + 1 f1`)
/// is on neither the dice before counting nor the count after it, and the
/// roller dropped it.
fn validate_math_between_targets(roll: &DiceRoll) -> Result<()> {
    let first = roll.modifiers.iter().position(Modifier::is_target);
    let last = roll.modifiers.iter().rposition(Modifier::is_target);
    if let (Some(first), Some(last)) = (first, last)
        && roll.modifiers[first..last].iter().any(is_number)
    {
        return Err(anyhow!(
            "Math between two counts does nothing; put it before the first count to change each die, \
             or after the last to change the count"
        ));
    }
    Ok(())
}

/// Math the roller drops on failure counting without a target (`t#`), see
/// Modifier::sets_success_count: after `f#` (`4d10 f1 + 5`, and a leading
/// number, which goes there), and after `b#` when math also comes before it
/// (`4d1 + 1 b1 + 2`). Refused rather than rolled without the number.
fn validate_math_after_failure_count(roll: &DiceRoll) -> Result<()> {
    if roll.modifiers.iter().any(Modifier::sets_success_count) {
        return Ok(());
    }
    let numbers: Vec<usize> = roll
        .modifiers
        .iter()
        .enumerate()
        .filter(|(_, m)| is_number(m))
        .map(|(i, _)| i)
        .collect();
    let position = |is: fn(&Modifier) -> bool| roll.modifiers.iter().position(is);
    if let Some(failure) = position(|m| matches!(m, Modifier::Failure(_)))
        && numbers.iter().any(|&i| i > failure)
    {
        return Err(anyhow!(
            "Math can't go after a failure count or in front of the dice; put it before the count to \
             change each die (`4d10 + 1 f1`), or add a target like `t8`"
        ));
    }
    if let Some(botch) = position(|m| matches!(m, Modifier::Botch(_)))
        && numbers.iter().any(|&i| i < botch)
        && numbers.iter().any(|&i| i > botch)
    {
        return Err(anyhow!(
            "Math before a botch count changes each die, so math after it can't be added too; use one \
             or the other, or add a target like `t8`"
        ));
    }
    Ok(())
}

/// `fitd0` reads the lower of two dice, so nothing can join it: a bonus die
/// makes the pool one die (`fitd1`), not three. Advice to add dice, right for
/// `fitd2 + 1`, led here to a second refusal.
fn validate_zero_dice_forged_dark(roll: &DiceRoll) -> Result<()> {
    if !has_modifier(roll, |m| matches!(m, Modifier::ForgedDarkZero)) {
        return Ok(());
    }
    let mut bonus_dice = Some(0u32);
    let mut added = false;
    for modifier in &roll.modifiers {
        let dice = match modifier {
            Modifier::Add(bonus) => u32::try_from(*bonus).ok(),
            Modifier::AddDice(dice) if dice.sides == 6 && dice.modifiers.is_empty() => {
                Some(dice.count)
            }
            other if is_number(other) || is_dice_operand(other) => None,
            _ => continue,
        };
        added = true;
        bonus_dice = bonus_dice.zip(dice).and_then(|(sum, n)| sum.checked_add(n));
    }
    if !added {
        return Ok(());
    }
    Err(match bonus_dice {
        Some(pool @ 1..=10) => anyhow!(
            "Write `fitd{pool}` for a pool of {pool}: `fitd0` reads the lower of two dice, so \
             nothing can be added to it"
        ),
        _ => anyhow!(
            "`fitd0` reads the lower of two dice, so nothing can be added to it; write your pool \
             after `fitd`, like `fitd1`"
        ),
    })
}

/// Math the roller would drop on a dice-counting system (see
/// Modifier::counts_dice_without_math) is refused, not silently ignored:
/// `wng dn2 4d6 + 2`, `alien4 + 2`, `fitd3 + 1`. Adding dice is allowed, since
/// the added dice join the pool those systems count; refusing them (as a 2.0.0
/// draft briefly did) blocked the rules' own "+1d6".
fn validate_no_math_on_dice_count(roll: &DiceRoll) -> Result<()> {
    let Some(counts) = roll
        .modifiers
        .iter()
        .find_map(Modifier::counts_dice_without_math)
    else {
        return Ok(());
    };
    let dropped = roll
        .modifiers
        .iter()
        .find(|m| modifier_kind(m) == ModifierKind::Math && !matches!(m, Modifier::AddDice(_)));
    match dropped {
        None => Ok(()),
        Some(Modifier::Add(bonus)) if (1..=MAX_DICE as i32).contains(bonus) => Err(anyhow!(
            "{counts}, so `+ {bonus}` doesn't apply; add dice instead (`+ {bonus}d6`)"
        )),
        Some(_) => Err(anyhow!(
            "{counts}, so math doesn't apply; add dice (`+ 1d6`) or roll fewer instead"
        )),
    }
}

/// The part of a `wng` token after the wrath count: `""`, `t`, `dn3`, `dn3t`,
/// or a bare difficulty (`3`, `3t`). Returns the difficulty and total mode.
fn parse_wrath_glory_mode(rest: &str) -> Option<(Option<u32>, bool)> {
    let (rest, use_total) = match rest.strip_suffix('t') {
        Some(without_t) => (without_t, true),
        None => (rest, false),
    };
    let (rest, has_dn) = match rest.strip_prefix("dn") {
        Some(number) => (number, true),
        None => (rest, false),
    };
    if rest.is_empty() {
        // `dn` needs a number after it
        return (!has_dn).then_some((None, use_total));
    }
    rest.parse().ok().map(|dn| (Some(dn), use_total))
}

/// The Wrath & Glory mode named by the first word of a `wng` roll's comment:
/// `wng 4d6 !soak`, `wng 4d6 ! SOAK hits`.
fn wrath_glory_mode(roll: &str, comment: Option<&str>) -> Option<&'static str> {
    if !roll.starts_with("wng ") {
        return None;
    }
    let keyword = comment?.split_whitespace().next()?.to_lowercase();
    ["soak", "exempt", "dmg"]
        .into_iter()
        .find(|mode| *mode == keyword)
}

/// Modifiers a roll may carry only once, each with the error for a second one.
///
/// - Marvel Multiverse: the roller reads one modifier, so a second raw token
///   was ignored: `3d6 mme2 mmt1` dropped the trouble. Only raw `mm`/`mme`/`mmt`
///   tokens can repeat; the documented `mm 2e 1t` already combines into one.
/// - Godbound, Fudge and plot dice: the roller converts the whole pool once
///   per token, so stacking them to the input limit on a 32,000-die pool cost
///   0.1-0.6s of CPU for one roll (`gb` also wrote a ~90 MB note listing every
///   die per token), and a second Fudge or plot conversion re-adjusted the total.
static SINGLE_USE_MODIFIERS: &[(IsModifierKind, &str)] = &[
    (
        |m| matches!(m, Modifier::MarvelMultiverse(..)),
        "Use one Marvel Multiverse modifier, like `mm 2e 1t`",
    ),
    (
        |m| matches!(m, Modifier::Godbound(_)),
        "Use one Godbound modifier, `gb` or `gbs`",
    ),
    (
        |m| matches!(m, Modifier::Fudge),
        "Use one Fudge modifier, like `4df`",
    ),
    (
        |m| matches!(m, Modifier::PlotDie),
        "Use one plot die modifier, like `3dp`",
    ),
    // Only the first `c` moves after the counts it cancels
    (
        |m| matches!(m, Modifier::Cancel),
        "Use one cancel (`c`), after the counts: `4d10 t8 f1 c`",
    ),
    // The roller reads one set of combat dice: `cd4 cd4` rolled four
    (
        |m| matches!(m, Modifier::ConanCombat(_)),
        "Use one set of combat dice, like `cd4` or `conan3cd5`",
    ),
];

type IsModifierKind = fn(&Modifier) -> bool;

/// The token a user writes for a game-system modifier, or `None` for one that
/// may repeat (targets, failures, botches) or isn't a game system. Two variants
/// of one system share a token (`fitd`, `fitd0`).
fn system_token(modifier: &Modifier) -> Option<&'static str> {
    Some(match modifier {
        Modifier::WrathGlory(..) => "wng",
        Modifier::Godbound(_) => "gb",
        Modifier::HeroSystem(_) => "hs",
        Modifier::Fudge => "df",
        Modifier::DarkHeresy => "dh",
        Modifier::SavageWorlds(_) => "sw",
        Modifier::D6System(..) => "d6s",
        Modifier::Shadowrun(_) => "sr",
        Modifier::MarvelMultiverse(..) => "mm",
        Modifier::CyberpunkRed => "cpr",
        Modifier::CyberpunkRedDamage => "cpd",
        Modifier::Wfrp(_) => "wfrp",
        Modifier::BrokenEmpires(..) => "tbe",
        Modifier::BrokenEmpiresFavor(_) => "favor",
        Modifier::Witcher => "wit",
        Modifier::CypherSystem(_) => "cs",
        Modifier::BraveNewWorld(_) => "bnw",
        Modifier::ConanSkill(_) => "conan",
        Modifier::ConanCombat(_) => "cd",
        Modifier::TwoD20Test { .. } => "tn",
        Modifier::Silhouette(_) => "sil",
        Modifier::VampireMasquerade5(..) => "vtm",
        Modifier::LaserFeelings(..) => "lf",
        Modifier::Alien => "alien",
        Modifier::AlienStress { .. } => "aliens",
        Modifier::ForgedDark | Modifier::ForgedDarkZero => "fitd",
        Modifier::Daggerheart => "dheart",
        Modifier::WildWords(_) => "ww",
        Modifier::Mothership(..) => "ms",
        Modifier::MutantsMasterminds => "mnm",
        Modifier::PlotDie => "dp",
        Modifier::Essence20(..) => "ess",
        Modifier::DarkestHouse(_) => "tdh",
        _ => return None,
    })
}

fn validate_single_use_modifiers(roll: &DiceRoll) -> Result<()> {
    for (is_kind, error) in SINGLE_USE_MODIFIERS {
        if roll.modifiers.iter().filter(|m| is_kind(m)).count() > 1 {
            return Err(anyhow!(*error));
        }
    }
    // Every game system reads its own modifier once, so a second was ignored:
    // `ms45 ms30` rolled against 45, and `sil3 sil3` and `conan3 tn12 tn14` read
    // only the first. Targets, failures and botches add up, so they may repeat.
    let mut systems = Vec::new();
    for token in roll.modifiers.iter().filter_map(system_token) {
        if systems.contains(&token) {
            return Err(anyhow!("Write `{token}` once per roll"));
        }
        systems.push(token);
    }
    // One game system per roll: each reads the roll its own way, so one was
    // dropped or garbled (`1d6 sil3 bnw` rolled Brave New World and ignored
    // `sil3`; raw `4d6 alien aliens1` counted a six twice, where `alien4s2`
    // puts the stress dice on their own). Words of one
    // system go together: Conan's skill dice, combat dice and `tn`, and The
    // Broken Empires' test and Favor.
    let family = |token: &'static str| match token {
        "conan" | "cd" | "tn" => "conan",
        "favor" => "tbe",
        other => other,
    };
    if let Some(&first) = systems.first()
        && let Some(other) = systems
            .iter()
            .find(|&&token| family(token) != family(first))
    {
        return Err(anyhow!(
            "`{first}` and `{other}` can't go in one roll; roll them separately, with `;` between"
        ));
    }
    // A dice operand is rolled with its own modifiers: `1d8 gb + 500d1 gb gb`
    for modifier in &roll.modifiers {
        if let Modifier::AddDice(operand)
        | Modifier::SubtractDice(operand)
        | Modifier::MultiplyDice(operand)
        | Modifier::DivideDice(operand) = modifier
        {
            validate_single_use_modifiers(operand)?;
        }
    }
    Ok(())
}

/// On success counting (`t#`, `f#`, `b#`), a dice operand's dice join the pool
/// and are counted like the rest. That is what `+` means (`4d10 t7 + 1d10`, and
/// the D6 Legends wild die), but the roller had no other meaning to give `-`,
/// `*` or `/`: `2d1 t1 - 1d1` counted 3 successes. No game system expands to
/// that, so it is rejected rather than counted.
fn validate_dice_math_on_success_pool(roll: &DiceRoll) -> Result<()> {
    // Conan takes no added d20s at all; its own rule says how to add them
    if has_modifier(roll, |m| matches!(m, Modifier::ConanSkill(_))) {
        return Ok(());
    }
    let counts_successes = roll.modifiers.iter().any(Modifier::is_target);
    let has_non_additive_dice = roll.modifiers.iter().any(|m| {
        matches!(
            m,
            Modifier::SubtractDice(_) | Modifier::MultiplyDice(_) | Modifier::DivideDice(_)
        )
    });
    if counts_successes && has_non_additive_dice {
        return Err(anyhow!(
            "A counting roll can only add dice (`+ 1d{}` adds a die to the pool); after `-`, `*` or `/`, \
             use a number",
            roll.sides
        ));
    }
    Ok(())
}

/// `N/dice` divides N by the dice total, so it only means something on a plain
/// roll whose result is that total. On success counting or a game system there
/// is no such total: the roller used to turn `N/` into `+N` there, and since
/// 1.8.1 ignored it, so it is rejected instead.
fn validate_number_divided_by_roll(roll: &DiceRoll) -> Result<()> {
    let Some(position) = roll
        .modifiers
        .iter()
        .position(|m| matches!(m, Modifier::NumberDividedByRoll(_)))
    else {
        return Ok(());
    };
    if position == 0 && roll.modifiers[1..].iter().all(is_plain_dice_modifier) {
        return Ok(());
    }
    Err(number_divided_by_roll_error())
}

fn number_divided_by_roll_error() -> anyhow::Error {
    anyhow!(
        "A number divided by dice (`100/2d6`) only works on plain dice, not with success counting \
         or a game system"
    )
}

/// How a modifier affects a roll's result, for the leading-number and `N/dice`
/// rules and for the roller's "does this roll have math" check. Exhaustive on
/// purpose: a new modifier must be classified here, not fall through. The
/// roller once kept its own list of math modifiers; it missed `*`/`/` dice.
#[derive(Clone, Copy, PartialEq)]
pub(crate) enum ModifierKind {
    /// Arithmetic with a number or a dice operand (`+2`, `*3`, `+1d6`)
    Math,
    /// Changes which dice count but leaves the result a dice total (`k3`, `e`)
    PlainDice,
    /// Success counting or a game system: the result is not the dice total
    System,
}

pub(crate) fn modifier_kind(modifier: &Modifier) -> ModifierKind {
    match modifier {
        Modifier::Add(_)
        | Modifier::Subtract(_)
        | Modifier::Multiply(_)
        | Modifier::Divide(_)
        | Modifier::AddDice(_)
        | Modifier::SubtractDice(_)
        | Modifier::MultiplyDice(_)
        | Modifier::DivideDice(_) => ModifierKind::Math,
        Modifier::Explode(_)
        | Modifier::ExplodeIndefinite(_)
        | Modifier::Implode(_)
        | Modifier::Drop(_)
        | Modifier::Advantage(_)
        | Modifier::Disadvantage(_)
        | Modifier::KeepHigh(_)
        | Modifier::KeepLow(_)
        | Modifier::KeepMiddle(_)
        | Modifier::Reroll(_)
        | Modifier::RerollIndefinite(_)
        | Modifier::RerollGreater(_)
        | Modifier::RerollGreaterIndefinite(_)
        | Modifier::RerollExact(_)
        | Modifier::RerollExactIndefinite(_) => ModifierKind::PlainDice,
        Modifier::NumberDividedByRoll(_)
        | Modifier::Target(_)
        | Modifier::TargetLower(_)
        | Modifier::TargetWithDoubleSuccess(..)
        | Modifier::TargetLowerWithDoubleSuccess(..)
        | Modifier::Failure(_)
        | Modifier::Botch(_)
        | Modifier::Cancel
        | Modifier::WrathGlory(..)
        | Modifier::Godbound(_)
        | Modifier::HeroSystem(_)
        | Modifier::Fudge
        | Modifier::DarkHeresy
        | Modifier::SavageWorlds(_)
        | Modifier::D6System(..)
        | Modifier::Shadowrun(_)
        | Modifier::MarvelMultiverse(..)
        | Modifier::CyberpunkRed
        | Modifier::CyberpunkRedDamage
        | Modifier::Wfrp(_)
        | Modifier::BrokenEmpires(..)
        | Modifier::BrokenEmpiresFavor(_)
        | Modifier::Witcher
        | Modifier::CypherSystem(_)
        | Modifier::BraveNewWorld(_)
        | Modifier::ConanSkill(_)
        | Modifier::ConanCombat(_)
        | Modifier::TwoD20Test { .. }
        | Modifier::Silhouette(_)
        | Modifier::VampireMasquerade5(..)
        | Modifier::LaserFeelings(..)
        | Modifier::Alien
        | Modifier::AlienStress { .. }
        | Modifier::ForgedDark
        | Modifier::ForgedDarkZero
        | Modifier::Daggerheart
        | Modifier::WildWords(_)
        | Modifier::Mothership(..)
        | Modifier::MutantsMasterminds
        | Modifier::PlotDie
        | Modifier::Essence20(..)
        | Modifier::DarkestHouse(_) => ModifierKind::System,
    }
}

/// Modifiers that leave a roll's result as its dice total.
fn is_plain_dice_modifier(modifier: &Modifier) -> bool {
    modifier_kind(modifier) != ModifierKind::System
}

/// Which part of the input a character belongs to.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextPart {
    Dice,
    /// `(Big Hit)`, parentheses included except the closing one
    Label,
    /// `! Fire`, from the `!` up to the next `;`
    Comment,
}

/// Each character of `input` with the part it belongs to. The parser and the
/// request echo both read the input through this, so they agree on where a
/// comment ends: the echo once cut at the first `!` through to the end, and
/// `1d20 ! hit; 2d6 x3` reported an error in `2d6 x3` while echoing `1d20`.
pub(crate) fn text_parts(input: &str) -> impl Iterator<Item = (char, TextPart)> + '_ {
    let mut in_label = false;
    let mut in_comment = false;
    input.chars().map(move |ch| {
        match ch {
            '(' if !in_comment => in_label = true,
            ')' if in_label => in_label = false,
            '!' if !in_label => in_comment = true,
            ';' if in_comment => in_comment = false,
            _ => {}
        }
        let part = if in_comment {
            TextPart::Comment
        } else if in_label {
            TextPart::Label
        } else {
            TextPart::Dice
        };
        (ch, part)
    })
}

/// `input` with its dice text lowercased, so `1D20`, `4d6 K3` and a phone's
/// `P 1d20` read as typed in lowercase, and with spaced alias numbers glued
/// (`ms 45` is `ms45`, see `glue_spaced_alias_numbers`). Labels (`(Big Hit)`)
/// and comments (`! Fire`, up to the next `;`) are left as typed. ASCII only: no
/// other letter means anything in dice syntax, and full Unicode lowercasing can
/// change the length of the text.
fn normalize_dice_text(input: &str) -> String {
    let mut normalized = String::with_capacity(input.len());
    let mut dice_text = String::new();
    for (ch, part) in text_parts(input) {
        if part == TextPart::Dice {
            dice_text.push(ch.to_ascii_lowercase());
            continue;
        }
        normalized.push_str(&super::aliases::glue_spaced_alias_numbers(&dice_text));
        dice_text.clear();
        normalized.push(ch);
    }
    normalized.push_str(&super::aliases::glue_spaced_alias_numbers(&dice_text));
    normalized
}

fn parse_rolls(input: &str) -> Result<Vec<DiceRoll>> {
    let input = input.trim();

    // Input length validation for DoS protection. Characters, as the error
    // says: counted in bytes, a label in another script or with emoji hit the
    // limit at a third of it. A character is at most 4 bytes, so this bounds
    // the work as well.
    let length = input.chars().count();
    if length > MAX_INPUT_LENGTH {
        return Err(anyhow!(
            "Input too long: {length} characters, and the most is {MAX_INPUT_LENGTH}"
        ));
    }

    let as_typed = input;
    let normalized = normalize_dice_text(input);
    let input = normalized.as_str();

    // Check for aliases that expand to roll sets
    if let Some(expanded) = super::aliases::expand_alias(input) {
        if expanded.contains(' ') && !expanded.contains(';') {
            // Check if this is a roll set pattern
            if let Some(captures) = SET_REGEX.captures(&expanded) {
                // Validate that this is actually a roll set before proceeding
                if is_valid_roll_set_expression(&captures[2]) {
                    return create_roll_set(&captures);
                }
            }
        }
        // If alias doesn't expand to roll set, parse normally
        return Ok(vec![parse_alias_expansion(input, &expanded)?]);
    }

    // Check for multi-roll (semicolon separated). Each part is lowercased as
    // it is parsed; passing the text as typed keeps each part's request echo
    // (`SW8; 1D20`) the way the user wrote it, as a single roll's is.
    if input.contains(';') {
        return parse_semicolon_separated_rolls(as_typed);
    }

    // PRIORITY 1: Check for roll sets FIRST, but validate expression first
    if let Some(results) = try_parse_roll_set(input, None)? {
        return Ok(results);
    }

    // Parse flags, labels, and comments
    let mut temp_dice = create_default_dice_roll();
    let after_flags = parse_flags(&mut temp_dice, input);
    let after_label = parse_label(&mut temp_dice, after_flags);
    // Flags after the label too (`(Attack) p 1d20`), as a roll set allows
    // (`(Stats) 6 p 4d6 k3`); the single roll said "Invalid dice expression: p"
    let after_label = parse_flags(&mut temp_dice, after_label);
    let after_comment = parse_comment(&mut temp_dice, after_label);
    let remaining_input = after_comment.trim();

    // PRIORITY 2: Check for roll sets AGAIN after processing flags, with same validation
    if let Some(results) = try_parse_roll_set(remaining_input, Some(&temp_dice))? {
        return Ok(results);
    }

    // An alias that expands to a roll set (`dndstats` -> `6 4d6 k3`) keeps that
    // shape behind a flag, label or comment. Only the bare alias was checked,
    // so `p dndstats` read the expansion as `6 + 4d6 k3`: one roll, not six.
    if let Some(expanded) = super::aliases::expand_alias(remaining_input)
        && let Some(results) = try_parse_roll_set(&expanded, Some(&temp_dice))?
    {
        return Ok(results);
    }

    // PRIORITY 3: Handle advantage/disadvantage with simple modifiers
    // But ONLY if we're not dealing with a roll set (no space + number at start)
    // Check for advantage/disadvantage with SIMPLE numeric modifiers ONLY
    // This handles cases like "+d20+5" or "-d20-3" but NOT "+d20 + d10"
    // Use remaining_input (post-comment-stripping) so that "+d20+5 ! comment" works correctly.
    if let Some(captures) = ADV_WITH_SIMPLE_MOD_REGEX.captures(remaining_input) {
        let advantage_sign = &captures[1];
        let sides = &captures[2];
        let operator = &captures[3];
        let number = &captures[4];

        let adv_alias = format!("{advantage_sign}d{sides}");
        if let Some(expanded_adv) = super::aliases::expand_alias(&adv_alias) {
            let full_expression = format!("{expanded_adv} {operator} {number}");
            let mut result_dice = parse_single_dice_expression(&full_expression)?;
            transfer_dice_metadata(&temp_dice, &mut result_dice);
            return Ok(vec![result_dice]);
        }
    }

    // PRIORITY 4: Parse as single expression
    let mut result_dice = parse_single_dice_expression(input)?;
    transfer_dice_metadata(&temp_dice, &mut result_dice);
    Ok(vec![result_dice])
}

/// The alias at the front of `expr` when math follows it (`ex5 + 2`, `sil3*2`):
/// the text before the first operator, if that text is an alias. A leading
/// sign belongs to an Edge or advantage alias (`+ess1d8+1d4`): skipping only
/// the first operator, `3 +ess1d8+1d4` was no roll set and rolled one Essence20
/// test + 3 without its Edge. A lone leading operator (`+ 6`) is arithmetic.
fn alias_before_math(expr: &str) -> Option<&str> {
    let sign = usize::from(expr.starts_with(['+', '-']));
    let op = expr[sign..]
        .find(['+', '-', '*', '/'])
        .map(|op| op + sign)
        .filter(|&op| op > 0)?;
    let alias = expr[..op].trim();
    super::aliases::expand_alias(alias).map(|_| alias)
}

/// Whether `expr`, the part after a roll set's count (`6 4d6 k3`), looks like a
/// dice expression or alias rather than arithmetic such as `6 + 6`.
fn is_valid_roll_set_expression(expr: &str) -> bool {
    let expr = expr.trim();

    // Empty expressions are not valid
    if expr.is_empty() {
        return false;
    }

    // Reject expressions that start with "/ " immediately
    if expr.starts_with("/ ") {
        return false;
    }

    // Check if it's a known alias FIRST (before rejecting operators)
    // This catches +d20, -d20, +d%, -d%, sw8, 4cod, etc.
    // This fixes "3 sw8 + 5" because "sw8 + 5" has no direct alias
    // but "sw8" does, so we need better checking
    if super::aliases::expand_alias(expr).is_some() {
        return true;
    }

    if is_d6_legends_token(expr) {
        return true;
    }

    // Check if the expression starts with a game system alias
    // This handles cases like "sw8 + 5" where the full expression isn't an alias
    // but it starts with one
    let game_system_prefixes = ["sw", "cod", "wod", "sr", "gb", "cpr", "wit", "df", "hs"];
    for prefix in &game_system_prefixes {
        if let Some(after_prefix) = expr.strip_prefix(prefix) {
            // Check if it's followed by valid game system patterns
            if after_prefix
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_digit())
            {
                return true; // "sw8", "4cod", etc.
            }
            if *prefix == "gb" && (after_prefix.is_empty() || after_prefix.starts_with(' ')) {
                return true; // "gb" or "gb "
            }
        }
    }

    // An alias followed by math (`ex5 + 2`, `age +3`, `sil3*2`). The whole text is
    // no alias, and the checks below want a `d` in it, so `3 ex5 + 2` said "Invalid
    // dice expression: 3" while `ex5 + 2` rolls. A leading operator (`+ 6`) is
    // arithmetic, not an alias: it is left to the checks below. A Conan skill test
    // drops math (`3 conan2tn12f3 + 5` rolled without the 5), so it is refused.
    if let Some(alias) = alias_before_math(expr)
        && !super::aliases::is_conan_skill_test(alias)
    {
        return true;
    }

    // An alias followed by its own modifiers (`conan tn12`, `ex10 irx6 + 1`,
    // `3lf3f k2`) rolls alone, but has no `d` for the checks below, so `3 conan
    // tn12` said "Invalid dice expression: 3". A Conan roll ignores math written
    // after it (a known gap), so a set of one with math is refused, as the packed
    // form is above.
    let dice_text = expr.split('!').next().unwrap_or(expr);
    if let Some((alias, _)) = dice_text.split_once(char::is_whitespace)
        && super::aliases::expand_alias(alias).is_some()
        && !(alias.starts_with("conan") && dice_text.contains(['+', '-', '*', '/']))
    {
        return true;
    }

    // THEN reject expressions that start with operators (but not advantage/disadvantage)
    if expr.starts_with(['*', '/', '=', '<', '>', '!', '&', '|', '^', '%']) {
        return false;
    }

    // Special handling for + and - : only reject if they're not followed by 'd'
    if expr.starts_with(['+', '-']) {
        let after_sign = &expr[1..];
        if !after_sign.starts_with('d') {
            return false;
        }
    }

    // Check for number/dice division patterns (like "20/d6", "100/2d4")
    if NUMBER_DIV_DICE_REGEX.is_match(expr) {
        return true;
    }

    // Check for standard dice expressions (like "2d6", "d20", "4d6+3")
    if STANDARD_DICE_REGEX.is_match(expr) {
        return true;
    }

    // Check for advantage/disadvantage patterns explicitly
    if ADVANTAGE_REGEX.is_match(expr) {
        return true;
    }

    // Check for dice expressions with modifiers
    // This fixes "3 (Stat Roll) 4d6 k3" and "6 (Stat) 4d6 k3 ! Character generation"
    // After label/comment parsing, these become "4d6 k3"
    if DICE_WITH_MODIFIERS_PATTERNS
        .iter()
        .any(|regex| regex.is_match(expr))
    {
        return true;
    }

    // Must contain 'd' to be a dice expression (for remaining cases)
    if !expr.contains('d') {
        return false;
    }

    // If we get here and it contains 'd', it's probably valid
    true
}

// Helper function to create roll sets, eliminating duplication
fn create_roll_set(captures: &regex::Captures) -> Result<Vec<DiceRoll>> {
    create_roll_set_with_metadata(captures, None)
}

// Helper function to parse semicolon-separated rolls
fn parse_semicolon_separated_rolls(input: &str) -> Result<Vec<DiceRoll>> {
    let parts: Vec<&str> = input.split(';').collect();
    if parts.len() > 4 {
        return Err(anyhow!("Use at most 4 rolls, separated by `;`"));
    }

    let mut results = Vec::with_capacity(parts.len());
    for part in parts {
        let part = part.trim();
        let mut sub_results = parse_and_validate(part)?;
        for dice in &mut sub_results {
            dice.original_expression = Some(part.to_string());
        }
        results.extend(sub_results);
    }
    Ok(results)
}

fn parse_single_dice_expression(input: &str) -> Result<DiceRoll> {
    let mut dice = create_default_dice_roll();

    // Normalize and handle the input
    let normalized_input = normalize_whitespace(input.trim());
    let mut remaining = normalized_input.as_str();

    // Parse flags, labels, and comments
    remaining = parse_flags(&mut dice, remaining);
    remaining = parse_label(&mut dice, remaining);
    remaining = parse_flags(&mut dice, remaining);
    // A second label: `(Grog) (Two-Handed) 1d20` was told to close the label,
    // and both are closed. Checked before math or a `!` in it splits the text.
    // `(Grog) (Attack 1d20 ! ouch :)` closes only in its comment
    if let Some(label) = LABEL_REGEX.find(remaining)
        && (label.end() < remaining.len() || !label.as_str().contains('!'))
    {
        return Err(anyhow!("Use one label, like `(Attack) 1d20`"));
    }
    remaining = parse_comment(&mut dice, remaining);
    let folded = fold_negative_operands(remaining.trim());
    let expanded = expand_leading_advantage(&folded);
    let remaining = expanded.as_ref();

    // Handle D6 System alias expansion BEFORE general alias expansion
    // This prevents the "d6s5" -> "5d6 + 1d6ie" from being mis-parsed
    if remaining.starts_with("d6s")
        && let Some(expanded) = super::aliases::expand_alias(remaining)
    {
        // D6 System expansion: "d6s5" -> "1d1 d6s5"
        // This creates a dummy roll that triggers the D6System modifier
        let mut expanded_dice = parse_single_dice_expression(&expanded)?;
        transfer_dice_metadata(&dice, &mut expanded_dice);
        return Ok(expanded_dice);
    }

    // A Wrath & Glory mode goes back on the roll the refusal reads, so its
    // advice keeps it: without `!soak`, `wng 4d6` rolls another roll
    let refused = match wrath_glory_mode(remaining, dice.comment.as_deref()) {
        Some(mode) => format!("{remaining} !{mode}"),
        None => remaining.to_string(),
    };
    if let Some(refusal) = super::aliases::alias_refusal(&refused) {
        return Err(anyhow!(refusal));
    }

    // Wrath & Glory's `!soak`, `!exempt` and `!dmg` are modes written as a
    // comment, as the Ruby bot read them. parse_comment has already taken the
    // comment, which left them unreachable, so the keyword goes back to the
    // alias. The text stays on the roll as its comment.
    if let Some(mode) = wrath_glory_mode(remaining, dice.comment.as_deref())
        && let Some(expanded) = super::aliases::expand_alias(&format!("{remaining} !{mode}"))
    {
        let mut expanded_dice = parse_single_dice_expression(&expanded)?;
        transfer_dice_metadata(&dice, &mut expanded_dice);
        return Ok(expanded_dice);
    }

    // Check for simple advantage/disadvantage patterns (without additional modifiers)
    // Only do alias expansion, don't try to be clever about advantage detection here
    if let Some(expanded) = super::aliases::expand_alias(remaining) {
        let mut expanded_dice = parse_alias_expansion(remaining, &expanded)?;
        // Transfer flags and metadata
        transfer_dice_metadata(&dice, &mut expanded_dice);
        return Ok(expanded_dice);
    }

    // Parse the expression into parts
    let parts = parse_expression_to_parts(remaining)?;

    if parts.is_empty() {
        return Err(anyhow!("Type some dice, like `2d6`"));
    }

    // Check for advantage/disadvantage as the first part of a larger expression
    // ONLY do this if we have multiple parts (indicating it's a complex expression)
    if parts.len() > 2
        && (parts[0] == "+d20" || parts[0] == "-d20" || parts[0] == "+d%" || parts[0] == "-d%")
    {
        // This is an advantage/disadvantage pattern with additional modifiers
        // Expand the first part and then handle the rest
        if let Some(expanded_first) = super::aliases::expand_alias(&parts[0]) {
            // Parse the expanded advantage/disadvantage
            let mut adv_dice = parse_single_dice_expression(&expanded_first)?;

            // Apply remaining modifiers
            parse_all_modifiers(&mut adv_dice, &parts[1..])?;

            // Transfer metadata
            transfer_dice_metadata(&dice, &mut adv_dice);
            return Ok(adv_dice);
        }
    }

    // Check if this is an expression that starts with a number (like "4 + 4d10" or "5 - 2d1")
    if parts.len() > 2 && parts[0].parse::<i32>().is_ok() && !parts[0].contains('d') {
        // Find the first dice expression in the parts. A keyword that takes
        // the dice after it (`dh 4d10`) isn't the dice even though it holds a
        // `d`: skipping it leaves it in front of the dice, refused below the
        // same way `5 + gb 3d8` is, instead of rolling `dh` as an extra 1d10.
        let mut dice_index = None;
        for (i, part) in parts.iter().enumerate() {
            let keyword_before_dice = !is_dice_expression(part)
                && parts
                    .get(i + 1)
                    .is_some_and(|next| is_dice_expression(next));
            if keyword_before_dice {
                continue;
            }
            if part.contains('d') || is_dice_expression(part) {
                dice_index = Some(i);
                break;
            }
        }

        // An alias with no `d` in its word (`6yz`, `save +3`, `a5e +5 ex1`) is
        // not found as the dice above, or the dice found are added dice after
        // it (`2 + a5e +5 ex1 + 1d4`), and the roll was refused as "Invalid
        // dice expression: 2". A keyword that takes the dice after it (`5 + gb
        // 1d10`) keeps its own message.
        if let Some(alias) = alias_after_numbers(remaining, &parts)
            && dice_index.is_none_or(|dice_idx| {
                alias.signed
                    || alias.at < dice_idx
                        && !parts
                            .get(alias.at + 1)
                            .is_some_and(|next| is_dice_expression(next))
            })
        {
            return Err(leading_math_refusal(&alias));
        }

        if let Some(dice_idx) = dice_index {
            if let Some(advice) = split_dice_after_numbers(&parts, dice_idx) {
                return Err(anyhow!(advice));
            }

            // A roll-set alias (`dndstats`) after numbers took its set count
            // as math: `9 + dndstats` rolled 4d6 k3 + 15
            if let Some(expanded) = super::aliases::expand_alias(&parts[dice_idx])
                && let Some(inner) = SET_REGEX.captures(&expanded)
                && is_valid_roll_set_expression(&inner[2])
            {
                return Err(anyhow!(
                    "`{}` already rolls {} sets; roll it on its own",
                    parts[dice_idx],
                    &inner[1]
                ));
            }

            // An advantage token still here has a modifier after it: math alone
            // was written out first (expand_leading_advantage). Refused as bare
            // `+d20 kl1` is; it rolled with the modifier ignored. Percentile
            // advantage is refused in every spelling, since its expansion
            // multiplies the tens die and would multiply the number too.
            if let Some(sign) = parts[dice_idx].get(..1).filter(|s| *s == "+" || *s == "-") {
                let modifiers: Vec<&str> = parts[dice_idx + 1..]
                    .iter()
                    .map(String::as_str)
                    .take_while(|part| !matches!(*part, "+" | "-" | "*" | "/"))
                    .collect();
                // A signed word that is no advantage roll (`5 - -dh`), or one
                // with nothing after it to refuse, is a stray sign
                if parts[dice_idx].ends_with('%')
                    || modifiers.is_empty()
                    || super::aliases::expand_alias(&parts[dice_idx]).is_none()
                {
                    let mut before_dice = parts[..dice_idx].to_vec();
                    before_dice.push(sign.to_string());
                    return Err(unexpected_before_dice(&before_dice));
                }
                return Err(advantage_before_modifiers(
                    &parts[dice_idx],
                    &modifiers.join(" "),
                ));
            }

            // Parse the dice part
            parse_base_dice(&mut dice, &parts[dice_idx])?;

            // Numbers in front of the dice fold left to right, the same order
            // as math after the dice: `10 + 2 + 2d6` is 12 + 2d6.
            let initial_number = fold_leading_numbers(&parts[..dice_idx])?;

            // Check if there's an operator before the dice
            let operator = if dice_idx > 1 {
                parts[dice_idx - 1].as_str()
            } else {
                "+"
            };
            // An alias that multiplies inside its own roll (`dd66` is `1d6 * 10 +
            // 1d6`) would take the number into that math, left to right: `5 + dd66`
            // rolled (5 + 5) * 10 + 6, `100 / dd66` 206. Refused, as the other
            // aliases that expand to math (`5 + age`, `5 + ol5`) are; `/` with the
            // error glued `100/dd66` already gave.
            if super::aliases::expand_alias(&parts[dice_idx]).is_some()
                && dice
                    .modifiers
                    .iter()
                    .any(|m| matches!(m, Modifier::Multiply(_) | Modifier::Divide(_)))
            {
                return Err(if operator == "/" {
                    number_divided_by_roll_error()
                } else {
                    anyhow!(
                        "Write the math after `{}`, not in front of it",
                        parts[dice_idx]
                    )
                });
            }
            let leading = match operator {
                "+" => vec![Modifier::Add(initial_number)],
                "-" => vec![Modifier::Multiply(-1), Modifier::Add(initial_number)],
                "*" => vec![Modifier::Multiply(initial_number)],
                "/" => vec![Modifier::NumberDividedByRoll(initial_number)],
                _ => return Err(unexpected_before_dice(&parts[..dice_idx])),
            };

            // Parse remaining modifiers after the dice
            let alias_modifiers = dice.modifiers.len();
            if dice_idx + 1 < parts.len() {
                parse_all_modifiers(&mut dice, &parts[dice_idx + 1..])?;
            }
            refuse_target_after_counting_alias(
                &parts[dice_idx],
                &parts[dice_idx + 1..],
                &dice,
                alias_modifiers,
            )?;

            // The leading number goes after the dice's own modifiers and before
            // any math that follows them, so `4 + 4d10 t7` and `4 + 4d10t7`
            // both add 4 to the success count, as the single-token form always
            // has. It also goes after the last target: in `4 + 4d10 + 1 t7`
            // the `+ 1` is per-die math before the target, but the 4 still
            // belongs on the success count. Only targets split math this way;
            // other systems (`mnm`, Conan) apply math to the total in written
            // order, so there the 4 stays in front of it. With only `f#`/`b#`
            // the roller drops math after them once there is math before them,
            // so that shape is rejected rather than losing the number.
            // `N/dice` must stay first: the roller reads it from there.
            let position = if operator == "/" {
                0
            } else {
                let after_target = if dice.modifiers.iter().any(Modifier::sets_success_count) {
                    dice.modifiers
                        .iter()
                        .rposition(Modifier::is_target)
                        .map_or(0, |i| i + 1)
                } else if dice
                    .modifiers
                    .iter()
                    .take_while(|m| !m.is_target())
                    .any(|m| modifier_kind(m) == ModifierKind::Math)
                    && dice.modifiers.iter().any(Modifier::is_target)
                {
                    return Err(anyhow!(
                        "A number in front of the dice can't go with math before a failure or \
                         botch count unless the roll also has a target, like `t8`"
                    ));
                } else {
                    0
                };
                dice.modifiers[after_target..]
                    .iter()
                    .position(|m| modifier_kind(m) == ModifierKind::Math)
                    .map_or(dice.modifiers.len(), |i| after_target + i)
            };
            dice.modifiers.splice(position..position, leading);

            return Ok(dice);
        }
    }

    // Standard parsing: first part should be dice
    parse_base_dice(&mut dice, &parts[0])?;
    let alias_modifiers = dice.modifiers.len();

    // Parse modifiers
    parse_all_modifiers(&mut dice, &parts[1..])?;
    refuse_target_after_counting_alias(&parts[0], &parts[1..], &dice, alias_modifiers)?;

    Ok(dice)
}

/// The signed alias that starts glued `text` and has math right after it
/// (`+ess1d8` in `+ess1d8+1d4`, `-ms45` in `-ms45+10`).
fn glued_sign_alias(text: &str) -> Option<&str> {
    if text.contains(' ') || !text.starts_with(['+', '-']) || text[1..].starts_with('d') {
        return None;
    }
    let end = text[1..].find(['+', '-', '*', '/'])? + 1;
    let alias = &text[..end];
    super::aliases::expand_alias(alias)
        .is_some()
        .then_some(alias)
}

/// An alias written after leading numbers and an operator (`2 + 6yz`).
struct AliasAfterNumbers {
    /// The alias word's index in the parts
    at: usize,
    /// The alias and everything after it, as typed, with its sign (`-ms45`)
    text: String,
    /// The numbers in front and the operator between them and the alias
    numbers: String,
    operator: String,
    /// Whether a sign after the operator was read as the alias's own
    /// (`5 + +ess1d8`): the alias is then no dice the parser could read
    signed: bool,
    /// The parts in front of the alias when a second operator before it is no
    /// part of it (`5 + +sr6`): that is a stray sign, not math to move
    stray_sign: Option<Vec<String>>,
}

fn is_operator(part: &str) -> bool {
    matches!(part, "+" | "-" | "*" | "/")
}

/// The alias written after leading numbers and an operator (`2 + 6yz`), read
/// from `text` as typed, since the parts split `save +3` at its sign. A number
/// right before it is a set count (`3 conan tn12 + 2`), not math.
fn alias_after_numbers(text: &str, parts: &[String]) -> Option<AliasAfterNumbers> {
    let at = parts
        .iter()
        .position(|part| part.parse::<i32>().is_err() && !is_operator(part))?;
    let mut operator_at = at.checked_sub(1)?;
    if !is_operator(&parts[operator_at]) {
        return None;
    }
    let word = parts[at].as_str();
    let mut rest = text[text.find(word)?..].trim().to_string();
    if super::aliases::expand_alias(word).is_none()
        && super::aliases::expand_alias(&rest).is_none()
        && super::aliases::alias_refusal(&rest).is_none()
    {
        return None;
    }
    // A sign right after the operator belongs to the alias (`5 - -ms45`, `5 +
    // +a5e +5 ex1`)
    let mut signed = false;
    let mut stray_sign = None;
    if let Some(before) = operator_at.checked_sub(1)
        && is_operator(&parts[before])
    {
        let sign = &parts[operator_at];
        if [word, rest.as_str()]
            .iter()
            .any(|alias| super::aliases::expand_alias(&format!("{sign}{alias}")).is_some())
            || super::aliases::alias_refusal(&format!("{sign}{rest}")).is_some()
        {
            rest = format!("{}{rest}", parts[operator_at]);
            operator_at = before;
            signed = true;
        } else {
            stray_sign = Some(parts[..at].to_vec());
        }
    }
    Some(AliasAfterNumbers {
        at,
        text: rest,
        numbers: parts[..operator_at].join(" "),
        operator: parts[operator_at].clone(),
        signed,
        stray_sign,
    })
}

/// Why a number can't go in front of an alias. What follows it is checked
/// on its own first: its own error stands whatever the number (`10 - ms45 *
/// 2`, as glued `10-ms45*2` says). Where the alias takes no math either (`5 +
/// ww4`), its refusal of the moved number says so, rather than advice that
/// leads to a second refusal.
fn leading_math_refusal(alias: &AliasAfterNumbers) -> anyhow::Error {
    if let Some(before_alias) = &alias.stray_sign {
        return unexpected_before_dice(before_alias);
    }
    // A refusal of the alias as written comes first (`2 + hsn 6` → `6hsn`)
    if let Some(refusal) = super::aliases::alias_refusal(&alias.text) {
        return anyhow!(refusal);
    }
    if let Err(error) = parse_and_validate(&alias.text) {
        return error;
    }
    let moved = format!("{} {} {}", alias.text, alias.operator, alias.numbers);
    // Spacing the numbers out can pass the input limit, whose error would
    // blame the user for text they didn't type
    if moved.chars().count() > MAX_INPUT_LENGTH {
        return anyhow!("Write the math after `{}`, not in front of it", alias.text);
    }
    match parse_and_validate(&moved) {
        Err(error) => error,
        Ok(_) => anyhow!("Write the math after `{}`, not in front of it", alias.text),
    }
}

/// What an alias word can't be followed by.
///
/// A success-counting alias (`4cod`, `6yz`, `sr6`, `2lf4`, `alien4`) counts
/// against its own target, so a target written after it (`4cod t5`) was
/// counted too and the two counts added up. Plain dice keep adding their
/// targets: Exalted's `7d10 t7 t10` doubles its 10s that way. An alias that
/// takes a custom target in its word (`sp4t6`) is told to write it there.
///
/// A bare number is added (`1d20 5` is `1d20 + 5`), which after a counting
/// alias put it on the success count: a slipped space in `4cod 8` (8-again)
/// turned one success into 9. Darkest House's `tdh4 b` read the Boon as a
/// botch count. Both are refused, with the word written whole where that is
/// an alias.
fn refuse_target_after_counting_alias(
    word: &str,
    following: &[String],
    dice: &DiceRoll,
    alias_modifiers: usize,
) -> Result<()> {
    if super::aliases::expand_alias(word).is_none() {
        return Ok(());
    }
    let (own, added) = dice.modifiers.split_at(alias_modifiers);
    // Gluing must not run two numbers together: `sp4 6` glued is `sp46`, 46 dice
    let glued = following
        .first()
        .filter(|next| {
            !(word.ends_with(|c: char| c.is_ascii_digit())
                && next.starts_with(|c: char| c.is_ascii_digit()))
        })
        .map(|next| format!("{word}{next}"))
        .filter(|glued| super::aliases::expand_alias(glued).is_some());
    if own.iter().any(|m| matches!(m, Modifier::DarkestHouse(_)))
        && let Some(glued) = &glued
    {
        return Err(anyhow!("Write `{glued}` in one word"));
    }
    let counts = |m: &Modifier| {
        m.sets_success_count()
            || matches!(
                m,
                Modifier::LaserFeelings(..) | Modifier::Alien | Modifier::AlienStress { .. }
            )
    };
    if own.iter().any(counts)
        && let Some(next) = following.first()
        && !next.is_empty()
        && next.bytes().all(|b| b.is_ascii_digit())
    {
        // Where the alias takes no number at all (`alien5 2`), its own refusal
        // says so, rather than advice that leads to a second refusal
        let added = format!("{word} + {next}");
        parse_and_validate(&added)?;
        let whole = glued.map_or(String::new(), |glued| format!("`{glued}` in one word, or "));
        return Err(anyhow!(
            "A number after `{word}` needs `+` or `-` before it: write {whole}`{added}` to add \
             {next} to the successes"
        ));
    }
    if own.iter().any(counts) && added.iter().any(Modifier::sets_success_count) {
        let glued = following
            .first()
            .map(|target| format!("{word}{target}"))
            .filter(|glued| super::aliases::expand_alias(glued).is_some());
        return Err(match glued {
            Some(glued) => anyhow!(
                "`{word}` has its own target; write a custom one in the same word: `{glued}`"
            ),
            None => anyhow!("`{word}` already has its own target, so leave out the second one"),
        });
    }
    Ok(())
}

// Helper function to create default dice roll, eliminating duplication
fn create_default_dice_roll() -> DiceRoll {
    DiceRoll {
        count: 1,
        sides: 6,
        modifiers: Vec::new(),
        comment: None,
        label: None,
        private: false,
        simple: false,
        no_results: false,
        unsorted: false,
        original_expression: None,
    }
}

// Helper function to transfer metadata between dice rolls
/// Merge the flags, label and comment written around an expression (`source`)
/// onto the roll parsed from inside it. Flags combine rather than overwrite:
/// in `(Stats) 6 p 4d6 k3` the `p` sits inside the set, and overwriting with the
/// outer, flag-less metadata posted a private roll publicly.
fn transfer_dice_metadata(source: &DiceRoll, target: &mut DiceRoll) {
    target.private |= source.private;
    target.simple |= source.simple;
    target.no_results |= source.no_results;
    target.unsorted |= source.unsorted;
    if source.comment.is_some() {
        target.comment.clone_from(&source.comment);
    }
    if source.label.is_some() {
        target.label.clone_from(&source.label);
    }
}

/// Fold a negative number into the operator before it: `1d20 + -5` is
/// `1d20 - 5` and `1d20 - -5` is `1d20 + 5`. Players copy a negative modifier off
/// a character sheet, and the second sign was read as an operator with nothing
/// before it, so the roll errored. Runs after the comment is taken, so `! text`
/// is never touched. The `+` that closes a Warhammer pool is left alone:
/// folding `3wh4+ - 1` into `3wh4 - 1` lost the alias, and the error blamed
/// `3wh4` instead of saying a Warhammer roll takes nothing after it.
fn fold_negative_operands(expression: &str) -> std::borrow::Cow<'_, str> {
    NEGATIVE_OPERAND_REGEX.replace_all(expression, |captures: &regex::Captures| {
        let whole = &captures[0];
        let before = &expression[..captures.get(0).map_or(0, |m| m.start())];
        if &captures[1] == "+" && WARHAMMER_POOL_END_REGEX.is_match(before) {
            return whole.to_string();
        }
        let sign = if &captures[1] == "+" { "-" } else { "+" };
        format!("{sign}{}{}", &captures[2], &captures[3])
    })
}

/// An advantage roll after numbers (`5 + +d20 + 1`, `5++d20`, `10 - -d20`)
/// written out as the dice it stands for (`5 + 2d20 k1 + 1`). Spelled with
/// spaces and math after it, it rolled; without math, or glued, it was split at
/// the second sign and refused. Percentile advantage multiplies its tens die,
/// so it is left for the parser to refuse.
fn expand_leading_advantage(expression: &str) -> std::borrow::Cow<'_, str> {
    LEADING_ADVANTAGE_REGEX.replace(expression, |captures: &regex::Captures| {
        let advantage = format!("{}d{}", &captures[2], &captures[3]);
        let dice = super::aliases::expand_alias(&advantage).unwrap_or(advantage);
        format!("{} {dice}{}", captures[1].trim_end(), &captures[4])
    })
}

fn normalize_whitespace(input: &str) -> String {
    WHITESPACE_REGEX.replace_all(input.trim(), " ").to_string()
}

// Handle both spaced and combined expressions

fn parse_expression_to_parts(input: &str) -> Result<Vec<String>> {
    if input.is_empty() {
        return Ok(vec![]);
    }

    // Normalize whitespace first
    let normalized = normalize_whitespace(input);

    // Several numbers glued in front of the dice (`20/2/2d1`, `10/0+1d1`) read
    // as spaced: the glued path knew only one (`100/2d1`), so these failed as
    // "Invalid dice expression: 2/2d1".
    if let Some(captures) = GLUED_LEADING_NUMBERS_REGEX.captures(&normalized) {
        let numbers = OPERATOR_REGEX.replace_all(&captures[1], " $0 ");
        return parse_expression_to_parts(&format!("{numbers} {} {}", &captures[2], &captures[3]));
    }

    // An Edge or advantage alias glued to math (`+ess1d8+1d4`) reads as spaced,
    // as `+ess1d8 + 1d4` does: the glued path split it at its sign. Advantage
    // dice (`+d20+5`) have their own glued reading.
    if let Some(sign_alias) = glued_sign_alias(&normalized) {
        let (alias, rest) = normalized.split_at(sign_alias.len());
        let (operator, math) = rest.split_at(1);
        return parse_expression_to_parts(&format!("{alias} {operator} {math}"));
    }

    // Handle basic dice + modifiers case (like "1d6 t4f1ie6") before complex parsing
    if !normalized.contains(['+', '-', '*', '/']) && normalized.contains(' ') {
        let parts: Vec<String> = normalized
            .split_whitespace()
            .map(|s| s.to_string())
            .collect();
        if parts.len() == 2 && parts[0].contains('d') {
            return Ok(parts);
        }
    }

    // No advantage detection here: it misread roll sets. Advantage patterns are
    // handled only inside multi-operator expressions, below.

    // Special handling for expressions like "200 / 2d4" or "500 / d%" where number comes before dice
    if let Some(captures) = NUMBER_OP_DICE_REGEX.captures(&normalized) {
        let number = &captures[1];
        let operator = &captures[2];
        let dice_part = &captures[3];

        if operator == "/" {
            let dice_parts = parse_dice_and_additional_modifiers(dice_part)?;

            let mut result_parts = vec![
                dice_parts.dice_part,
                NUMBER_DIVIDED_BY_ROLL_OP.to_string(),
                number.to_string(),
            ];

            result_parts.extend(dice_parts.additional_modifiers);
            return Ok(result_parts);
        } else if dice_part.contains(|c: char| c.is_whitespace() || "+-*/".contains(c)) {
            // Tokenize the dice and anything after it the normal way, so that
            // `5 + 1d6 + 2` (or `5 + 1d6+2`) reaches the parser as separate
            // tokens, not with `1d6 + 2` as one unreadable token, which failed.
            let mut parts = vec![number.to_string(), operator.to_string()];
            parts.extend(parse_expression_to_parts(dice_part)?);
            return Ok(parts);
        } else {
            // A single dice token keeps its own modifiers ahead of the leading
            // number: `4 + 4d10t7` adds 4 to the success count, not to each
            // die. Splitting it would change that result.
            return Ok(vec![
                number.to_string(),
                operator.to_string(),
                dice_part.to_string(),
            ]);
        }
    }

    // Check if this is entirely without spaces and contains dice
    if !normalized.contains(' ') && normalized.contains('d') {
        return parse_combined_expression(&normalized);
    }

    // Check if this is a combined expression without spaces but with operators
    if !normalized.contains(' ')
        && normalized
            .chars()
            .any(|c| matches!(c, '+' | '-' | '*' | '/'))
    {
        return parse_combined_expression(&normalized);
    }

    // Handle mixed expressions (some spaces, some combined)
    let mut parts = Vec::new();
    let mut current_token = String::new();
    let mut chars = normalized.chars().peekable();

    while let Some(ch) = chars.next() {
        match ch {
            ' ' => {
                if !current_token.is_empty() {
                    process_current_token(&mut parts, &mut current_token)?;
                }
                while chars.peek() == Some(&' ') {
                    chars.next();
                }
            }
            '+' | '-' | '*' | '/' => {
                // Treat + or - as part of an advantage token (`+d20`) only where
                // an operand is expected: at the start or after an operator.
                // After an operand it is addition: `1d20 +d4 +5` glued `+d4`
                // into one token and failed.
                let operand_expected = parts
                    .last()
                    .is_none_or(|last: &String| matches!(last.as_str(), "+" | "-" | "*" | "/"));
                if current_token.is_empty()
                    && operand_expected
                    && (ch == '+' || ch == '-')
                    && chars.peek() == Some(&'d')
                {
                    // Look ahead to see if this looks like a complex expression
                    let remaining_chars: String = chars.clone().collect();
                    // After numbers, with a modifier after it (`5 + +d20 kl1`):
                    // one token, so it gets the same refusal as bare `+d20 kl1`
                    // rather than "Unexpected `+ +` between `5` and the dice"
                    // (math alone after it was written out before this).
                    let after_numbers = !parts.is_empty()
                        && parts.iter().all(|part| {
                            part.parse::<i32>().is_ok()
                                || matches!(part.as_str(), "+" | "-" | "*" | "/")
                        });
                    if remaining_chars.contains(['+', '-', '*', '/']) || after_numbers {
                        // This is likely "+d20 + something" so treat +d20 as one token
                        current_token.push(ch);
                        continue;
                    }
                    // `+d20 e20` with no math: split here, the bare sign used
                    // to fail as "Invalid dice expression: +"
                    if parts.is_empty()
                        && let Some((dice, rest)) = remaining_chars.split_once(' ')
                        && !rest.trim().is_empty()
                    {
                        return Err(advantage_before_modifiers(
                            &format!("{ch}{dice}"),
                            rest.trim(),
                        ));
                    }
                }

                // An Edge or advantage alias (`+ess1d8`, `-ms45`) is one word:
                // split at its sign, math after it said "Invalid dice
                // expression: +" though `ess1d8 + 1d4` rolled. Only math may
                // follow: a keep after its keep (`+ess1d8 kl1`) did nothing.
                if current_token.is_empty() && parts.is_empty() && (ch == '+' || ch == '-') {
                    let after: String = chars.clone().collect();
                    let word_end = after.find([' ', '+', '-', '*', '/']).unwrap_or(after.len());
                    let (word, rest) = after.split_at(word_end);
                    let alias = format!("{ch}{word}");
                    if super::aliases::expand_alias(&alias).is_some() {
                        let rest = rest.trim_start();
                        if !rest.is_empty() && !rest.starts_with(['+', '-', '*', '/']) {
                            return Err(anyhow!(
                                "`{alias}` already chooses between two rolls; only math or added \
                                 dice can follow it, not `{rest}`"
                            ));
                        }
                        current_token.push(ch);
                        continue;
                    }
                }

                if !current_token.is_empty() {
                    process_current_token(&mut parts, &mut current_token)?;
                }
                parts.push(ch.to_string());
            }
            _ => {
                current_token.push(ch);
            }
        }
    }

    if !current_token.is_empty() {
        process_final_token(&mut parts, &current_token)?;
    }

    Ok(parts)
}

// A dice token split from the modifier tokens that follow it
struct DiceAndModifiers {
    dice_part: String,
    additional_modifiers: Vec<String>,
}

// Helper function to parse dice and additional modifiers
fn parse_dice_and_additional_modifiers(input: &str) -> Result<DiceAndModifiers> {
    // Look for the dice expression first
    if let Some(captures) = DICE_WITH_REMAINDER_REGEX.captures(input) {
        let dice_part = captures[1].to_string();
        let remaining = captures[2].trim();

        let additional_modifiers = if remaining.is_empty() {
            Vec::new()
        } else {
            // Parse the remaining modifiers
            parse_additional_modifiers(remaining)?
        };

        Ok(DiceAndModifiers {
            dice_part,
            additional_modifiers,
        })
    } else {
        // Fallback: treat the whole thing as a dice part
        Ok(DiceAndModifiers {
            dice_part: input.to_string(),
            additional_modifiers: Vec::new(),
        })
    }
}

// Helper function to parse additional modifiers after dice
fn parse_additional_modifiers(input: &str) -> Result<Vec<String>> {
    let mut parts = Vec::new();
    let mut current_token = String::new();

    for ch in input.chars() {
        match ch {
            '+' | '-' | '*' | '/' => {
                if !current_token.is_empty() {
                    parts.push(current_token.trim().to_string());
                    current_token.clear();
                }
                parts.push(ch.to_string());
            }
            ' ' => {
                if !current_token.is_empty() && current_token.trim() != "" {
                    parts.push(current_token.trim().to_string());
                    current_token.clear();
                }
            }
            _ => {
                current_token.push(ch);
            }
        }
    }

    if !current_token.is_empty() {
        parts.push(current_token.trim().to_string());
    }

    Ok(parts)
}

// Helper function to process current token, reducing duplication
fn process_current_token(parts: &mut Vec<String>, current_token: &mut String) -> Result<()> {
    if current_token.contains('d') && has_attached_modifiers(current_token) {
        handle_combined_token_with_operator(parts, current_token)?;
    } else {
        parts.push(current_token.clone());
    }
    current_token.clear();
    Ok(())
}

// Helper function to handle combined tokens with trailing operators
fn handle_combined_token_with_operator(parts: &mut Vec<String>, current_token: &str) -> Result<()> {
    if current_token.ends_with(['+', '-', '*', '/']) {
        let op_pos = current_token.len() - 1;
        let main_part = &current_token[..op_pos];
        let op_part = &current_token[op_pos..];

        if main_part.contains('d') {
            let combined_parts = parse_combined_expression(main_part)?;
            parts.extend(combined_parts);
            parts.push(op_part.to_string());
        } else {
            parts.push(current_token.to_string());
        }
    } else {
        let combined_parts = parse_combined_expression(current_token)?;
        parts.extend(combined_parts);
    }
    Ok(())
}

// Helper function to process final token
fn process_final_token(parts: &mut Vec<String>, current_token: &str) -> Result<()> {
    if current_token.contains('d') && has_attached_modifiers(current_token) {
        handle_combined_token_with_operator(parts, current_token)?;
    } else {
        parts.push(current_token.to_string());
    }
    Ok(())
}

/// A D6 Legends pool (`5d6l`, `12d6l`): an alias, not dice with an `l` modifier.
fn is_d6_legends_token(token: &str) -> bool {
    token
        .strip_suffix("d6l")
        .and_then(|count| count.parse::<u32>().ok())
        .is_some_and(|count| count > 0)
}

// Check if a dice expression has modifiers attached
fn has_attached_modifiers(input: &str) -> bool {
    // Check if it's just a simple dice expression. A D6 Legends pool stays whole
    // too: split into `8d6` and `l`, it failed whenever spaced math followed
    // (`8d6l + 2`), while `8d6l+2` rolled.
    if DICE_ONLY_REGEX.is_match(input) || is_d6_legends_token(input) {
        return false;
    }

    // Check if it contains dice and additional characters that could be modifiers
    if let Some((_, modifiers_part)) = split_dice_and_modifiers(input) {
        !modifiers_part.is_empty()
    } else {
        false
    }
}

/// Fold `before_dice` (every token in front of the dice) into one number,
/// left to right: `10 + 2 +` gives 12 and `2 + 3 *` gives 5. The final token is
/// the operator joining the result to the dice, which the caller applies.
/// Anything that is not `number (op number)*` is rejected: it used to be
/// dropped silently (`100 / gb 3d8` rolled 3d8 + 100).
fn fold_leading_numbers(before_dice: &[String]) -> Result<i32> {
    let numbers = match before_dice {
        [number] => std::slice::from_ref(number),
        [numbers @ .., _operator] => numbers,
        [] => return Err(anyhow!("Expected a number before the dice")),
    };
    let parse = |token: &String| {
        token
            .parse::<i32>()
            .map_err(|_| unexpected_before_dice(before_dice))
    };

    let mut value = parse(&numbers[0])?;
    for pair in numbers[1..].chunks(2) {
        let [operator, operand] = pair else {
            return Err(unexpected_before_dice(before_dice));
        };
        let operand = parse(operand)?;
        value = match operator.as_str() {
            "+" => value.checked_add(operand),
            "-" => value.checked_sub(operand),
            "*" => value.checked_mul(operand),
            "/" if operand == 0 => return Err(anyhow!("Can't divide by 0")),
            "/" => value.checked_div(operand),
            _ => return Err(unexpected_before_dice(before_dice)),
        }
        .ok_or_else(super::roller::result_too_large)?;
    }
    Ok(value)
}

/// `+d20 e20`: advantage followed straight by a modifier. Point at the dice
/// written out in place of the `+d20` token (`2d20 k1`), so the hint also
/// fits inside a roll set (`2 +d20 e20` → `2 2d20 k1 e20`). It is offered
/// only when the written-out form really parses with what followed: `p` is a
/// flag and `2d6` is not a modifier, so `+d20 p` gets no example rather than
/// one that fails too. Percentile advantage expands to math, so it gets none.
fn advantage_before_modifiers(advantage: &str, modifiers: &str) -> anyhow::Error {
    let kind = if advantage.starts_with('-') {
        "Disadvantage"
    } else {
        "Advantage"
    };
    let written_out =
        super::aliases::expand_alias(advantage).filter(|dice| !dice.contains(['*', '+']));
    // Advantage is a keep already: offering `2d20 k1` for `+d20 k1` read as
    // `2d20 k1 k1`
    let first = modifiers.split_whitespace().next().unwrap_or_default();
    let is_keep = first.starts_with('k')
        || first
            .strip_prefix('d')
            .is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit()));
    if is_keep && let Some(dice) = &written_out {
        return anyhow!(
            "{kind} `{advantage}` already keeps one die (it is `{dice}`); write the dice out with the keep you want"
        );
    }
    let written_out =
        written_out.filter(|dice| parse_and_validate(&format!("{dice} {modifiers}")).is_ok());
    if ROLL_FLAGS.contains(&modifiers.trim()) {
        return anyhow!(
            "Flags go at the start of the roll, like `{} {advantage}`",
            modifiers.trim()
        );
    }
    match written_out {
        Some(dice) => anyhow!(
            "{kind} `{advantage}` can't take `{modifiers}`; write the dice out instead: `{dice} {modifiers}`"
        ),
        None => anyhow!("{kind} `{advantage}` can't take `{modifiers}`"),
    }
}

/// The `d6` that `text` starts with, as the second half of dice split by a
/// space (`2 d6`). `d6s4` is the D6 System word, whole as it is.
fn split_dice_sides(text: &str) -> Option<&str> {
    let sides = text.strip_prefix('d')?;
    let digits = sides
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(sides.len());
    let end = if sides.starts_with('%') { 1 } else { digits };
    (end > 0 && !text.starts_with("d6s")).then(|| &text[..=end])
}

/// `10 + 2 d6`: the dice at `dice_idx` split by a space after a number and an
/// operator. The roll was told to write its math after the dice, but numbers
/// may come first (`10 + 2 + 2d6`), and `2 d6 + 10` rolls two sets.
fn split_dice_after_numbers(parts: &[String], dice_idx: usize) -> Option<String> {
    let [numbers @ .., operator, count] = &parts[..dice_idx] else {
        return None;
    };
    let is_count = count.bytes().all(|b| b.is_ascii_digit());
    if numbers.is_empty() || !is_operator(operator) || !is_count {
        return None;
    }
    let dice = format!("{count}{}", split_dice_sides(&parts[dice_idx])?);
    let mut roll = numbers.to_vec();
    roll.extend([operator.clone(), format!("{count}{}", parts[dice_idx])]);
    roll.extend_from_slice(&parts[dice_idx + 1..]);
    Some(super::aliases::one_word_dice_advice(&dice, &roll.join(" ")))
}

fn unexpected_before_dice(before_dice: &[String]) -> anyhow::Error {
    anyhow!(
        "Write math after the dice: `{}` can't go between `{}` and the dice",
        before_dice[1..].join(" "),
        before_dice[0]
    )
}

// Parse combined expressions like "4d6e6k3+2" or "200/d%" or "100/2d1+5"
fn parse_combined_expression(input: &str) -> Result<Vec<String>> {
    // Check for number/dice pattern first (e.g., "200/2d4", "500/d%", "100/2d1+5")
    // But be more careful about capturing only the dice part, not trailing spaces/operators
    if let Some(captures) = NUMBER_SLASH_DICE_REGEX.captures(input) {
        let number = &captures[1];
        let dice_part = &captures[2];
        let trailing_part = captures[3].trim();

        // Check if the dice part actually contains dice (basic validation)
        if dice_part.contains('d') {
            // Parse the dice part and any modifiers attached to it
            let parsed = parse_dice_and_additional_modifiers(dice_part)?;

            // Create the base parts for division
            let mut parts = vec![
                parsed.dice_part,
                NUMBER_DIVIDED_BY_ROLL_OP.to_string(),
                number.to_string(), // The number to divide by dice result
            ];

            // Add any modifiers that were attached to the dice
            parts.extend(parsed.additional_modifiers);

            // Handle any trailing part (like " +5" in "100/2d1 +5")
            if !trailing_part.is_empty() {
                let trailing_modifiers = parse_additional_modifiers(trailing_part)?;
                parts.extend(trailing_modifiers);
            }

            return Ok(parts);
        }
    }

    let mut parts = Vec::new();
    let mut current_token = String::new();

    // A leading `+d`/`-d` is advantage (`+d20`), not an operator: splitting
    // the sign off made `+d20+5+1d4` an error and `3 +d20+1d4` one roll plus 3.
    let advantage_sign =
        ADVANTAGE_REGEX.is_match(input) && input[1..].contains(['+', '-', '*', '/']);

    for (i, ch) in input.chars().enumerate() {
        match ch {
            '+' | '-' if i == 0 && advantage_sign => current_token.push(ch),
            '+' | '-' | '*' | '/' => {
                // Mathematical operators - finish current token and add operator
                if !current_token.is_empty() {
                    parts.push(current_token.clone());
                    current_token.clear();
                }
                parts.push(ch.to_string());
            }
            _ => {
                // Regular character - add to current token
                current_token.push(ch);
            }
        }
    }

    // Add final token if any
    if !current_token.is_empty() {
        parts.push(current_token);
    }

    // If we didn't find any operators, try the old logic for dice with modifiers
    if parts.len() == 1 && parts[0].contains('d') {
        let input = parts[0].clone(); // Clone to avoid borrow checker issues
        parts.clear();

        // First, extract any mathematical operators at the end
        let (main_part, math_part) = split_math_operators(&input);

        // Parse the main dice + modifiers part
        if let Some((dice_part, modifiers_part)) = split_dice_and_modifiers(main_part) {
            if let Some(refusal) = d6_system_spelling(&dice_part, &modifiers_part) {
                return Err(refusal);
            }
            parts.push(dice_part);

            // Split the modifiers part into individual modifiers
            let modifier_parts = split_combined_modifiers(&modifiers_part)?;
            parts.extend(modifier_parts);
        } else {
            // Not a dice expression, treat as single part
            parts.push(main_part.to_string());
        }

        // Add any mathematical parts
        parts.extend(math_part);
    }

    Ok(parts)
}

// Split input into main part and mathematical operators
fn split_math_operators(input: &str) -> (&str, Vec<String>) {
    let mut split_pos = input.len();
    let mut math_parts = Vec::new();

    let chars: Vec<char> = input.chars().collect();
    let mut i = chars.len();

    // Work backwards to find mathematical operations
    while i > 0 {
        i -= 1;
        let ch = chars[i];

        match ch {
            '+' | '-' | '*' | '/' => {
                // Found operator, extract it and the operand that follows
                let op = ch.to_string();
                let start = i + 1;
                let mut end = start;

                // Find the complete operand (could be number or dice expression)
                while end < chars.len() {
                    let operand_char = chars[end];
                    if operand_char.is_ascii_digit() || operand_char == 'd' {
                        end += 1;
                    } else if operand_char.is_ascii_alphabetic() && end > start {
                        // Could be part of a modifier like "e6" in "1d4e4"
                        end += 1;
                    } else {
                        break;
                    }
                }

                if end > start {
                    let operand = chars[start..end].iter().collect::<String>();
                    math_parts.insert(0, operand);
                }
                math_parts.insert(0, op);
                split_pos = i;

                // Continue looking for more operators
                continue;
            }
            _ if ch.is_ascii_digit() || ch.is_ascii_alphabetic() => {
                // Part of an operand, continue
                continue;
            }
            _ => {
                // Not part of math operation, stop here
                break;
            }
        }
    }

    (&input[..split_pos], math_parts)
}

// Split dice expression from modifiers: "4d6e6k3" -> ("4d6", "e6k3")
fn split_dice_and_modifiers(input: &str) -> Option<(String, String)> {
    // Don't split D6 System expressions like "d6s5"
    // These should be treated as single modifiers, not dice + modifiers
    if input.starts_with("d6s") {
        return None; // Don't split D6 System expressions
    }

    // Match basic dice pattern
    if let Some(captures) = BASIC_DICE_SPLIT_REGEX.captures(input) {
        let dice_part = captures[1].to_string();
        let modifiers_part = captures[2].to_string();

        if modifiers_part.is_empty() {
            Some((dice_part, String::new()))
        } else {
            Some((dice_part, modifiers_part))
        }
    } else {
        None
    }
}

/// Modifier prefixes recognised by [`split_combined_modifiers`], in match order.
///
/// **Order is load-bearing.** Multi-character prefixes must be tried before the
/// single-character prefixes they shadow (`ie`/`irg`/`irx`/`ir` before `i`, `km`/`kl`
/// before `k`, `tl` before `t`, `rg`/`rx` before `r`, `esss?` before `e`, `cpd` before
/// `c`, `wwc` before `ww`), or a longer modifier is silently truncated into a
/// shorter one. Do not reorder.
static SPLIT_MODIFIER_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^(ie[0-9]*)",              // indefinite explode — ie, ie6 (BEFORE regular explode)
        r"^(adv[0-9]+)",             // advantage — adv1 (BEFORE alien)
        r"^(dis[0-9]+)",             // disadvantage — dis1 (BEFORE drop and d6s)
        r"^(irg[0-9]+)",             // indefinite reroll greater — irg5 (BEFORE rg)
        r"^(irx[0-9]+)",             // indefinite reroll exact — irx6 (BEFORE rx and i)
        r"^(ir[0-9]+)",              // indefinite reroll — ir1 (BEFORE regular reroll)
        r"^(i[0-9]*)",               // implode — i, i2 (AFTER ie/irg/irx/ir)
        r"^(tdhc?)",                 // darkest house — tdhc, tdh (BEFORE target and drop)
        r"^(km[0-9]+)",              // keep middle — km3 (BEFORE regular keep)
        r"^(kl[0-9]+)",              // keep low — kl2 (BEFORE regular keep)
        r"^(tl[0-9]+)",              // target lower — tl5 (BEFORE regular target)
        r"^(rg[0-9]+)",              // reroll greater — rg5
        r"^(rx[0-9]+)",              // reroll exact — rx6 (BEFORE regular reroll)
        r"^(k[0-9]+)",               // keep high — k3
        r"^(d[0-9]+)",               // drop — d1
        r"^(r[0-9]+)",               // reroll — r1
        r"^(t[0-9]+)",               // target — t4, t7
        r"^(favor[0-9]+)",           // Broken Empires Favor (BEFORE failure)
        r"^(f[0-9]+)",               // failure — f1
        r"^(esss?[0-9]+)",           // essence20 — ess4, esss4 (BEFORE explode)
        r"^(e[0-9]*)",               // explode — e, e6 (AFTER indefinite explode)
        r"^(b[0-9]*)",               // botch — b, b1
        r"^(cpd)",                   // cyberpunk red damage — cpd (BEFORE cancel's bare `c`)
        r"^(c)",                     // cancel — c
        r"^(wfrp[0-9]+)",            // warhammer fantasy — wfrp67 (BEFORE wng/wit/ww)
        r"^(tbe[0-9]+(?:e[0-9]+)?)", // The Broken Empires — tbe65e4 (keeps e# as Expertise)
        r"^(wng[0-9]*t?)",           // wrath & glory — wng patterns
        r"^(gbs|gb)",                // godbound — gbs (BEFORE gb), gb
        r"^(hs[nkh])",               // hero system — hsn, hsk, hsh
        r"^(dh)",                    // dark heresy — dh
        r"^(fudge|df)",              // fudge — fudge, df
        r"^(d6s[0-9]+(?:\+[0-9]+)?(?:\-[0-9]+)?)", // d6 system — d6s patterns
        r"^(cpr)",                   // cyberpunk red — cpr
        r"^(wit)",                   // witcher — wit
        r"^(bnw)",                   // brave new world — bnw
        r"^(alien)",                 // alien base — alien (exact)
        r"^(aliens[0-9]+)",          // alien stress — aliens1, aliens2, etc.
        r"^(wwc[0-9]+)",             // wild words cut — wwc2, wwc3, etc. (before basic ww)
        r"^(ms[0-9]+[ad]?|ms[ad]?|ms)", // mothership
        r"^(ww)",                    // wild words — ww (basic)
        r"^(plot)",                  // plotweaver — plot
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("Failed to compile SPLIT_MODIFIER_PATTERNS entry"))
    .collect()
});

/// `4d6s`: D6 System writes its count after the word (`d6s4`), unlike D6
/// Legends' `5d6l`, and a glued `s` may instead mean simple output. The flag
/// advice alone sent a D6 System player to plain dice, so both are named, as
/// rules rather than one roll: `4d6s + 2` or `p 4d6s` would lose the rest.
fn d6_system_spelling(dice_part: &str, modifiers_part: &str) -> Option<anyhow::Error> {
    let dice = dice_part.to_ascii_lowercase();
    let count = dice.strip_suffix("d6")?;
    let real_count = count
        .parse::<u32>()
        .is_ok_and(|n| (1..=MAX_DICE).contains(&n));
    (modifiers_part.eq_ignore_ascii_case("s") && real_count).then(|| {
        anyhow!(
            "D6 System puts the count after the word, like `d6s{count}`; for simple output, put \
             `s` at the start of the roll"
        )
    })
}

// Split combined modifiers like "e6k3r1" into ["e6", "k3", "r1"]
fn split_combined_modifiers(input: &str) -> Result<Vec<String>> {
    if input.is_empty() {
        return Ok(vec![]);
    }

    // Special handling for Mothership patterns - don't strip trailing +/-
    // because they're part of the modifier, not operators
    if input.starts_with("ms") {
        // This is a Mothership modifier, return it as-is
        return Ok(vec![input.to_string()]);
    }

    // First, check if there's a trailing operator and separate it
    let (modifiers_part, _trailing_op) = if input.ends_with(['+', '-', '*', '/']) {
        let op_pos = input.len() - 1;
        (&input[..op_pos], Some(&input[op_pos..]))
    } else {
        (input, None)
    };

    let mut modifiers = Vec::new();
    let mut remaining = modifiers_part;

    // Use progress tracking instead of arbitrary iteration limit
    let mut last_length = remaining.len();
    let mut no_progress_count = 0;
    const MAX_NO_PROGRESS: usize = 3;

    while !remaining.is_empty() {
        let mut found_match = false;

        for regex in SPLIT_MODIFIER_PATTERNS.iter() {
            if let Some(captures) = regex.captures(remaining)
                && let Some(matched) = captures.get(1)
            {
                let modifier = matched.as_str().to_string();
                modifiers.push(modifier.clone());

                // Move past this modifier
                remaining = &remaining[matched.end()..];
                found_match = true;

                break;
            }
        }

        if !found_match {
            // Glued `4d6dh1` splits off `dh`, the Dark Heresy word, first
            let after_last = format!("{}{remaining}", modifiers.last().map_or("", String::as_str));
            if let Some(refusal) = other_bot_spelling_refusal(remaining)
                .or_else(|| other_bot_spelling_refusal(&after_last))
            {
                return Err(refusal);
            }
            // It said "Unable to parse combined modifier: 'p' at position: 'p'".
            // A flag (`1d20p`) and D6 Legends' `l` (`d6l`) have their own advice
            let own_advice = (ROLL_FLAGS.contains(&remaining) || remaining == "l")
                .then(|| parse_modifier_token(remaining).err())
                .flatten();
            return Err(own_advice.unwrap_or_else(|| anyhow!("Unknown modifier: `{remaining}`")));
        }

        // Progress tracking
        let current_length = remaining.len();
        if current_length == last_length {
            no_progress_count += 1;
            if no_progress_count > MAX_NO_PROGRESS {
                return Err(anyhow!(
                    "Infinite loop detected while parsing modifiers '{}' at position: '{}'",
                    input,
                    remaining
                ));
            }
        } else {
            no_progress_count = 0;
            last_length = current_length;
        }
    }

    if modifiers.is_empty() {
        return Err(anyhow!("Unknown modifier: `{input}`"));
    }

    Ok(modifiers)
}

/// The flags a roll may start with: private, simple, no results, unsorted.
pub(crate) const ROLL_FLAGS: [&str; 4] = ["p", "s", "nr", "ul"];

fn parse_flags<'a>(dice: &mut DiceRoll, mut remaining: &'a str) -> &'a str {
    let mut changed = true;
    while changed {
        changed = false;
        remaining = remaining.trim_start();

        for flag in ROLL_FLAGS {
            if remaining.starts_with(flag) {
                // A complete flag is followed by whitespace or the end. Any
                // Unicode whitespace counts, as it does everywhere else in the
                // parser: `p` then a no-break space (macOS Option+Space, French
                // keyboards) posted the "private" roll publicly.
                let after_flag = &remaining[flag.len()..];
                if after_flag.is_empty() || after_flag.starts_with(char::is_whitespace) {
                    match flag {
                        "p" => dice.private = true,
                        "s" => dice.simple = true,
                        "nr" => dice.no_results = true,
                        "ul" => dice.unsorted = true,
                        _ => {}
                    }
                    remaining = remaining[flag.len()..].trim_start();
                    changed = true;
                    break;
                }
            }
        }
    }

    remaining
}

fn parse_label<'a>(dice: &mut DiceRoll, remaining: &'a str) -> &'a str {
    if let Some(captures) = LABEL_REGEX.captures(remaining) {
        let label_content = &captures[1];
        let trimmed = label_content.trim();
        // An empty label (`() 1d6`) showed as `****:`
        dice.label = super::shows_text(trimmed).then(|| trimmed.to_string());
        return captures
            .get(0)
            .map_or(remaining, |label| &remaining[label.end()..]);
    }
    remaining
}

fn parse_comment<'a>(dice: &mut DiceRoll, remaining: &'a str) -> &'a str {
    if remaining.trim() == "!" {
        dice.comment = Some("".to_string());
        return "";
    }

    if let Some(captures) = COMMENT_REGEX.captures(remaining) {
        let comment_content = captures[1].trim();

        // Handle semicolon in comments - take everything before first semicolon
        if comment_content.contains(';') {
            if let Some(first_part) = comment_content.split(';').next() {
                let trimmed = first_part.trim();
                dice.comment = Some(trimmed.to_string());
            } else {
                dice.comment = Some("".to_string());
            }
        } else {
            dice.comment = Some(comment_content.to_string());
        }

        captures
            .get(0)
            .map_or(remaining, |comment| remaining[..comment.start()].trim())
    } else {
        remaining
    }
}

/// `expanded`, the dice the alias `alias` writes. An alias with no dice
/// (`sr0`, `0cod`) expands to `0d6`, which said "Roll at least 1 die, like
/// `1d6`"; it says how that system's roll is written instead.
fn parse_alias_expansion(alias: &str, expanded: &str) -> Result<DiceRoll> {
    parse_single_dice_expression(expanded).map_err(|error| {
        if expanded.starts_with("0d") {
            unreadable_roll(alias.split_whitespace().next().unwrap_or(alias))
        } else {
            error
        }
    })
}

fn parse_base_dice(dice: &mut DiceRoll, part: &str) -> Result<()> {
    // Try alias expansion first (this handles +d20, -d20, etc.)
    if let Some(expanded) = super::aliases::expand_alias(part) {
        let expanded_dice = parse_alias_expansion(part, &expanded)?;
        dice.count = expanded_dice.count;
        dice.sides = expanded_dice.sides;
        dice.modifiers.extend(expanded_dice.modifiers);
        return Ok(());
    }

    // Check if this is a simple dice expression
    if DICE_ONLY_REGEX.is_match(part) {
        return parse_simple_dice_part(dice, part);
    }

    // If it's not a simple dice expression, it might be a combined expression
    // that needs to be split further
    if part.contains('d')
        && let Some((dice_part, modifiers_part)) = split_dice_and_modifiers(part)
    {
        // `4d6s+2` reaches here, `4d6s + 2` the dice-and-modifiers split
        if let Some(refusal) = d6_system_spelling(&dice_part, &modifiers_part) {
            return Err(refusal);
        }
        // Parse the dice part
        parse_simple_dice_part(dice, &dice_part)?;

        // Parse the modifiers part if any
        parse_modifiers_from_part(dice, &modifiers_part)?;
        return Ok(());
    }

    Err(unreadable_roll(part))
}

// Helper function to parse modifiers from a part, reducing duplication
fn parse_modifiers_from_part(dice: &mut DiceRoll, modifiers_part: &str) -> Result<()> {
    if !modifiers_part.is_empty() {
        let modifier_parts = split_combined_modifiers(modifiers_part)?;
        for modifier_part in modifier_parts {
            let modifier = parse_single_modifier(&modifier_part)?;
            dice.modifiers.push(modifier);
        }
    }
    Ok(())
}

fn parse_simple_dice_part(dice: &mut DiceRoll, part: &str) -> Result<()> {
    let (count, sides) = parse_dice_term(part)?;
    dice.count = count;
    dice.sides = sides;
    Ok(())
}

// Every `NdS` term, main roll or `+ 2d6` operand, goes through these limits. Operands once
// skipped them: `1d6 + 1d4000000000` panicked the roller and `99999999999d6` rolled one die.
// DICE_ONLY_REGEX guarantees ASCII digits (`[0-9]`, not the Unicode digit class that took
// `４`), so a failed parse can only mean the number overflowed.
fn parse_dice_term(part: &str) -> Result<(u32, u32)> {
    let captures = DICE_ONLY_REGEX
        .captures(part)
        .ok_or_else(|| unreadable_roll(part))?;

    let count = match captures.get(1) {
        Some(m) => m
            .as_str()
            .parse()
            .map_err(|_| anyhow!("Roll at most {MAX_DICE} dice at once"))?,
        None => 1,
    };
    let sides = if &captures[2] == "%" {
        100
    } else {
        captures[2]
            .parse()
            .map_err(|_| anyhow!("Dice can have at most {MAX_SIDES} sides"))?
    };

    if count == 0 {
        return Err(anyhow!("Roll at least 1 die, like `1d6`"));
    }
    if count > MAX_DICE {
        return Err(anyhow!("Roll at most {MAX_DICE} dice at once"));
    }
    if sides < 1 {
        return Err(anyhow!("A die needs at least 1 side, like `1d6`"));
    }
    if sides > MAX_SIDES {
        return Err(anyhow!("Dice can have at most {MAX_SIDES} sides"));
    }

    Ok((count, sides))
}

fn parse_all_modifiers(dice: &mut DiceRoll, parts: &[String]) -> Result<()> {
    let mut i = 0;
    while i < parts.len() {
        let part = &parts[i];

        // Try parsing operator + operand pairs
        if i + 1 < parts.len()
            && let Some(consumed) = try_parse_operator_pair(dice, &parts[i], &parts[i + 1])?
        {
            i += consumed;
            if consumed == 2
                && let Some(next) = parts.get(i)
            {
                refuse_number_then_drop(&parts[i - 2], &parts[i - 1], next)?;
            }

            // Modifiers written after a dice operand belong to that operand, for
            // every operator: after `-`, `*` and `/` they went on the main roll,
            // so `4d6 - 2d6 k1` kept one of the 4d6 (glued `4d6-2d6k1` was right).
            if consumed == 2
                && matches!(parts[i - 2].as_str(), "+" | "-" | "*" | "/")
                && parts[i - 1].contains('d')
            {
                // Check if following tokens are modifiers for the dice we just added
                let mut modifier_tokens = Vec::new();
                let mut j = i;
                // A bare `e` or `b` too: `2d6 + 1d6 e` exploded the 2d6, while
                // `+ 1d6 e6` and `+ 1d6 ie` went on the 1d6
                while j < parts.len()
                    && (is_modifier_start(&parts[j]) || matches!(parts[j].as_str(), "e" | "b"))
                {
                    modifier_tokens.push(parts[j].clone());
                    j += 1;
                }

                if !modifier_tokens.is_empty() {
                    // Handle combined modifiers properly
                    if let Some(
                        Modifier::AddDice(dice_roll)
                        | Modifier::SubtractDice(dice_roll)
                        | Modifier::MultiplyDice(dice_roll)
                        | Modifier::DivideDice(dice_roll),
                    ) = dice.modifiers.last_mut()
                    {
                        for token in &modifier_tokens {
                            // Check if this token is combined modifiers
                            if is_combined_modifiers_token(token) {
                                // Split combined modifiers and add each one
                                let combined_parts = split_combined_modifiers(token)?;
                                for combined_part in combined_parts {
                                    let modifier = parse_single_modifier(&combined_part)?;
                                    dice_roll.modifiers.push(modifier);
                                }
                            } else {
                                // Single modifier
                                let modifier = parse_single_modifier(token)?;
                                dice_roll.modifiers.push(modifier);
                            }
                        }
                    }
                    i += modifier_tokens.len(); // Skip the modifier tokens we just processed
                }
            }
            continue;
        }

        // An operator whose operand was neither a number nor dice
        if matches!(part.as_str(), "+" | "-" | "*" | "/") {
            return Err(missing_operand(part, parts.get(i + 1)));
        }

        // Check if this part is combined modifiers before parsing as single
        if is_combined_modifiers_token(part) {
            let modifier_parts = split_combined_modifiers(part)?;

            for modifier_part in modifier_parts {
                let modifier = parse_single_modifier(&modifier_part)?;
                dice.modifiers.push(modifier);
            }
        } else {
            // Parse single modifier
            let modifier = parse_single_modifier(part)?;
            dice.modifiers.push(modifier);
        }
        i += 1;
    }
    Ok(())
}

/// A number in the math followed by a drop (`+ 1 d4`) is almost always added
/// dice with a slipped space: `1d20 + 5 + 1 d4` dropped the d20 and showed 6,
/// and `6d10 t7 + 2 d10` dropped five of the six dice it counted. A drop
/// written there means nothing a drop before the math doesn't (`4d6 d1 + 2`),
/// so the roll is refused, and the message names only the dice: pointing to the
/// drop as well sent `dheart + 1 d6` to `dheart d6 + 1`, which a system that
/// takes no drop refuses too.
fn refuse_number_then_drop(operator: &str, number: &str, next: &str) -> Result<()> {
    let is_number = !number.is_empty() && number.bytes().all(|b| b.is_ascii_digit());
    // `d6s4` is the D6 System word, not a drop
    let Some(drop_digits) = next.strip_prefix('d').filter(|_| !next.starts_with("d6s")) else {
        return Ok(());
    };
    let digits_end = drop_digits
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(drop_digits.len());
    if !matches!(operator, "+" | "-" | "*" | "/") || !is_number || digits_end == 0 {
        return Ok(());
    }
    let drop = &next[..=digits_end];
    Err(anyhow!(
        "Write `{operator} {number}{next}` with no space inside the dice: `{number} {drop}` \
         reads as {number} and then a drop"
    ))
}

/// The error for a modifier whose number didn't read, where `example` is a
/// spelling that rolls (`k3`). It said "Invalid keep value in 'k'", naming the
/// parser's step instead of what to type.
fn unreadable_number(part: &str, example: &str) -> anyhow::Error {
    // What follows the example's own letters: `x6` of `rxx6` (for `rx6`) is no number
    let letters_end = example
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(example.len());
    let number = part.strip_prefix(&example[..letters_end]).unwrap_or(part);
    if number.is_empty() {
        anyhow!("`{part}` needs a number, like `{example}`")
    } else if number
        .chars()
        .any(|c| c.is_numeric() && !c.is_ascii_digit())
    {
        anyhow!("Write numbers with the digits 0-9, like `{example}`")
    } else if number.bytes().all(|b| b.is_ascii_digit()) {
        anyhow!("`{part}` has too big a number")
    } else {
        anyhow!("Unknown modifier: `{part}`")
    }
}

/// A game-system word, as the letters that start a roll (after any dice
/// count), and how that system's roll is written. Matched only when the letters
/// are exactly the word, so `edge` is not read as Earthdawn's `ed`.
const SYSTEM_WORD_HINTS: [(&str, &str); 36] = [
    ("dheart", "Daggerheart rolls are `dheart` and `dheartgm`"),
    (
        "alien",
        "An Alien roll is 1 to 20 dice, with any stress dice: `alien4` or `alien4s2`",
    ),
    (
        "fitd",
        "Forged in the Dark rolls 0 to 10 dice, like `fitd2`",
    ),
    (
        "wfrp",
        "A WFRP test is a target from 1 to 100, like `wfrp45`",
    ),
    ("ed4e", "Earthdawn 4e steps are 1 to 100, like `ed4e15`"),
    (
        "tbe",
        "Write a Broken Empires skill as a number, with any Expertise glued on: `tbe55` or `tbe55e2`",
    ),
    (
        "ess",
        "An Essence20 skill die is `d2`, `d4`, `d6`, `d8`, `d10`, `d12`, `2d8` or `3d6`, like `ess1d8`",
    ),
    (
        "vtm",
        "Write a Vampire roll as its pool (1 to 30) and Hunger dice (0 to 5), like `vtm7h2`",
    ),
    ("bnw", "Brave New World is `bnw` and a pool, like `bnw3`"),
    (
        "cod",
        "Chronicles of Darkness is a pool and `cod`, like `4cod` or `4cod8`",
    ),
    (
        "wod",
        "World of Darkness is a pool, `wod` and a difficulty, like `4wod8`",
    ),
    (
        "cpd",
        "Cyberpunk Red damage is `cpd` and its dice, like `cpd3`",
    ),
    ("snm", "Sunsails is `snm` and a pool, like `snm5`"),
    (
        "cd",
        "Conan combat dice are `cd` and 1 to 100 dice, like `cd4`",
    ),
    ("dp", "Plot dice need a count, like `3dp`"),
    ("d6s", "D6 System is `d6s` and a pool, like `d6s4`"),
    ("sil", "Silhouette rolls 1 to 10 dice, like `sil3`"),
    (
        "tdh",
        "The Darkest House is `tdh` and a Rating, like `tdh4`",
    ),
    ("wng", "Wrath & Glory is `wng` and its dice, like `wng 4d6`"),
    (
        "hs",
        "Hero System is a dice count and `hsn`, `hsk` or `hsh`, like `2hsn`",
    ),
    (
        "lf",
        "Write a Lasers & Feelings roll as dice and your number from 2 to 5, like `2lf4`",
    ),
    ("ex", "An Exalted roll is `ex` and a pool, like `ex5`"),
    ("ed", "Earthdawn steps are 1 to 50, like `ed15`"),
    (
        "ol",
        "Open Legend is `ol` and an attribute score from 0 to 10, like `ol5`",
    ),
    ("sp", "Storypath is `sp` and a pool, like `sp4`"),
    ("sr", "Shadowrun is `sr` and a pool, like `sr6`"),
    (
        "sw",
        "Savage Worlds trait dice are `sw4`, `sw6`, `sw8`, `sw10` and `sw12`",
    ),
    (
        "cs",
        "A Cypher task is `cs`, a space and a level from 1 to 10, like `cs 3`",
    ),
    (
        "dd",
        "Double-digit dice are `dd` and two dice sizes, like `dd34` (a d3 for tens, a d4 for ones)",
    ),
    ("dh", "Dark Heresy is `dh` and its dice, like `dh 4d10`"),
    ("df", "Fudge dice need a count, like `4df`"),
    (
        "wh",
        "A Warhammer 40k roll is dice, `wh` and a target, like `3wh4+`",
    ),
    ("yz", "Year Zero is a pool and `yz`, like `6yz`"),
    (
        "ww",
        "Wild Words is `ww` and 1 to 20 dice, like `ww3` or `ww4c2`",
    ),
    (
        "mm",
        "Marvel Multiverse is `mm`, then any edges and troubles, like `mm 2e`",
    ),
    ("gb", "Godbound is `gb` and its dice, like `gb 3d8`"),
];

/// The error for a word that isn't dice. It said "Invalid dice expression:
/// sw2", which named neither the mistake nor the fix; this says what was
/// recognised and how it is written.
fn unreadable_roll(part: &str) -> anyhow::Error {
    if part.chars().any(|c| c.is_numeric() && !c.is_ascii_digit()) {
        return anyhow!("Write numbers with the digits 0-9, like `2d6`");
    }
    if part.starts_with('(') {
        return anyhow!("Close the label with `)`, like `(Attack) 1d20`");
    }
    if let Some(operator) = part.chars().next().filter(|c| "+-*/".contains(*c)) {
        return anyhow!("Start the roll with dice, like `2d6`, not `{operator}`");
    }
    if let Some(count) = part.strip_suffix('d')
        && count.bytes().all(|b| b.is_ascii_digit())
    {
        return anyhow!("`{part}` needs a number of sides, like `{part}6`");
    }
    for flag in ROLL_FLAGS {
        if let Some(rest) = part.strip_prefix(flag)
            && DICE_ONLY_REGEX.is_match(rest)
        {
            return anyhow!("Put a space after the flag: `{flag} {rest}`");
        }
    }
    let after_count = part.trim_start_matches(|c: char| c.is_ascii_digit());
    let letters_end = after_count
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(after_count.len());
    let typed_letters = &after_count[..letters_end];
    let letters = match typed_letters {
        // The letters around Vampire's and D6 System's numbers
        "vtmh" => "vtm",
        "d" if after_count.starts_with("d6s") => "d6s",
        "ed" if after_count.starts_with("ed4e") => "ed4e",
        "hsn" | "hsk" | "hsh" => "hs",
        // `codr` is the rote form of `cod8` and `cod9`
        "codr" => "cod",
        letters => letters,
    };
    // `1dd6` is a doubled `d`, not double-digit dice
    let counted = after_count.len() < part.len();
    let count = &part[..part.len() - after_count.len()];
    if let Some(hint) = system_detail_hint(count, typed_letters, &after_count[letters_end..]) {
        return hint;
    }
    if let Some((_, hint)) = SYSTEM_WORD_HINTS
        .iter()
        .find(|(word, _)| *word == letters && !(counted && *word == "dd"))
    {
        return anyhow!("{hint}");
    }
    if is_bare_dice_modifier(part) {
        return anyhow!("`{part}` goes after the dice, like `4d6 {part}`");
    }
    if super::aliases::expand_alias(part).is_some() {
        return anyhow!("`{part}` rolls its own dice: write it alone, or split rolls with `;`");
    }
    if part.bytes().all(|b| b.is_ascii_digit()) {
        return anyhow!("`{part}` isn't dice; write dice like `2d6`");
    }
    if part.len() >= 2 && part.bytes().all(|b| b.is_ascii_alphabetic()) {
        return anyhow!(
            "`{part}` isn't a roll. Put words after `!` as a comment, like `1d20 + 5 ! to hit`"
        );
    }
    anyhow!("`{part}` isn't a roll; write dice like `2d6`")
}

/// The part a player got wrong in a system roll whose word and dice count are
/// right, where the system's general hint would repeat what they wrote:
/// `ww4c9` was told "Wild Words is `ww` and 1 to 20 dice". `letters` are as
/// typed, before `unreadable_roll` maps them to a hint word (`codr` stays `codr`).
fn system_detail_hint(count: &str, letters: &str, rest: &str) -> Option<anyhow::Error> {
    let number = |text: &str| text.parse::<u32>().ok();
    match letters {
        // `ww4c9`: the cut is fewer dice than the pool
        "ww" if count.is_empty() => {
            let (dice, cut) = rest.split_once('c')?;
            let dice = number(dice).filter(|n| (1..=20).contains(n))?;
            // `ww4c2x`: the cut is fine, what follows it isn't
            if !cut.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(if dice < 2 {
                anyhow!("Cut from a pool of 2 or more dice, like `ww4c2`")
            } else {
                anyhow!(
                    "Cut 1 to {} of the {dice} dice, like `ww{dice}c1`",
                    dice - 1
                )
            })
        }
        // `alien4s0`, `alien4s`
        "alien" if count.is_empty() => {
            let (dice, stress) = rest.split_once('s')?;
            let dice = number(dice).filter(|n| (1..=20).contains(n))?;
            if !stress.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            Some(if number(stress) == Some(0) {
                anyhow!("With no stress, leave out the `s`: `alien{dice}`")
            } else {
                anyhow!("Stress is 1 to {ALIEN_MAX_STRESS}, like `alien{dice}s2`")
            })
        }
        // `2lf6`, `2lf4x`
        "lf" if number(count).is_some_and(|n| (1..=20).contains(&n)) => {
            let digits = rest
                .find(|c: char| !c.is_ascii_digit())
                .unwrap_or(rest.len());
            let target = number(&rest[..digits])?;
            if !(2..=5).contains(&target) {
                // `2lf6f` keeps its Feelings in the example
                let kind = match &rest[digits..] {
                    kind @ ("l" | "f") => kind,
                    _ => "",
                };
                Some(anyhow!(
                    "Your Lasers & Feelings number is 2 to 5, like `{count}lf4{kind}`"
                ))
            } else if digits < rest.len() {
                Some(anyhow!(
                    "End a Lasers & Feelings roll with `l` for Lasers or `f` for Feelings, like `{count}lf{target}f`"
                ))
            } else {
                None
            }
        }
        // `4codr8`, `4cod8r`: rote with 8-again or 9-again is the `cod8`/`cod9`
        // roll with `codr`'s `r7`
        "codr" | "cod" if number(count).is_some_and(|n| (1..=MAX_DICE).contains(&n)) => {
            let again = match letters {
                "codr" => rest,
                _ => rest.strip_suffix('r')?,
            };
            matches!(again, "8" | "9")
                .then(|| anyhow!("Roll `{count}cod{again} r7` for rote with {again}-again"))
        }
        // `cpr5`, `wit5`: a bonus glued on, as `3df2` below
        "cpr" | "wit" if count.is_empty() => number(rest).map(|bonus| {
            anyhow!(
                "Write `{letters} + {bonus}` to add {bonus}: a number can't be glued to `{letters}`"
            )
        }),
        // `3df2`: a number glued on is math the player meant to add
        "df" if number(count).is_some_and(|n| (1..=MAX_DICE).contains(&n)) => {
            number(rest).map(|bonus| {
                anyhow!(
                    "Write `{count}df + {bonus}` to add {bonus}: a number can't be glued to `df`"
                )
            })
        }
        _ => None,
    }
}

/// The dice modifiers, longest first so `irx` is tried before `ir` and `i`.
const DICE_MODIFIER_WORDS: [&str; 18] = [
    "adv", "dis", "irg", "irx", "ir", "ie", "km", "kl", "tl", "rg", "rx", "i", "e", "k", "r", "t",
    "f", "b",
];

/// A dice modifier with its number and nothing else (`kl2`, `t7ds10`), as
/// typed on its own without dice in front.
fn is_bare_dice_modifier(part: &str) -> bool {
    let Some(rest) = DICE_MODIFIER_WORDS
        .iter()
        .find_map(|word| part.strip_prefix(word))
    else {
        return false;
    };
    let (number, double) = rest.split_once("ds").unwrap_or((rest, "0"));
    let is_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    is_digits(number) && is_digits(double)
}

/// The error for a modifier given 0 where it needs at least 1 (`k0`, `t0`).
fn must_be_positive(part: &str, example: &str) -> anyhow::Error {
    anyhow!("`{part}` must be 1 or more, like `{example}`")
}

/// The error for an operator with no number or dice after it. It said "Invalid
/// modifier '+' - contains operator", blaming the `+` for `1d20 + 99999999999` (a
/// number too large) or `4d6+2k3` (an operand that isn't one).
fn missing_operand(operator: &str, operand: Option<&String>) -> anyhow::Error {
    match operand {
        Some(number) if number.bytes().all(|b| b.is_ascii_digit()) => {
            anyhow!("`{number}` is too big a number")
        }
        Some(operand) => anyhow!("`{operator}` needs a number or dice after it, got `{operand}`"),
        None => anyhow!("`{operator}` needs a number or dice after it"),
    }
}

/// Modifier prefixes recognised by [`is_combined_modifiers_token`], in match order.
///
/// **Order is load-bearing.** Multi-character prefixes (`ie`, `adv`, `dis`, `irg`,
/// `irx`, `ir`, `km`, `kl`, `tl`, `rg`, `rx`) must be tried before the single-character prefixes
/// they shadow (`i`, `e`, `k`, `t`, `r`, `d`), or a longer modifier is silently
/// truncated into a shorter one. Do not reorder.
static COMBINED_MODIFIER_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^(ie[0-9]*)",    // Indefinite explode first (longer pattern)
        r"^(adv[0-9]+)",   // Advantage (before explode)
        r"^(dis[0-9]+)",   // Disadvantage (before drop)
        r"^(irg[0-9]+)",   // Indefinite reroll greater
        r"^(irx[0-9]+)",   // Indefinite reroll exact
        r"^(ir[0-9]+)",    // Indefinite reroll
        r"^(i[0-9]*)",     // Implode (AFTER ie/irg/irx/ir)
        r"^(km[0-9]+)",    // Keep middle
        r"^(kl[0-9]+)",    // Keep low
        r"^(tl[0-9]+)",    // Target lower (must come before regular target)
        r"^(rg[0-9]+)",    // Reroll greater
        r"^(rx[0-9]+)",    // Reroll exact
        r"^(e[0-9]*)",     // Explode
        r"^(k[0-9]+)",     // Keep high
        r"^(d[0-9]+)",     // Drop
        r"^(r[0-9]+)",     // Reroll
        r"^(t[0-9]+)",     // Target - KEY FOR D6 LEGENDS
        r"^(favor[0-9]+)", // Broken Empires Favor (before failure)
        r"^(f[0-9]+)",     // Failure - KEY FOR D6 LEGENDS
        r"^(b[0-9]*)",     // Botch
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("Failed to compile COMBINED_MODIFIER_PATTERNS entry"))
    .collect()
});

fn is_combined_modifiers_token(input: &str) -> bool {
    if input.is_empty() {
        return false;
    }

    // Handle D6 system expressions specially - don't treat as combined modifiers
    if input.contains('d') {
        // Don't treat standalone dice expressions as combined modifiers
        if is_standalone_dice_expression(input) {
            return false;
        }

        // Don't treat D6 system expressions as combined modifiers
        if input.starts_with("d6s") {
            return false;
        }
    }

    // Check if it starts with common modifier patterns and has more after the first one
    for regex in COMBINED_MODIFIER_PATTERNS.iter() {
        if let Some(captures) = regex.captures(input) {
            let first_modifier = &captures[1];
            let match_length = first_modifier.len();

            // Safety check for zero-length matches
            if match_length == 0 {
                continue;
            }

            // If the match is the entire string, it's a single modifier, not combined
            if match_length == input.len() {
                return false;
            }

            // If there's more after the first modifier, check if it looks like more modifiers
            let remaining = &input[match_length..];
            let result = is_modifier_start(remaining);

            return result;
        }
    }

    false
}

/// Modifier prefixes recognised by [`starts_with_modifier_pattern`], in match order.
///
/// **Order is load-bearing** for the same reason as [`SPLIT_MODIFIER_PATTERNS`]:
/// longer prefixes must precede the shorter ones they shadow. Do not reorder.
static MODIFIER_START_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^ie[0-9]*",    // Indefinite explode: ie, ie6
        r"^adv[0-9]+",   // Advantage: adv1 (before explode)
        r"^dis[0-9]+",   // Disadvantage: dis1 (before drop)
        r"^irg[0-9]+",   // Indefinite reroll greater: irg5
        r"^irx[0-9]+",   // Indefinite reroll exact: irx6
        r"^ir[0-9]+",    // Indefinite reroll: ir1
        r"^i[0-9]*",     // Implode: i, i2 (AFTER ie/irg/irx/ir)
        r"^km[0-9]+",    // Keep middle: km3
        r"^kl[0-9]+",    // Keep low: kl2
        r"^tl[0-9]+",    // Target lower: tl5
        r"^tn[0-9]+",    // Conan 2d20 target number: tn12, tn12f3c19 (before t)
        r"^rg[0-9]+",    // Reroll greater: rg5
        r"^rx[0-9]+",    // Reroll exact: rx6
        r"^k[0-9]+",     // Keep high: k3
        r"^d[0-9]+",     // Drop: d1
        r"^r[0-9]+",     // Reroll: r1
        r"^t[0-9]+",     // Target: t4, t7 - CRITICAL FOR D6 LEGENDS
        r"^favor[0-9]+", // Broken Empires Favor (before failure)
        r"^f[0-9]+",     // Failure: f1 - CRITICAL FOR D6 LEGENDS
        r"^esss?[0-9]+", // Essence20 skill die: ess4, esss4 (before explode)
        r"^e[0-9]*",     // Explode: e, e6
        r"^b[0-9]*",     // Botch: b, b1
        r"^c$",          // Cancel: c (exact match)
        // System modifiers
        r"^wfrp[0-9]+",            // Warhammer Fantasy 4e: wfrp67
        r"^tbe[0-9]+(?:e[0-9]+)?", // The Broken Empires: tbe65e4 (e# is Expertise)
        r"^wng",                   // Wrath & Glory patterns
        r"^gb$",                   // Godbound (exact)
        r"^gbs$",                  // Godbound straight (exact)
        r"^hs[nkh]",               // Hero System
        r"^dh$",                   // Dark Heresy (exact)
        r"^fudge$",                // Fudge (exact)
        r"^df$",                   // Fudge dice (exact)
        r"^d6s[0-9]+",             // D6 System
        r"^cpr$",                  // Cyberpunk Red (exact)
        r"^cpd$",                  // Cyberpunk Red damage (exact)
        r"^wit$",                  // Witcher (exact)
        r"^alien$",                // Alien base modifier (exact)
        r"^aliens[0-9]+",          // Alien stress modifiers: aliens1, aliens2, etc.
        r"^fitd$",                 // Forged in the Dark (exact)
        r"^fitd0$",                // FitD zero dice (exact)
        r"^plot$",                 // Plotweaver/Cosmere RPG plot die (exact)
        r"^tdhc?$",                // The Darkest House die: tdh, tdhc (exact)
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("Failed to compile MODIFIER_START_PATTERNS entry"))
    .collect()
});

fn is_modifier_start(input: &str) -> bool {
    if input.is_empty() {
        return false;
    }

    // Special case: Don't treat single letters as modifiers if they could be part of game system aliases
    if input.len() == 1 {
        // Cancel and implode are the only single-letter modifiers
        return matches!(input, "c" | "i");
    }

    // Check if it starts with any known modifier pattern (not requiring it to be complete)

    // Check if the input starts with any of these patterns
    MODIFIER_START_PATTERNS
        .iter()
        .any(|regex| regex.is_match(input))
}

fn try_parse_operator_pair(
    dice: &mut DiceRoll,
    first: &str,
    second: &str,
) -> Result<Option<usize>> {
    match first {
        NUMBER_DIVIDED_BY_ROLL_OP => {
            let num = second
                .parse::<i32>()
                .map_err(|_| anyhow!("`{second}` is too big a number"))?;
            dice.modifiers.push(Modifier::NumberDividedByRoll(num));
            return Ok(Some(2));
        }
        "+" => {
            if let Ok(num) = second.parse::<i32>() {
                dice.modifiers.push(Modifier::Add(num));
                return Ok(Some(2));
            } else if is_dice_expression(second) {
                let dice_roll = parse_dice_expression_only(second)?;
                dice.modifiers.push(Modifier::AddDice(dice_roll));
                return Ok(Some(2));
            } else if second.contains('d') {
                // This might be a complex dice expression like "1d4e4" or just "d10"
                let dice_roll = parse_complex_dice_expression(second)?;
                dice.modifiers.push(Modifier::AddDice(dice_roll));
                return Ok(Some(2));
            }
        }
        "-" => {
            if let Ok(num) = second.parse::<i32>() {
                dice.modifiers.push(Modifier::Subtract(num));
                return Ok(Some(2));
            } else if is_dice_expression(second) {
                let dice_roll = parse_dice_expression_only(second)?;
                dice.modifiers.push(Modifier::SubtractDice(dice_roll));
                return Ok(Some(2));
            } else if second.contains('d') {
                // This might be a complex dice expression like "1d4e4" or just "d10"
                let dice_roll = parse_complex_dice_expression(second)?;
                dice.modifiers.push(Modifier::SubtractDice(dice_roll));
                return Ok(Some(2));
            }
        }
        "*" => {
            if let Ok(num) = second.parse::<i32>() {
                dice.modifiers.push(Modifier::Multiply(num));
                return Ok(Some(2));
            } else if is_dice_expression(second) {
                // Handle dice multiplication
                let dice_roll = parse_dice_expression_only(second)?;
                dice.modifiers.push(Modifier::MultiplyDice(dice_roll));
                return Ok(Some(2));
            } else if second.contains('d') {
                // Handle complex dice expressions for multiplication
                let dice_roll = parse_complex_dice_expression(second)?;
                dice.modifiers.push(Modifier::MultiplyDice(dice_roll));
                return Ok(Some(2));
            }
        }
        "/" => {
            if let Ok(num) = second.parse::<i32>() {
                if num == 0 {
                    return Err(anyhow!("Can't divide by 0"));
                }
                dice.modifiers.push(Modifier::Divide(num));
                return Ok(Some(2));
            } else if is_dice_expression(second) {
                // Handle dice division
                let dice_roll = parse_dice_expression_only(second)?;
                dice.modifiers.push(Modifier::DivideDice(dice_roll));
                return Ok(Some(2));
            } else if second.contains('d') {
                // Handle complex dice expressions for division
                let dice_roll = parse_complex_dice_expression(second)?;
                dice.modifiers.push(Modifier::DivideDice(dice_roll));
                return Ok(Some(2));
            }
        }
        _ => {}
    }

    Ok(None)
}

// Parse complex dice expressions that might have modifiers attached
fn parse_complex_dice_expression(input: &str) -> Result<DiceRoll> {
    if is_dice_expression(input) {
        // Simple dice expression
        return parse_dice_expression_only(input);
    }

    // Complex expression with modifiers - parse as a mini dice expression
    let mut dice = create_default_dice_roll();

    if let Some((dice_part, modifiers_part)) = split_dice_and_modifiers(input) {
        if let Some(refusal) = d6_system_spelling(&dice_part, &modifiers_part) {
            return Err(refusal);
        }
        // Parse the dice part
        parse_simple_dice_part(&mut dice, &dice_part)?;

        // Parse the modifiers part if any
        parse_modifiers_from_part(&mut dice, &modifiers_part)?;
        Ok(dice)
    } else {
        Err(match super::aliases::expand_alias(input) {
            Some(_) => {
                anyhow!("`{input}` can't be added to another roll; roll it on its own or after `;`")
            }
            None => unreadable_roll(input),
        })
    }
}

// Edge/trouble count for `mme<N>`/`mmt<N>`. A bare `mme` is one edge, as `mm e` is
// and as the rules define an edge; it used to mean none. Each count is a reroll loop in
// the roller, so it shares the dice cap: `mme2147483647` would have hung a worker, and an
// overflowing count silently became 0.
fn parse_marvel_count(digits: &str, what: &str) -> Result<i32> {
    if digits.is_empty() {
        return Ok(1);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(anyhow!(
            "Marvel Multiverse is `mm`, then any edges and troubles, like `mm 2e`"
        ));
    }
    match digits.parse::<u32>() {
        Ok(count) if count <= MAX_DICE => Ok(count as i32),
        _ => Err(anyhow!("Use at most {MAX_DICE} {what}")),
    }
}

// Shared level parsing for the advantage/disadvantage modifiers. The upper
// bound mirrors the 500 dice cap, since each level rolls one extra die.
fn parse_advantage_level(digits: &str, part: &str) -> Result<u32> {
    // The example is a d20 roll: `2d20 adv1` rolled 3d20 and added the top two,
    // which a player asking for advantage (`1d20 advantage`) would copy
    if digits.bytes().any(|b| b.is_ascii_alphabetic()) {
        return Err(anyhow!(
            "Write advantage as `adv1` and disadvantage as `dis1`, after the dice: `1d20 adv1` \
             rolls 2d20 and keeps the higher"
        ));
    }
    let (example, keeps) = if part.starts_with("dis") {
        ("dis1", "lower")
    } else {
        ("adv1", "higher")
    };
    // `2d20 adv` told to use `adv1` rolled 3d20 and kept two
    if digits.is_empty() {
        return Err(anyhow!(
            "`{part}` needs a number, like `1d20 {example}` (2d20, keep the {keeps})"
        ));
    }
    let level: u32 = digits
        .parse()
        .map_err(|_| unreadable_number(part, example))?;

    if level > MAX_DICE {
        return Err(anyhow!("`{part}` is too many: the most is {MAX_DICE}"));
    }

    Ok(level)
}

// Essence20 skill dice are carried as a rank number into `ESSENCE20_RANKS`
// (1 = d2 … 8 = 3d6) so the modifier token never contains a `d`.
fn parse_essence20_rank(digits: &str, part: &str, specialization: bool) -> Result<Modifier> {
    let rank: u32 = digits
        .parse()
        .map_err(|_| unreadable_number(part, "ess1d8"))?;

    let highest_rank = ESSENCE20_RANKS.len() as u32;
    if !(1..=highest_rank).contains(&rank) {
        return Err(anyhow!(
            "An Essence20 skill die is `d2`, `d4`, `d6`, `d8`, `d10`, `d12`, `2d8` or `3d6`, like `ess1d8`"
        ));
    }

    Ok(Modifier::Essence20(rank, specialization))
}

/// Build a [`Modifier::TwoD20Test`] from a captured `tn#[f#][c#]` token.
///
/// Omitted `f#` gives a Focus of 0 (no criticals) and omitted `c#` gives a
/// Complication range of 20 only, which is an ordinary trained Conan test. An
/// untrained test widens the range to 19-20, written `c19`.
fn parse_two_d20_test(captures: &regex::Captures<'_>) -> Result<Modifier> {
    let number = |index: usize, default: u32| -> Result<u32> {
        match captures.get(index) {
            Some(matched) => matched
                .as_str()
                .parse::<u32>()
                .map_err(|_| anyhow!("A Target Number is 1 to 20, like `tn12`")),
            None => Ok(default),
        }
    };

    let target = number(1, 0)?;
    let focus = number(2, 0)?;
    let complication = number(3, 20)?;

    if !(1..=20).contains(&target) {
        return Err(anyhow!("A Target Number is 1 to 20, like `tn12`"));
    }
    if focus > CONAN_MAX_FOCUS {
        return Err(anyhow!("Focus is 0 to {CONAN_MAX_FOCUS}, like `tn12f3`"));
    }
    if focus > target {
        return Err(anyhow!(
            "Focus ({focus}) can't be higher than the Target Number ({target})"
        ));
    }
    if !(2..=20).contains(&complication) {
        return Err(anyhow!(
            "Complications start on a number from 2 to 20, like `tn12c19`"
        ));
    }

    Ok(Modifier::TwoD20Test {
        target,
        focus,
        complication,
    })
}

/// Parse one modifier token, then refuse a threshold too big for the roller.
fn parse_single_modifier(part: &str) -> Result<Modifier> {
    let modifier = parse_modifier_token(part).map_err(|error| {
        other_bot_spelling_refusal(part)
            .or_else(|| comment_word_refusal(part))
            .unwrap_or(error)
    })?;
    // The value alone: an alias's token (`wngw1dn…`) isn't what the user typed
    if let Some(value) = oversized_threshold(&modifier) {
        return Err(anyhow!("`{value}` is too big a number"));
    }
    Ok(modifier)
}

/// Other dice bots' keep and drop (`kh3`, `dl1`, `dh1`), at the start of the
/// text, with what follows it
static KEEP_DROP_SPELLING_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(kh|dl|dh)([0-9]*)(?:$|[^a-z0-9])")
        .expect("Failed to compile KEEP_DROP_SPELLING_REGEX")
});

/// Other dice bots' rerolls: Roll20's and Avrae's reroll once (`ro1`,
/// `ro<2`), Avrae's reroll until it stops (`rr1`), and Roll20's `r` with a
/// comparison (`r<2`), at the start of the text, with what follows it
static REROLL_SPELLING_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(ro|rr|r)([<>]=?)?([0-9]+)(?:$|[^a-z0-9])")
        .expect("Failed to compile REROLL_SPELLING_REGEX")
});

/// `4d6 kh3` said "Invalid keep value in 'kh3'" and glued `4d6kh3` "Unable to
/// parse combined modifier": neither named the spelling this bot takes.
/// `2d6 ro1` (Great Weapon Fighting) said only "Unknown modifier: `ro1`".
fn other_bot_spelling_refusal(text: &str) -> Option<anyhow::Error> {
    if let Some((typed, advice)) = reroll_spelling_advice(text) {
        return Some(anyhow!("Unknown modifier: `{typed}`. {advice}"));
    }
    let captures = KEEP_DROP_SPELLING_REGEX.captures(text)?;
    let (word, count) = (&captures[1], &captures[2]);
    let typed = format!("{word}{count}");
    // `k0` is refused too: point to a count that rolls, written plainly (`kh03`)
    let count = match count.trim_start_matches('0') {
        "" => "1",
        digits => digits,
    };
    let advice = match word {
        "kh" => format!("Keep the highest dice with `k{count}`"),
        "dl" => format!("Drop the lowest dice with `d{count}`"),
        // Bare `dh` is the Dark Heresy word
        _ if captures[2].is_empty() => return None,
        // The pool isn't known here, so the example is one die more than the
        // count: `2d20 dh1` is the disadvantage roll `2d20 kl1`. Past the dice
        // cap no pool can keep a die, so the plain example stands
        _ => match count.parse::<u32>().ok().and_then(|n| n.checked_add(1)) {
            Some(pool) if (3..=MAX_DICE).contains(&pool) => format!(
                "Keep the lowest dice instead with `kl`: `{pool}d20 kl1` drops the {count} highest"
            ),
            _ => "Keep the lowest dice instead with `kl`: `2d20 kl1` drops the highest die"
                .to_string(),
        },
    };
    Some(anyhow!("Unknown modifier: `{typed}`. {advice}"))
}

/// Another bot's reroll as typed, and this bot's spelling of it. The bots
/// compare differently: Avrae's `<3` is below 3 (its Great Weapon Fighting is
/// `2d6ro<3`), Roll20's `<2` is 2 or lower. `rr` is Avrae's and bare `r` with a
/// comparison Roll20's, so each is read its own way; `ro` is both bots', so
/// both readings are offered rather than one that rolls the wrong faces.
/// `<=` and `>=` mean the same in both.
fn reroll_spelling_advice(text: &str) -> Option<(String, String)> {
    let captures = REROLL_SPELLING_REGEX.captures(text)?;
    let (word, comparison, number) = (
        &captures[1],
        captures.get(2).map_or("", |m| m.as_str()),
        &captures[3],
    );
    let faces = number.parse::<u32>().ok().filter(|n| *n >= 1)?;
    // This bot's rule and number for a set of faces, and the faces in words
    let at_most = |n: u32| (n >= 1).then(|| ("r", n, format!("{n} or lower")));
    let at_least = |n: u32| Some(("rg", n, format!("{n} or higher")));
    let below = || at_most(faces - 1);
    let above = || faces.checked_add(1).and_then(at_least);
    let inclusive = comparison.ends_with('=');
    let readings: Vec<(&str, u32, String)> = match (comparison.chars().next(), word) {
        // The bot's own `r2` takes no comparison
        (None, "r") => return None,
        // An exact face: `rx` rerolls only that face, and `r1` reads as well
        (None, _) if faces == 1 => vec![("r", 1, "1s".to_string())],
        (None, _) => vec![("rx", faces, format!("{faces}s"))],
        (Some('<'), _) if inclusive => vec![at_most(faces)?],
        (Some('>'), _) if inclusive => vec![at_least(faces)?],
        (Some('<'), "rr") => vec![below()?],
        (Some('>'), "rr") => vec![above()?],
        (Some('<'), "r") => vec![at_most(faces)?],
        (Some('>'), "r") => vec![at_least(faces)?],
        (Some('<'), _) => below().into_iter().chain(at_most(faces)).collect(),
        (Some('>'), _) => above().into_iter().chain(at_least(faces)).collect(),
        _ => return None,
    };
    let spell = |prefix: &str, (rule, n, _): &(&str, u32, String)| format!("{prefix}{rule}{n}");
    // A suggestion the parser would refuse as too big is no advice
    let rolls = |token: String| {
        parse_modifier_token(&token).is_ok_and(|modifier| oversized_threshold(&modifier).is_none())
    };
    let valid = readings
        .iter()
        .all(|reading| rolls(spell("", reading)) && rolls(spell("i", reading)));
    let [first, rest @ ..] = readings.as_slice() else {
        return None;
    };
    if !valid {
        return None;
    }
    let which = &first.2;
    let advice = match (word, rest) {
        ("ro", []) => format!("Reroll {which} once with `{}`", spell("", first)),
        ("ro", [second, ..]) => format!(
            "Reroll once with `{}` ({which}) or `{}` ({})",
            spell("", first),
            spell("", second),
            second.2
        ),
        ("rr", _) => format!(
            "Reroll {which} until none are left with `{}`",
            spell("i", first)
        ),
        // Roll20's `r` rerolls until the face stops coming up
        _ => format!(
            "Reroll {which} until none are left with `{}`, or once with `{}`",
            spell("i", first),
            spell("", first)
        ),
    };
    Some((format!("{word}{comparison}{number}"), advice))
}

/// Words whose own error says more than a comment hint would: a modifier
/// written without its number (`kl`, `favor`), a flag after the dice (`nr`),
/// or a game-system keyword (`sw`, `cs`, `aliens`).
const OWN_MESSAGE_WORDS: [&str; 26] = [
    "ir", "irg", "irx", "kl", "km", "tl", "rg", "rx", "adv", "dis", "favor", "ess", "esss",
    "aliens", "wwc", "ms", "msa", "msd", "cpr", "wit", "fudge", "sw", "lf", "cs", "nr", "ul",
];

/// Starts of a word that name what was meant (`advantage`, `mmex`, `wngdnt`).
/// Only stems no everyday word starts with: `sw`, `sil` and `dis` would catch
/// `sword`, `silver` and `disarm`.
const OWN_MESSAGE_STEMS: [&str; 4] = ["adv", "disadv", "mm", "wng"];

/// A word typed after the roll without `!` (`1d20 + 5 fire`, `+5 to hit`)
/// read as the modifier its first letter starts, and said "Invalid failure
/// value in 'fire'" or "Invalid target value in 'to'". It errors either way;
/// this says where a comment goes.
fn comment_word_refusal(part: &str) -> Option<anyhow::Error> {
    let is_word = part.len() >= 2 && part.bytes().all(|b| b.is_ascii_alphabetic());
    let has_own_message = OWN_MESSAGE_WORDS.contains(&part)
        || OWN_MESSAGE_STEMS.iter().any(|stem| part.starts_with(stem));
    (is_word && !has_own_message).then(|| {
        anyhow!("Unknown modifier: `{part}`. Write comments after `!`, like `1d20 + 5 ! to hit`")
    })
}

/// A threshold the roller compares against a die as an `i32`, when it doesn't
/// fit one. Narrowing wrapped it negative, so `4d10 t4294967295` counted every
/// die a success. Counts (`k`, `kl`, `km`, `d`, `adv`, `dis`) are used as
/// `usize`/`i64` and stay as they are. Exact rerolls (`rx`, `irx`) are left
/// out too: a wrapped value is negative, which no die shows, so they already
/// rerolled nothing, which is right for a face no die has.
fn oversized_threshold(modifier: &Modifier) -> Option<u32> {
    let (first, second) = match modifier {
        Modifier::Target(n)
        | Modifier::TargetLower(n)
        | Modifier::Failure(n)
        | Modifier::Botch(Some(n))
        | Modifier::Explode(Some(n))
        | Modifier::ExplodeIndefinite(Some(n))
        | Modifier::Implode(Some(n))
        | Modifier::Reroll(n)
        | Modifier::RerollIndefinite(n)
        | Modifier::RerollGreater(n)
        | Modifier::RerollGreaterIndefinite(n)
        | Modifier::WrathGlory(Some(n), ..) => (*n, None),
        Modifier::TargetWithDoubleSuccess(target, double)
        | Modifier::TargetLowerWithDoubleSuccess(target, double) => (*target, Some(*double)),
        _ => return None,
    };
    [Some(first), second]
        .into_iter()
        .flatten()
        .find(|&n| i32::try_from(n).is_err())
}

fn parse_modifier_token(part: &str) -> Result<Modifier> {
    // Reject standalone 'l' - it should only appear in d6l aliases
    if part == "l" {
        return Err(anyhow!(
            "Unknown modifier: `l`. D6 Legends is written with its dice count, like `5d6l`"
        ));
    }

    // Advantage/disadvantage before anything that could claim the 'd' or 'a'
    // prefix (drop, d6s, standalone dice expressions, alien)
    if let Some(stripped) = part.strip_prefix("adv") {
        return Ok(Modifier::Advantage(parse_advantage_level(stripped, part)?));
    }

    if let Some(stripped) = part.strip_prefix("dis") {
        return Ok(Modifier::Disadvantage(parse_advantage_level(
            stripped, part,
        )?));
    }

    // Essence20 skill dice must be matched before the single-character `e`
    // explode prefix would claim them.  `esss#` (specialization) first, since
    // `ess#` is a prefix of it.
    if let Some(stripped) = part.strip_prefix("esss") {
        return parse_essence20_rank(stripped, part, true);
    }

    if let Some(stripped) = part.strip_prefix("ess") {
        return parse_essence20_rank(stripped, part, false);
    }

    // Check for Alien RPG modifiers first
    if part == "alien" {
        return Ok(Modifier::Alien);
    }

    if let Some(stripped) = part.strip_prefix("aliens") {
        // A trailing `p` marks the stress dice of a pushed roll (`alien3s1p`
        // expands to `... aliens2p`), so the roll doesn't offer a second push
        let (digits, pushed) = match stripped.strip_suffix('p') {
            Some(digits) => (digits, true),
            None => (stripped, false),
        };
        let stress_level: u32 = digits
            .parse()
            .map_err(|_| anyhow!("Write stress dice in the Alien roll, like `alien4s2`"))?;

        if stress_level == 0 {
            return Err(anyhow!("Stress starts at 1, like `alien4s1`"));
        }
        if stress_level > 10 {
            return Err(anyhow!("Stress goes up to 10, like `alien4s10`"));
        }

        return Ok(Modifier::AlienStress {
            level: stress_level,
            pushed,
        });
    }

    // Forged in the Dark modifiers
    if part == "fitd" {
        return Ok(Modifier::ForgedDark);
    }

    if part == "fitd0" {
        return Ok(Modifier::ForgedDarkZero);
    }

    // System modifiers
    match part {
        "dh" => return Ok(Modifier::DarkHeresy),
        "dheart" => return Ok(Modifier::Daggerheart),
        "hsn" => return Ok(Modifier::HeroSystem(HeroSystemType::Normal)),
        "hsk" => return Ok(Modifier::HeroSystem(HeroSystemType::Killing)),
        "hsh" => return Ok(Modifier::HeroSystem(HeroSystemType::Hit)),
        "fudge" | "df" => return Ok(Modifier::Fudge),
        "gb" => return Ok(Modifier::Godbound(false)),
        "gbs" => return Ok(Modifier::Godbound(true)),
        "cpr" => return Ok(Modifier::CyberpunkRed),
        "cpd" => return Ok(Modifier::CyberpunkRedDamage),
        "wit" => return Ok(Modifier::Witcher),
        "bnw" => return Ok(Modifier::BraveNewWorld(0)),
        "mnm" => return Ok(Modifier::MutantsMasterminds),
        "c" => return Ok(Modifier::Cancel),
        "ww" => return Ok(Modifier::WildWords(None)),
        "plot" => return Ok(Modifier::PlotDie),
        "tdh" => return Ok(Modifier::DarkestHouse(false)),
        "tdhc" => return Ok(Modifier::DarkestHouse(true)),
        _ => {}
    }

    // Cypher System handling (cs1, cs3, cs10, etc.)
    if let Some(stripped) = part.strip_prefix("cs") {
        let level = stripped
            .parse()
            // Only dice before `cs` get here: the `cs 3` alias needs its digits.
            // `1d20 cs 3` reads `cs` with no level.
            .map_err(|_| anyhow!("Write the Cypher level right after `cs`, like `1d20 cs3`"))?;
        if !(1..=10).contains(&level) {
            return Err(anyhow!("A Cypher task level is 1 to 10, like `cs 3`"));
        }
        return Ok(Modifier::CypherSystem(level));
    }

    // Warhammer Fantasy 4e target: wfrp67. The alias folds difficulty modifiers
    // into this number, so a target above 100 is legitimate here even though a
    // bare Characteristic or Skill never is.
    if let Some(stripped) = part.strip_prefix("wfrp")
        && !stripped.is_empty()
        && stripped.chars().all(|c| c.is_ascii_digit())
    {
        let target: u32 = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "wfrp45"))?;
        if target > WFRP_MAX_TARGET {
            return Err(anyhow!("A WFRP target can be at most {WFRP_MAX_TARGET}"));
        }
        return Ok(Modifier::Wfrp(target));
    }

    if let Some(stripped) = part.strip_prefix("tbe")
        && !stripped.is_empty()
    {
        let (skill_text, expertise_text) = stripped
            .split_once('e')
            .map_or((stripped, None), |(skill, expertise)| {
                (skill, Some(expertise))
            });
        if !skill_text.chars().all(|c| c.is_ascii_digit())
            || expertise_text
                .is_some_and(|value| value.is_empty() || !value.chars().all(|c| c.is_ascii_digit()))
        {
            return Err(anyhow!(
                "Write a Broken Empires skill as a number, with any Expertise glued on: `tbe55` or `tbe55e2`"
            ));
        }

        let skill: u32 = skill_text
            .parse()
            .map_err(|_| anyhow!("Write a Broken Empires skill as a number, with any Expertise glued on: `tbe55` or `tbe55e2`"))?;
        if skill == 0 {
            return Err(anyhow!("A Broken Empires skill starts at 1, like `tbe55`"));
        }
        let expertise: u32 = expertise_text
            .unwrap_or("0")
            .parse()
            .map_err(|_| anyhow!("`{part}` has too big a number"))?;
        if expertise_text.is_some() && expertise == 0 {
            return Err(anyhow!("Expertise starts at 1, like `tbe55e2`"));
        }
        if expertise > i32::MAX as u32 {
            return Err(anyhow!("`{part}` has too big a number"));
        }
        return Ok(Modifier::BrokenEmpires(skill, expertise));
    }

    if let Some(stripped) = part.strip_prefix("favor") {
        let points: u32 = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "favor2"))?;
        if !(1..=3).contains(&points) {
            return Err(anyhow!(
                "Spend 1 to 3 Favor: `favor1`, `favor2` or `favor3`"
            ));
        }
        return Ok(Modifier::BrokenEmpiresFavor(points));
    }

    // Conan / 2d20 target number: tn12, tn12f3, tn12f3c19
    if let Some(captures) = TWO_D20_REGEX.captures(part) {
        return parse_two_d20_test(&captures);
    }

    // Conan skill roll handling (conan, conan1 through conan9)
    if part == "conan" {
        return Ok(Modifier::ConanSkill(2)); // Default 2d20
    }
    if let Some(stripped) = part.strip_prefix("conan")
        && let Ok(dice_count) = stripped.parse::<u32>()
    {
        if (1..=CONAN_MAX_POOL).contains(&dice_count) {
            return Ok(Modifier::ConanSkill(dice_count));
        } else {
            return Err(anyhow!(
                "A Conan roll uses 1 to {CONAN_MAX_POOL} d20s, like `conan4`"
            ));
        }
    }

    // Conan combat dice handling (cd, cd4, cd10, etc.)
    if part == "cd" {
        return Ok(Modifier::ConanCombat(1)); // Default 1d6
    }
    if let Some(stripped) = part.strip_prefix("cd")
        && let Ok(dice_count) = stripped.parse::<u32>()
    {
        if dice_count > 0 && dice_count <= 100 {
            // Reasonable limit
            return Ok(Modifier::ConanCombat(dice_count));
        } else {
            return Err(anyhow!("Roll 1 to 100 combat dice, like `cd4`"));
        }
    }

    if is_multi_sided_dice_expression(part) {
        // This is additional dice that should be added to the roll
        let dice_roll = parse_dice_expression_only(part)?;
        return Ok(Modifier::AddDice(dice_roll));
    }

    // Check for invalid characters before parsing numbers
    if part.contains(['+', '-', '*', '/']) {
        return Err(anyhow!("Unknown modifier: `{part}`"));
    }

    // Handle exploding dice
    if let Some(stripped) = part.strip_prefix("ie") {
        return Ok(Modifier::ExplodeIndefinite(parse_explode_threshold(
            stripped, part,
        )?));
    }

    if let Some(stripped) = part.strip_prefix('e') {
        return Ok(Modifier::Explode(parse_explode_threshold(stripped, part)?));
    }

    // Handle D6 System BEFORE drop modifier to avoid conflicts
    // D6 System handling (Handle BEFORE drop modifier since both start with 'd')
    // Pips (`d6s5+2`) never arrive here: the operator check above rejects a part
    // holding `+`/`-`, and tokenizing has already split them off as Add/Subtract.
    if let Some(stripped) = part.strip_prefix("d6s") {
        let count: u32 = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "d6s4"))?;
        // The roller rolls `count` dice in one go; uncapped, `d6s4294967295` hung a worker.
        if count > MAX_DICE {
            return Err(anyhow!("Roll at most {MAX_DICE} dice at once"));
        }

        return Ok(Modifier::D6System(count));
    }

    // Handle drop modifier (AFTER D6 System to avoid conflicts)
    if let Some(stripped) = part.strip_prefix('d') {
        // Make sure this isn't a D6 System expression that somehow got through
        if stripped.starts_with("6s") {
            return Err(anyhow!(
                "D6 System expressions should be handled earlier: {}",
                part
            ));
        }

        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "d1"))?;
        if num == 0 {
            return Err(must_be_positive(part, "d1"));
        }
        return Ok(Modifier::Drop(num));
    }

    // Check indefinite reroll greater (irg) BEFORE regular reroll greater (rg)
    if let Some(stripped) = part.strip_prefix("irg") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "irg5"))?;
        if num == 0 {
            return Err(must_be_positive(part, "irg5"));
        }
        return Ok(Modifier::RerollGreaterIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix("rg") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "rg5"))?;
        if num == 0 {
            return Err(must_be_positive(part, "rg5"));
        }
        return Ok(Modifier::RerollGreater(num));
    }

    // Exact rerolls (irx, rx) BEFORE `ir` and `r`, which would reject the `x`
    if let Some(stripped) = part.strip_prefix("irx") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "irx6"))?;
        if num == 0 {
            return Err(must_be_positive(part, "irx6"));
        }
        return Ok(Modifier::RerollExactIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix("rx") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "rx6"))?;
        if num == 0 {
            return Err(must_be_positive(part, "rx6"));
        }
        return Ok(Modifier::RerollExact(num));
    }

    // Continue with other modifiers...
    if let Some(stripped) = part.strip_prefix("ir") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "ir1"))?;
        if num == 0 {
            return Err(must_be_positive(part, "ir1"));
        }
        return Ok(Modifier::RerollIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix('r') {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "r1"))?;
        if num == 0 {
            return Err(must_be_positive(part, "r1"));
        }
        return Ok(Modifier::Reroll(num));
    }

    // Imploding dice - MUST stay after `ie`, `irg`, `irx` and `ir`, which all start
    // with the same 'i' prefix and would otherwise be claimed here.
    if let Some(stripped) = part.strip_prefix('i') {
        let num = if stripped.is_empty() {
            None
        } else {
            Some(
                stripped
                    .parse()
                    .map_err(|_| unreadable_number(part, "i1"))?,
            )
        };
        if let Some(val) = num
            && val == 0
        {
            return Err(must_be_positive(part, "i1"));
        }
        return Ok(Modifier::Implode(num));
    }

    if let Some(stripped) = part.strip_prefix("km") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "km2"))?;
        if num == 0 {
            return Err(must_be_positive(part, "km2"));
        }
        return Ok(Modifier::KeepMiddle(num));
    }

    if let Some(stripped) = part.strip_prefix("kl") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "kl2"))?;
        if num == 0 {
            return Err(must_be_positive(part, "kl2"));
        }
        return Ok(Modifier::KeepLow(num));
    }

    if let Some(stripped) = part.strip_prefix('k') {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "k3"))?;
        if num == 0 {
            return Err(must_be_positive(part, "k3"));
        }
        return Ok(Modifier::KeepHigh(num));
    }

    // Target with doubles t{num}ds{num} must be checked BEFORE other targets
    if let Some(captures) = TARGET_DS_SIDES_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| unreadable_number(part, "t7ds10"))?;
        let double_value = captures[2]
            .parse()
            .map_err(|_| unreadable_number(part, "t7ds10"))?;

        // Validation for new syntax only
        if target == 0 {
            return Err(anyhow!("A target must be 1 or more, like `t7ds10`"));
        }
        if double_value == 0 {
            return Err(anyhow!("A double success must be 1 or more, like `t7ds10`"));
        }
        if double_value < target {
            return Err(anyhow!(
                "A double success can't be lower than the target: use `t{target}ds{target}` or higher"
            ));
        }

        return Ok(Modifier::TargetWithDoubleSuccess(target, double_value));
    }

    // Check for t{target}ds pattern (default double success = target)
    if let Some(captures) = TARGET_DS_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| unreadable_number(part, "t7ds10"))?;

        // Validation
        if target == 0 {
            return Err(anyhow!("A target must be 1 or more, like `t7ds10`"));
        }

        // Default: double success value = target value
        return Ok(Modifier::TargetWithDoubleSuccess(target, target));
    }

    // Parse target lower with double success (explicit)
    if let Some(captures) = TARGET_LOWER_DS_SIDES_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| unreadable_number(part, "tl6ds1"))?;
        let double_value = captures[2]
            .parse()
            .map_err(|_| unreadable_number(part, "tl6ds1"))?;

        // Validation
        if target == 0 {
            return Err(must_be_positive(part, "tl6"));
        }
        if double_value == 0 {
            return Err(anyhow!("A double success must be 1 or more, like `tl6ds1`"));
        }
        if double_value > target {
            return Err(anyhow!(
                "With `tl{target}`, a double success can't be above {target}; use `tl{target}ds{target}` or lower"
            ));
        }

        return Ok(Modifier::TargetLowerWithDoubleSuccess(target, double_value));
    }

    // Parse target lower with double success (default)
    if let Some(captures) = TARGET_LOWER_DS_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| unreadable_number(part, "tl6ds1"))?;

        // Validation
        if target == 0 {
            return Err(must_be_positive(part, "tl6"));
        }

        // Default: double success value = target value
        return Ok(Modifier::TargetLowerWithDoubleSuccess(target, target));
    }

    // Target Lower (tl) must be checked BEFORE Target (t) to avoid conflicts
    if let Some(stripped) = part.strip_prefix("tl") {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "tl6"))?;
        if num == 0 {
            return Err(must_be_positive(part, "tl6"));
        }
        return Ok(Modifier::TargetLower(num));
    }

    if let Some(stripped) = part.strip_prefix('t') {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "t7"))?;
        if num == 0 {
            return Err(must_be_positive(part, "t7"));
        }
        return Ok(Modifier::Target(num));
    }

    if let Some(stripped) = part.strip_prefix('f') {
        let num = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "f1"))?;
        // `f0` counted no die, so the roll quietly showed 0 failures
        if num == 0 {
            return Err(must_be_positive(part, "f1"));
        }
        return Ok(Modifier::Failure(num));
    }

    if let Some(stripped) = part.strip_prefix('b') {
        let num = if stripped.is_empty() {
            None
        } else {
            Some(
                stripped
                    .parse()
                    .map_err(|_| unreadable_number(part, "b1"))?,
            )
        };
        // `b0` counted no die, so the roll quietly showed 0 botches
        if num == Some(0) {
            return Err(must_be_positive(part, "b1"));
        }
        return Ok(Modifier::Botch(num));
    }

    // Wrath & Glory handling
    if let Some(stripped) = part.strip_prefix("wng") {
        if stripped.is_empty() {
            return Ok(Modifier::WrathGlory(None, false, 1)); // Default 1 wrath die
        }

        // Wrath dice count (`w2`), then difficulty (`dn3`) and total mode (`t`).
        // The count was read char by char and dropped whatever single character
        // followed it, so `wngw1t` lost its `t` and `wngw1x` passed as `w1`.
        let mut remaining = stripped;
        let mut wrath_count = 1u32;
        if let Some(w_stripped) = remaining.strip_prefix('w') {
            let digits = w_stripped.bytes().take_while(u8::is_ascii_digit).count();
            let (count_str, rest) = w_stripped.split_at(digits);
            remaining = rest;
            if !count_str.is_empty() {
                wrath_count = count_str
                    .parse()
                    .map_err(|_| anyhow!("Use 0 to 5 Wrath dice, like `wng w2 4d6`"))?;
            }
        }

        let (difficulty, use_total) = parse_wrath_glory_mode(remaining)
            .ok_or_else(|| anyhow!("Write Wrath & Glory like `wng w2 dn3 4d6`"))?;

        // 0 for rolls without a Wrath Die: damage, Determination and
        // Initiative ("This roll does not include a Wrath Die", p.178).
        if wrath_count > 5 {
            return Err(anyhow!("Use 0 to 5 Wrath dice, like `wng w2 4d6`"));
        }
        return Ok(Modifier::WrathGlory(difficulty, use_total, wrath_count));
    }

    // Savage Worlds handling (AFTER D6 System but before other modifiers)
    if let Some(stripped) = part.strip_prefix("sw") {
        let sides = stripped.parse().map_err(|_| {
            anyhow!("Savage Worlds trait dice are `sw4`, `sw6`, `sw8`, `sw10` and `sw12`")
        })?;
        if !(4..=12).contains(&sides) || sides % 2 != 0 {
            return Err(anyhow!(
                "Savage Worlds trait dice are `sw4`, `sw6`, `sw8`, `sw10` and `sw12`"
            ));
        }
        return Ok(Modifier::SavageWorlds(sides));
    }

    // Shadowrun handling
    if let Some(stripped) = part.strip_prefix("shadowrun") {
        let dice_count = stripped
            .parse()
            .map_err(|_| unreadable_number(part, "sr6"))?;
        if dice_count == 0 {
            return Err(anyhow!("A Shadowrun pool needs at least 1 die, like `sr6`"));
        }
        return Ok(Modifier::Shadowrun(dice_count));
    }

    // Wild Words RPG cutting mechanics
    if let Some(stripped) = part.strip_prefix("wwc") {
        let cut_count: u32 = stripped
            .parse()
            .map_err(|_| anyhow!("Write the cut as a number, like `ww4c2`"))?;

        if cut_count == 0 {
            return Err(anyhow!("Cut at least 1 die, like `ww4c1`"));
        }

        return Ok(Modifier::WildWords(Some(cut_count)));
    }

    if let Ok(num) = part.parse::<i32>() {
        return Ok(Modifier::Add(num));
    }

    // Marvel Multiverse handling
    if part == "mm" {
        return Ok(Modifier::MarvelMultiverse(0, 0));
    }

    if let Some(stripped) = part.strip_prefix("mme") {
        let edges = parse_marvel_count(stripped, "edges")?;
        return Ok(Modifier::MarvelMultiverse(edges, 0));
    }

    if let Some(stripped) = part.strip_prefix("mmt") {
        let troubles = parse_marvel_count(stripped, "troubles")?;
        return Ok(Modifier::MarvelMultiverse(0, troubles));
    }

    if let Some(stripped) = part.strip_prefix("sil") {
        if stripped.is_empty() {
            return Ok(Modifier::Silhouette(1));
        } else {
            let dice_count = stripped
                .parse()
                .map_err(|_| unreadable_number(part, "sil3"))?;
            if dice_count == 0 || dice_count > 10 {
                return Err(anyhow!("Silhouette rolls 1 to 10 dice, like `sil3`"));
            }
            return Ok(Modifier::Silhouette(dice_count));
        }
    }

    // Mothership RPG handling
    if part == "ms" {
        return Ok(Modifier::Mothership(None, false));
    }
    // `msa`/`msd` are what `+ms`/`-ms` expand to: a letter, since a trailing
    // `+`/`-` would read as an operator
    if part == "msa" {
        return Ok(Modifier::Mothership(None, true));
    }
    if part == "msd" {
        return Ok(Modifier::Mothership(None, false));
    }

    // Mothership with stat value
    if let Some(stripped) = part.strip_prefix("ms") {
        if let Some(stat_str) = stripped.strip_suffix('a') {
            return Ok(Modifier::Mothership(
                Some(parse_mothership_stat(stat_str, part)?),
                true,
            ));
        } else if let Some(stat_str) = stripped.strip_suffix('d') {
            return Ok(Modifier::Mothership(
                Some(parse_mothership_stat(stat_str, part)?),
                false,
            ));
        } else if !stripped.is_empty() {
            // Just a stat value
            return Ok(Modifier::Mothership(
                Some(parse_mothership_stat(stripped, part)?),
                false,
            ));
        }
    }

    // VTM5 - Vampire: The Masquerade 5th Edition
    if let Some(stripped) = part.strip_prefix("vtm5p") {
        // Parse pattern like "vtm5p7h2" (pool=7, hunger=2)
        if let Some(h_pos) = stripped.find('h') {
            let pool_str = &stripped[..h_pos];
            let hunger_str = &stripped[h_pos + 1..];

            let pool_size = pool_str.parse::<u32>().map_err(|_| {
                anyhow!("Write a Vampire roll as its pool and Hunger dice, like `vtm7h2`")
            })?;
            let hunger_dice = hunger_str.parse::<u32>().map_err(|_| {
                anyhow!("Write a Vampire roll as its pool and Hunger dice, like `vtm7h2`")
            })?;

            // Validate ranges
            if pool_size == 0 || pool_size > 30 {
                return Err(anyhow!("A Vampire pool is 1 to 30 dice, like `vtm7h2`"));
            }
            if hunger_dice > pool_size {
                return Err(anyhow!(
                    "VTM5 hunger dice ({}) cannot exceed pool size ({})",
                    hunger_dice,
                    pool_size
                ));
            }
            if hunger_dice > 5 {
                return Err(anyhow!("Use 0 to 5 Hunger dice, like `vtm7h2`"));
            }

            return Ok(Modifier::VampireMasquerade5(pool_size, hunger_dice));
        }
    }

    // Lasers & Feelings handling (lf2, lf2l, lf2f, etc.)
    if let Some(stripped) = part.strip_prefix("lf") {
        // Parse target and optional type (lf4l, lf4f, lf4)
        let chars: Vec<char> = stripped.chars().collect();

        if chars.is_empty() {
            return Err(anyhow!(
                "Write a Lasers & Feelings roll as dice and your number from 2 to 5, like `2lf4`"
            ));
        }

        // Find where the number ends and type begins
        let mut number_end = 0;
        for (i, ch) in chars.iter().enumerate() {
            if ch.is_ascii_digit() {
                number_end = i + 1;
            } else {
                break;
            }
        }

        if number_end == 0 {
            return Err(anyhow!(
                "Write a Lasers & Feelings roll as dice and your number from 2 to 5, like `2lf4`"
            ));
        }

        let target_str: String = chars[..number_end].iter().collect();
        let type_str: String = chars[number_end..].iter().collect();

        let target = target_str.parse().map_err(|_| {
            anyhow!(
                "Write a Lasers & Feelings roll as dice and your number from 2 to 5, like `2lf4`"
            )
        })?;

        // Validate target number (2-5 as per L&F rules)
        if !(2..=5).contains(&target) {
            return Err(anyhow!(
                "Write a Lasers & Feelings roll as dice and your number from 2 to 5, like `2lf4`"
            ));
        }

        // Determine roll type
        let roll_type = match type_str.as_str() {
            "l" => LaserFeelingsType::Lasers,
            "f" => LaserFeelingsType::Feelings,
            // A bare `2lf4` rolls as Lasers, as roll_syntax.md documents
            "" => LaserFeelingsType::Lasers,
            _ => {
                return Err(anyhow!(
                    "End a Lasers & Feelings roll with `l` for Lasers or `f` for Feelings, like `2lf4f`"
                ));
            }
        };

        // The roller takes the dice count from the roll itself; the first field is unused
        return Ok(Modifier::LaserFeelings(0, target, roll_type));
    }

    // Wild Words RPG parsing
    if part == "ww" {
        return Ok(Modifier::WildWords(None));
    }

    if let Some(cut_match) = WWC_REGEX.captures(part) {
        let cut_count: u32 = cut_match[1]
            .parse()
            .map_err(|_| anyhow!("Write the cut as a number, like `ww4c2`"))?;

        if cut_count == 0 {
            return Err(anyhow!("Cut at least 1 die, like `ww4c1`"));
        }

        return Ok(Modifier::WildWords(Some(cut_count)));
    }

    if ROLL_FLAGS.contains(&part) {
        return Err(anyhow!(
            "Flags go at the start of the roll, like `{part} 1d20`"
        ));
    }
    if part.starts_with('(') {
        return Err(anyhow!(
            "Put a label at the start of the roll, like `(Attack) 1d20`"
        ));
    }
    if super::aliases::expand_alias(part).is_some() {
        return Err(anyhow!(
            "`{part}` rolls its own dice: write it alone, or split rolls with `;`"
        ));
    }
    Err(anyhow!("Unknown modifier: `{part}`"))
}

fn is_dice_expression(input: &str) -> bool {
    // Basic dice patterns, `d10` and `d%` included (the count is optional)
    if DICE_ONLY_REGEX.is_match(input) {
        return true;
    }

    // Check for advantage/disadvantage patterns
    if input == "+d20" || input == "-d20" || input == "+d%" || input == "-d%" {
        return true;
    }

    false
}

// `d10` needs no rewrite to `1d10`: parse_dice_term treats a missing count as 1.
fn parse_dice_expression_only(input: &str) -> Result<DiceRoll> {
    let (count, sides) = parse_dice_term(input)?;
    Ok(DiceRoll {
        count,
        sides,
        ..create_default_dice_roll()
    })
}

static MULTI_DIGIT_COUNT_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]{2,})d([0-9]+)$").expect("Failed to compile MULTI_DIGIT_COUNT_DICE_REGEX")
});

static MULTI_DIGIT_SIDES_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9])d([0-9]{2,})$").expect("Failed to compile MULTI_DIGIT_SIDES_DICE_REGEX")
});

static COMMON_DIE_SIZE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([0-9]+)d([46]|8|10|12|20|100)$")
        .expect("Failed to compile COMMON_DIE_SIZE_REGEX")
});

fn is_multi_sided_dice_expression(part: &str) -> bool {
    // Only detect dice expressions that are clearly additional dice, not modifiers

    // Pattern 1: Multi-digit count + d + sides (like "3d6", "2d10", "10d6")
    // 2+ digit count is clearly dice, not a drop modifier
    if MULTI_DIGIT_COUNT_DICE_REGEX.is_match(part) {
        return true;
    }

    // Pattern 2: Single digit count + d + multi-digit sides (like "1d20", "3d100")
    // Multi-digit sides is clearly dice, not a drop modifier
    if MULTI_DIGIT_SIDES_DICE_REGEX.is_match(part) {
        return true;
    }

    // Pattern 3: Common multi-die patterns that aren't drop modifiers
    if let Some(caps) = COMMON_DIE_SIZE_REGEX.captures(part)
        && let (Ok(count), Ok(sides)) = (caps[1].parse::<u32>(), caps[2].parse::<u32>())
    {
        // If count > 1, it's clearly additional dice, not a drop modifier
        if count > 1 {
            return true;
        }
        // For count=1, check sides - d4, d6, d8, d10, d12, d20, d100 are likely dice
        // Exclude d1, d2, d3 which are likely drop modifiers
        if sides >= 4 {
            return true;
        }
    }

    // Pattern 4: Percentile dice (d% patterns). Anything else is not a dice
    // expression - let normal modifier parsing handle it
    part.ends_with("d%")
}

/// Patterns for dice expressions that stand alone rather than being combined
/// modifiers. Order is not significant here — the check is a plain "any match".
static STANDALONE_DICE_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^[0-9]*d[0-9]+$", // Basic dice like "3d6", "d20", "1d4"
        r"^[0-9]*d%$",      // Percentile dice like "d%", "2d%"
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("Failed to compile STANDALONE_DICE_PATTERNS entry"))
    .collect()
});

fn is_standalone_dice_expression(input: &str) -> bool {
    // Check for patterns that represent standalone dice expressions
    // These should NOT be treated as combined modifiers
    STANDALONE_DICE_PATTERNS
        .iter()
        .any(|regex| regex.is_match(input))
}

fn create_roll_set_with_metadata(
    captures: &regex::Captures,
    metadata: Option<&DiceRoll>,
) -> Result<Vec<DiceRoll>> {
    let count: u32 = captures[1]
        .parse()
        .map_err(|_| anyhow!("Roll 2 to 20 sets, like `3 1d20`"))?;

    // VALIDATION: Centralized in one place
    if !(2..=20).contains(&count) {
        return Err(anyhow!("Roll 2 to 20 sets, like `3 1d20`"));
    }

    // Parse the dice expression
    let mut dice = parse_single_dice_expression(&expand_roll_set_expression(&captures[2]))?;

    // Transfer metadata if provided (for flag support)
    if let Some(meta) = metadata {
        transfer_dice_metadata(meta, &mut dice);
    }

    Ok(build_roll_set(&dice, count))
}
