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
    CONAN_MAX_FOCUS, CONAN_MAX_POOL, DiceRoll, ESSENCE20_RANKS, HeroSystemType, LaserFeelingsType,
    MAX_DICE, MOTHERSHIP_MAX_TARGET, Modifier, WFRP_MAX_TARGET,
};
use anyhow::{Result, anyhow};
use once_cell::sync::Lazy;
use regex::Regex;

const MAX_INPUT_LENGTH: usize = 1000;
const MAX_SIDES: u32 = 1000;

// Every pattern is compiled once, on first use. Never compile one per call:
// see the regex note in AGENTS.md.
static SET_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d+)\s+(.+)$").expect("Failed to compile SET_REGEX"));

static DICE_ONLY_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d+)?d(\d+|%)$").expect("Failed to compile DICE_ONLY_REGEX"));

static LABEL_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^\(([^)]*)\)\s*").expect("Failed to compile LABEL_REGEX"));

static COMMENT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"!\s*(.*)$").expect("Failed to compile COMMENT_REGEX"));

// An advantage/disadvantage alias with one trailing number: `+d20+5`, `-d% * 2`
static ADV_WITH_SIMPLE_MOD_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^([+-])d(\d+|%)\s*([+\-*/])\s*(\d+)$")
        .expect("Failed to compile ADV_WITH_SIMPLE_MOD_REGEX")
});

static NUMBER_DIV_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^\d+\s*/\s*(d\d+.*|d%.*|\d*d\d+.*)$")
        .expect("Failed to compile NUMBER_DIV_DICE_REGEX")
});

static STANDARD_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d*d\d+|d%|\d*d%)").expect("Failed to compile STANDARD_DICE_REGEX")
});

static ADVANTAGE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^[+-]d(\d+|%)").expect("Failed to compile ADVANTAGE_REGEX"));

static WHITESPACE_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"\s+").expect("Failed to compile WHITESPACE_REGEX"));

/// `+ -5` or `- -5`: an operator followed by a negative number, as a modifier
/// copied off a character sheet reads (see [`fold_negative_operands`]).
// Numbers and an operator, then an advantage roll with nothing or only math
// after it (`5 + +d20`, `5++d20+1`, `10 - 2 - -d8`). A modifier after it
// (`5 + +d20 kl1`) is left to be refused, as `+d20 kl1` is.
static LEADING_ADVANTAGE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d+(?:\s*[-+*/]\s*\d+)*\s*[-+*/]\s*)([+-])d(\d+)(\s*(?:[-+*/].*)?)$")
        .expect("Failed to compile LEADING_ADVANTAGE_REGEX")
});

static NEGATIVE_OPERAND_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"([+-])(\s*)-\s*(\d)").expect("Failed to compile NEGATIVE_OPERAND_REGEX")
});

/// Internal operator token for `number / dice`, emitted by the tokenizer ahead of
/// the number. It contains a space so no whitespace-split user token can equal it.
const NUMBER_DIVIDED_BY_ROLL_OP: &str = "÷ roll";

// Two or more numbers and their operators glued in front of the dice, with no
// space anywhere: `20/2/2d1`, `10/0+1d1+2`
static GLUED_LEADING_NUMBERS_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d+(?:[-+*/]\d+)+)([-+*/])(\d*d[^ ]*)$")
        .expect("Failed to compile GLUED_LEADING_NUMBERS_REGEX")
});

static OPERATOR_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"[-+*/]").expect("Failed to compile OPERATOR_REGEX"));

static NUMBER_OP_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d+)\s*([+\-*/])\s+(d\d+.*|d%.*|\d*d\d+.*)$")
        .expect("Failed to compile NUMBER_OP_DICE_REGEX")
});

static DICE_WITH_REMAINDER_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d*d\d+|d%|d\d+)(.*)$").expect("Failed to compile DICE_WITH_REMAINDER_REGEX")
});

static NUMBER_SLASH_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d+)/(\S+)(.*)$").expect("Failed to compile NUMBER_SLASH_DICE_REGEX")
});

static BASIC_DICE_SPLIT_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^(\d*d\d+)(.*)$").expect("Failed to compile BASIC_DICE_SPLIT_REGEX"));

static TARGET_DS_SIDES_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^t(\d+)ds(\d+)$").expect("Failed to compile TARGET_DS_SIDES_REGEX"));

static TARGET_DS_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^t(\d+)ds$").expect("Failed to compile TARGET_DS_REGEX"));

static TARGET_LOWER_DS_SIDES_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tl(\d+)ds(\d+)$").expect("Failed to compile TARGET_LOWER_DS_SIDES_REGEX")
});

static TARGET_LOWER_DS_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^tl(\d+)ds$").expect("Failed to compile TARGET_LOWER_DS_REGEX"));

/// `tn12`, `tn12f3`, `tn12f3c19` - Conan / 2d20 target number, Focus and
/// Complication range. Matched as one whole token, the way `tl6ds5` is, so the
/// `f` and `c` inside it can never be mistaken for the `f#` failure or `c`
/// cancel modifiers.
static TWO_D20_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^tn(\d+)(?:f(\d+))?(?:c(\d+))?$").expect("Failed to compile TWO_D20_REGEX")
});

static WWC_REGEX: Lazy<Regex> =
    Lazy::new(|| Regex::new(r"^wwc(\d+)$").expect("Failed to compile WWC_REGEX"));

/// Dice-with-modifier shapes checked by `is_valid_dice_expression`.
/// Order is not significant — the check is a plain "any match".
static DICE_WITH_MODIFIERS_PATTERNS: Lazy<Vec<Regex>> = Lazy::new(|| {
    [
        r"^\d*d\d+\s+[kdie]+\d*.*$",    // "4d6 k3", "2d6 e6", "1d20 d1"
        r"^\d*d\d+\s*[+\-*/]\s*\d+.*$", // "4d6 + 3", "2d6 - 1", "1d20 * 2"
        r"^\d*d%\s+[kdie]+\d*.*$",      // "d% k1", "2d% e6"
        r"^\d*d%\s*[+\-*/]\s*\d+.*$",   // "d% + 10", "2d% - 5"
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

    let threshold: u32 = stripped
        .parse()
        .map_err(|_| anyhow!("Invalid explode value in '{}'", part))?;
    if threshold == 0 {
        return Err(anyhow!("Cannot explode on 0"));
    }
    Ok(Some(threshold))
}

/// Parse and range-check a Mothership stat value (`ms45`, `ms45a`, `ms45d`).
fn parse_mothership_stat(stat_str: &str, part: &str) -> Result<u32> {
    let stat: u32 = stat_str
        .parse()
        .map_err(|_| anyhow!("Invalid Mothership stat value in '{}'", part))?;
    if !(1..=MOTHERSHIP_MAX_TARGET).contains(&stat) {
        return Err(anyhow!(
            "Mothership target must be 1-{MOTHERSHIP_MAX_TARGET}, got {stat}"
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
        return Err(anyhow!(
            "Use one roll set count, like `{} {}`",
            &captures[1],
            &inner[2]
        ));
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
        return Err(anyhow!("Set count must be between 2 and 20"));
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
    let mut rolls = parse_rolls(input)?;
    for roll in &mut rolls {
        place_cancel_after_counts(roll);
    }
    for roll in &rolls {
        validate_number_divided_by_roll(roll)?;
        validate_dice_math_on_success_pool(roll)?;
        validate_single_use_modifiers(roll)?;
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
    /// Keep, drop, explode, reroll and success-counting modifiers
    ignores_dice_rules: bool,
    /// `+ 1d6`-style dice operands, by operator
    ignores_operand: fn(&DiceRoll, &Modifier) -> bool,
    /// Numbers: `+ 2`, `* 2`
    ignores_number: fn(&DiceRoll, &Modifier) -> bool,
    /// Said when a number is refused
    number_advice: &'static str,
    /// What it says when added dice are refused, in place of "can't take
    /// added dice"
    operand_refusal: Option<&'static str>,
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
        ignores_dice_rules: true,
        ignores_operand: nothing,
        ignores_number: nothing,
        number_advice: "",
        operand_refusal: None,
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
            ignores_dice_rules: false,
            ..rules(
                "Shadowrun",
                "sr6",
                |roll, modifier| matches!(modifier, Modifier::Shadowrun(n) if roll.count == *n),
            )
        },
        // Righteous Fury is the die exploding on its maximum, which the alias
        // writes for any dice (`dh 1d5` is `1d5 ie5 dh`): raw `4d6 dh`, with no
        // explosion, was plain dice.
        Modifier::DarkHeresy => SystemRoll {
            ignores_dice_rules: false,
            ..rules("Dark Heresy", "dh 2d10", |roll, _| {
                roll.modifiers.iter().any(
                    |m| matches!(m, Modifier::ExplodeIndefinite(Some(on)) if *on == roll.sides),
                )
            })
        },
        Modifier::VampireMasquerade5(..) => SystemRoll {
            // Explosions and rerolls change the dice it counts; it counts them itself
            ignores_dice_rules: false,
            ..rules("Vampire", "vtm7h2", any_dice)
        },
        Modifier::Fudge => SystemRoll {
            ignores_dice_rules: false,
            ignores_operand: everything,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`4df + 2`)",
            ..rules("Fudge", "4df", any_dice)
        },
        Modifier::PlotDie => SystemRoll {
            ignores_dice_rules: false,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`3dp + 2`)",
            ..rules("Plot dice", "3dp", any_dice)
        },
        Modifier::Witcher => SystemRoll {
            ignores_dice_rules: false,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`wit + 2`)",
            ..rules("Witcher", "wit", any_dice)
        },
        Modifier::CyberpunkRed => SystemRoll {
            ignores_dice_rules: false,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`cpr + 2`)",
            ..rules("Cyberpunk Red", "cpr", any_dice)
        },
        Modifier::Essence20(..) => SystemRoll {
            ignores_dice_rules: false,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`ess1d8 + 2`)",
            ..rules("Essence20", "ess1d8", any_dice)
        },
        Modifier::DarkestHouse(_) => SystemRoll {
            ignores_dice_rules: false,
            ignores_number: scaling,
            number_advice: "; write the roll first, then add or subtract (`tdh4 + 2`)",
            ..rules("The Darkest House", "tdh4", any_dice)
        },
        _ => return None,
    })
}

/// VtM counts its own successes from its pool and Hunger dice; keep, drop and
/// targets did nothing. Explosions and rerolls do change the dice it counts.
fn vtm_ignores(modifier: &Modifier) -> bool {
    matches!(
        modifier,
        Modifier::KeepHigh(_) | Modifier::KeepLow(_) | Modifier::KeepMiddle(_) | Modifier::Drop(_)
    ) || is_success_rule(modifier)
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
    matches!(
        modifier,
        Modifier::AddDice(_)
            | Modifier::SubtractDice(_)
            | Modifier::MultiplyDice(_)
            | Modifier::DivideDice(_)
    )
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
            return Err(anyhow!(
                "{} rolls its own dice: write `{}` without dice in front",
                system.name,
                system.alias
            ));
        }
    }
    for (system_modifier, system) in &systems {
        let SystemRoll { name, alias, .. } = system;
        for other in &roll.modifiers {
            let vtm = matches!(system_modifier, Modifier::VampireMasquerade5(..));
            if is_dice_operand(other) && (system.ignores_operand)(roll, other) {
                return Err(match system.operand_refusal {
                    Some(refusal) => anyhow!("{name} rolls (`{alias}`) {refusal}"),
                    None => anyhow!("{name} rolls (`{alias}`) can't take added dice"),
                });
            }
            let refused = if is_number(other) {
                (system.ignores_number)(roll, other).then_some("this math")
            } else if (system.ignores_dice_rules && is_dice_rule(other))
                || (vtm && vtm_ignores(other))
            {
                Some("keep, drop, explode, reroll or success-counting modifiers")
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
    roll.modifiers.iter().filter_map(|m| match m {
        Modifier::AddDice(operand)
        | Modifier::SubtractDice(operand)
        | Modifier::MultiplyDice(operand)
        | Modifier::DivideDice(operand) => Some(operand),
        _ => None,
    })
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
            "Conan reads added dice as rolled; implode, target and failure modifiers on them \
             don't apply"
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
            "Cancel (`c`) cancels the 1s a failure count finds; add one, like `4d10 t8 f1 c`"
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
            "Math between two counts (`t#`, `f#`, `b#`) applies to neither; write it before \
             the first to change each die, or after the last to change the count"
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
            "A failure count (`f#`) takes no math after it or in front of the dice; \
             math before it applies to each die (`4d10 + 1 f1`), or add a target (`t#`)"
        ));
    }
    if let Some(botch) = position(|m| matches!(m, Modifier::Botch(_)))
        && numbers.iter().any(|&i| i < botch)
        && numbers.iter().any(|&i| i > botch)
    {
        return Err(anyhow!(
            "Math before `b#` applies to each die, so math after it can't be added too; \
             use one or the other, or add a target (`t#`)"
        ));
    }
    Ok(())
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
            "`{first}` and `{other}` don't combine on one roll; roll them separately, like \
             `1d20 cs4; 4d6 ww`"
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
            "Dice can only be added to a success-counting roll (`+ 1d{}` adds a die to the \
             pool); use a number with `-`, `*` or `/`",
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
        "A number divided by dice (like `100/2d6`) only works on a plain dice roll, \
         not with success counting or a game system"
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
            "Input too long: {length} characters (max {MAX_INPUT_LENGTH})"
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
        return Ok(vec![parse_single_dice_expression(&expanded)?]);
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
/// operator (`+ 6`) is arithmetic, not an alias.
fn alias_before_math(expr: &str) -> Option<&str> {
    let op = expr.find(['+', '-', '*', '/']).filter(|&op| op > 0)?;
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
        return Err(anyhow!("Maximum of 4 separate rolls allowed"));
    }

    let mut results = Vec::with_capacity(parts.len());
    for part in parts {
        let part = part.trim();
        let mut sub_results = parse_dice_string(part)?;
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

    if let Some(refusal) = super::aliases::alias_refusal(remaining) {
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
        let mut expanded_dice = parse_single_dice_expression(&expanded)?;
        // Transfer flags and metadata
        transfer_dice_metadata(&dice, &mut expanded_dice);
        return Ok(expanded_dice);
    }

    // Parse the expression into parts
    let parts = parse_expression_to_parts(remaining)?;

    if parts.is_empty() {
        return Err(anyhow!("No dice expression found"));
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

        if let Some(dice_idx) = dice_index {
            // An advantage token still here has a modifier after it: math alone
            // was written out first (expand_leading_advantage). Refused as bare
            // `+d20 kl1` is; it rolled with the modifier ignored. Percentile
            // advantage is refused in every spelling, since its expansion
            // multiplies the tens die and would multiply the number too.
            if let Some(sign) = parts[dice_idx].get(..1).filter(|s| *s == "+" || *s == "-") {
                if parts[dice_idx].ends_with('%') {
                    let mut before_dice = parts[..dice_idx].to_vec();
                    before_dice.push(sign.to_string());
                    return Err(unexpected_before_dice(&before_dice));
                }
                let modifiers: Vec<&str> = parts[dice_idx + 1..]
                    .iter()
                    .map(String::as_str)
                    .take_while(|part| !matches!(*part, "+" | "-" | "*" | "/"))
                    .collect();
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
            if dice_idx + 1 < parts.len() {
                parse_all_modifiers(&mut dice, &parts[dice_idx + 1..])?;
            }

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
                        "A number in front of the dice can't be combined with math before \
                         `f#` or `b#` unless there is also a target (`t#`)"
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

    // Parse modifiers
    parse_all_modifiers(&mut dice, &parts[1..])?;

    Ok(dice)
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
/// is never touched.
fn fold_negative_operands(expression: &str) -> std::borrow::Cow<'_, str> {
    NEGATIVE_OPERAND_REGEX.replace_all(expression, |captures: &regex::Captures| {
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
                    if remaining_chars.contains(['+', '-', '*', '/']) {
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
            "/" if operand == 0 => return Err(anyhow!("Cannot divide by zero")),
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
            "{kind} `{advantage}` already keeps one die (`{dice}`); write the dice out with the keep you want"
        );
    }
    let written_out =
        written_out.filter(|dice| parse_dice_string(&format!("{dice} {modifiers}")).is_ok());
    match written_out {
        Some(dice) => anyhow!(
            "{kind} `{advantage}` can't take `{modifiers}` directly; write `{dice}` in place of `{advantage}`"
        ),
        None => anyhow!("{kind} `{advantage}` can't take `{modifiers}` directly"),
    }
}

fn unexpected_before_dice(before_dice: &[String]) -> anyhow::Error {
    anyhow!(
        "Unexpected `{}` between `{}` and the dice",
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
        r"^(ie\d*)",                      // indefinite explode — ie, ie6 (BEFORE regular explode)
        r"^(adv\d+)",                     // advantage — adv1 (BEFORE alien)
        r"^(dis\d+)",                     // disadvantage — dis1 (BEFORE drop and d6s)
        r"^(irg\d+)",                     // indefinite reroll greater — irg5 (BEFORE rg)
        r"^(irx\d+)",                     // indefinite reroll exact — irx6 (BEFORE rx and i)
        r"^(ir\d+)",                      // indefinite reroll — ir1 (BEFORE regular reroll)
        r"^(i\d*)",                       // implode — i, i2 (AFTER ie/irg/irx/ir)
        r"^(tdhc?)",                      // darkest house — tdhc, tdh (BEFORE target and drop)
        r"^(km\d+)",                      // keep middle — km3 (BEFORE regular keep)
        r"^(kl\d+)",                      // keep low — kl2 (BEFORE regular keep)
        r"^(tl\d+)",                      // target lower — tl5 (BEFORE regular target)
        r"^(rg\d+)",                      // reroll greater — rg5
        r"^(rx\d+)",                      // reroll exact — rx6 (BEFORE regular reroll)
        r"^(k\d+)",                       // keep high — k3
        r"^(d\d+)",                       // drop — d1
        r"^(r\d+)",                       // reroll — r1
        r"^(t\d+)",                       // target — t4, t7
        r"^(favor\d+)",                   // Broken Empires Favor (BEFORE failure)
        r"^(f\d+)",                       // failure — f1
        r"^(esss?\d+)",                   // essence20 — ess4, esss4 (BEFORE explode)
        r"^(e\d*)",                       // explode — e, e6 (AFTER indefinite explode)
        r"^(b\d*)",                       // botch — b, b1
        r"^(cpd)",                        // cyberpunk red damage — cpd (BEFORE cancel's bare `c`)
        r"^(c)",                          // cancel — c
        r"^(wfrp\d+)",                    // warhammer fantasy — wfrp67 (BEFORE wng/wit/ww)
        r"^(tbe\d+(?:e\d+)?)",            // The Broken Empires — tbe65e4 (keeps e# as Expertise)
        r"^(wng\d*t?)",                   // wrath & glory — wng patterns
        r"^(gb|gbs)",                     // godbound — gb, gbs
        r"^(hs[nkh])",                    // hero system — hsn, hsk, hsh
        r"^(dh)",                         // dark heresy — dh
        r"^(fudge|df)",                   // fudge — fudge, df
        r"^(d6s\d+(?:\+\d+)?(?:\-\d+)?)", // d6 system — d6s patterns
        r"^(cpr)",                        // cyberpunk red — cpr
        r"^(wit)",                        // witcher — wit
        r"^(bnw)",                        // brave new world — bnw
        r"^(alien)",                      // alien base — alien (exact)
        r"^(aliens\d+)",                  // alien stress — aliens1, aliens2, etc.
        r"^(wwc\d+)",                     // wild words cut — wwc2, wwc3, etc. (before basic ww)
        r"^(ms\d+[ad]?|ms[ad]?|ms)",      // mothership
        r"^(ww)",                         // wild words — ww (basic)
        r"^(plot)",                       // plotweaver — plot
    ]
    .iter()
    .map(|pattern| Regex::new(pattern).expect("Failed to compile SPLIT_MODIFIER_PATTERNS entry"))
    .collect()
});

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
            return Err(anyhow!(
                "Unable to parse combined modifier: '{}' at position: '{}'. Expected valid modifier pattern.",
                input,
                remaining
            ));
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
        return Err(anyhow!("No valid modifiers found in: {}", input));
    }

    Ok(modifiers)
}

/// True when `input`, or any `;`-separated part of it, carries the `p` flag
/// where a roll reads it: before the dice, behind any mix of other flags, a
/// label and a roll set's count (`(Stats) 6 p 4d6 k3`). A roll that fails to
/// parse has no results to read the flag from, so its error uses this instead;
/// reading only the very start posted `(Stats) 6 p 4d6 k0`'s error publicly.
pub fn is_private_expression(input: &str) -> bool {
    // Only as much as the parser reads: each pass rescans the rest, and an
    // over-long input (Discord allows 6000 characters) cost ~86 ms here.
    let end = input
        .char_indices()
        .nth(MAX_INPUT_LENGTH)
        .map_or(input.len(), |(i, _)| i);
    let input = &input[..end];
    normalize_dice_text(input).split(';').any(|part| {
        let mut flags = create_default_dice_roll();
        let mut remaining = part.trim();
        loop {
            let before = remaining;
            remaining = parse_flags(&mut flags, remaining);
            remaining = parse_label(&mut flags, remaining).trim_start();
            if let Some(captures) = SET_REGEX.captures(remaining)
                && let Some(rest) = captures.get(2)
            {
                remaining = rest.as_str();
            }
            if flags.private || remaining == before {
                return flags.private;
            }
        }
    })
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

fn parse_base_dice(dice: &mut DiceRoll, part: &str) -> Result<()> {
    // Try alias expansion first (this handles +d20, -d20, etc.)
    if let Some(expanded) = super::aliases::expand_alias(part) {
        let expanded_dice = parse_single_dice_expression(&expanded)?;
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
        // Parse the dice part
        parse_simple_dice_part(dice, &dice_part)?;

        // Parse the modifiers part if any
        parse_modifiers_from_part(dice, &modifiers_part)?;
        return Ok(());
    }

    Err(anyhow!("Invalid dice expression: {}", part))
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
// DICE_ONLY_REGEX guarantees digits, so a failed parse can only mean the number overflowed.
fn parse_dice_term(part: &str) -> Result<(u32, u32)> {
    let captures = DICE_ONLY_REGEX
        .captures(part)
        .ok_or_else(|| anyhow!("Invalid dice expression: {}", part))?;

    let count = match captures.get(1) {
        Some(m) => m
            .as_str()
            .parse()
            .map_err(|_| anyhow!("Maximum {MAX_DICE} dice allowed"))?,
        None => 1,
    };
    let sides = if &captures[2] == "%" {
        100
    } else {
        captures[2]
            .parse()
            .map_err(|_| anyhow!("Maximum {MAX_SIDES} sides allowed"))?
    };

    if count == 0 {
        return Err(anyhow!("Cannot roll 0 dice"));
    }
    if count > MAX_DICE {
        return Err(anyhow!("Maximum {MAX_DICE} dice allowed"));
    }
    if sides < 1 {
        return Err(anyhow!("Dice must have at least 1 side"));
    }
    if sides > MAX_SIDES {
        return Err(anyhow!("Maximum {MAX_SIDES} sides allowed"));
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

/// The error for an operator with no number or dice after it. It said "Invalid
/// modifier '+' - contains operator", blaming the `+` for `1d20 + 99999999999` (a
/// number too large) or `4d6+2k3` (an operand that isn't one).
fn missing_operand(operator: &str, operand: Option<&String>) -> anyhow::Error {
    match operand {
        Some(number) if number.bytes().all(|b| b.is_ascii_digit()) => anyhow!(
            "{number} is too large: a number can be at most {}",
            i32::MAX
        ),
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
        r"^(ie\d*)",    // Indefinite explode first (longer pattern)
        r"^(adv\d+)",   // Advantage (before explode)
        r"^(dis\d+)",   // Disadvantage (before drop)
        r"^(irg\d+)",   // Indefinite reroll greater
        r"^(irx\d+)",   // Indefinite reroll exact
        r"^(ir\d+)",    // Indefinite reroll
        r"^(i\d*)",     // Implode (AFTER ie/irg/irx/ir)
        r"^(km\d+)",    // Keep middle
        r"^(kl\d+)",    // Keep low
        r"^(tl\d+)",    // Target lower (must come before regular target)
        r"^(rg\d+)",    // Reroll greater
        r"^(rx\d+)",    // Reroll exact
        r"^(e\d*)",     // Explode
        r"^(k\d+)",     // Keep high
        r"^(d\d+)",     // Drop
        r"^(r\d+)",     // Reroll
        r"^(t\d+)",     // Target - KEY FOR D6 LEGENDS
        r"^(favor\d+)", // Broken Empires Favor (before failure)
        r"^(f\d+)",     // Failure - KEY FOR D6 LEGENDS
        r"^(b\d*)",     // Botch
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
        r"^ie\d*",    // Indefinite explode: ie, ie6
        r"^adv\d+",   // Advantage: adv1 (before explode)
        r"^dis\d+",   // Disadvantage: dis1 (before drop)
        r"^irg\d+",   // Indefinite reroll greater: irg5
        r"^irx\d+",   // Indefinite reroll exact: irx6
        r"^ir\d+",    // Indefinite reroll: ir1
        r"^i\d*",     // Implode: i, i2 (AFTER ie/irg/irx/ir)
        r"^km\d+",    // Keep middle: km3
        r"^kl\d+",    // Keep low: kl2
        r"^tl\d+",    // Target lower: tl5
        r"^tn\d+",    // Conan 2d20 target number: tn12, tn12f3c19 (before t)
        r"^rg\d+",    // Reroll greater: rg5
        r"^rx\d+",    // Reroll exact: rx6
        r"^k\d+",     // Keep high: k3
        r"^d\d+",     // Drop: d1
        r"^r\d+",     // Reroll: r1
        r"^t\d+",     // Target: t4, t7 - CRITICAL FOR D6 LEGENDS
        r"^favor\d+", // Broken Empires Favor (before failure)
        r"^f\d+",     // Failure: f1 - CRITICAL FOR D6 LEGENDS
        r"^esss?\d+", // Essence20 skill die: ess4, esss4 (before explode)
        r"^e\d*",     // Explode: e, e6
        r"^b\d*",     // Botch: b, b1
        r"^c$",       // Cancel: c (exact match)
        // System modifiers
        r"^wfrp\d+",         // Warhammer Fantasy 4e: wfrp67
        r"^tbe\d+(?:e\d+)?", // The Broken Empires: tbe65e4 (e# is Expertise)
        r"^wng",             // Wrath & Glory patterns
        r"^gb$",             // Godbound (exact)
        r"^gbs$",            // Godbound straight (exact)
        r"^hs[nkh]",         // Hero System
        r"^dh$",             // Dark Heresy (exact)
        r"^fudge$",          // Fudge (exact)
        r"^df$",             // Fudge dice (exact)
        r"^d6s\d+",          // D6 System
        r"^cpr$",            // Cyberpunk Red (exact)
        r"^cpd$",            // Cyberpunk Red damage (exact)
        r"^wit$",            // Witcher (exact)
        r"^alien$",          // Alien base modifier (exact)
        r"^aliens\d+",       // Alien stress modifiers: aliens1, aliens2, etc.
        r"^fitd$",           // Forged in the Dark (exact)
        r"^fitd0$",          // FitD zero dice (exact)
        r"^plot$",           // Plotweaver/Cosmere RPG plot die (exact)
        r"^tdhc?$",          // The Darkest House die: tdh, tdhc (exact)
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
                .map_err(|_| anyhow!("Number too large to divide by dice: {second}"))?;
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
                    return Err(anyhow!("Cannot divide by zero"));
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
        // Parse the dice part
        parse_simple_dice_part(&mut dice, &dice_part)?;

        // Parse the modifiers part if any
        parse_modifiers_from_part(&mut dice, &modifiers_part)?;
        Ok(dice)
    } else {
        Err(anyhow!("Invalid complex dice expression: {}", input))
    }
}

// Edge/trouble count for `mme<N>`/`mmt<N>`. A bare `mme` is one edge, as `mm e` is
// and as the rules define an edge; it used to mean none. Each count is a reroll loop in
// the roller, so it shares the dice cap: `mme2147483647` would have hung a worker, and an
// overflowing count silently became 0.
fn parse_marvel_count(digits: &str, part: &str, what: &str) -> Result<i32> {
    if digits.is_empty() {
        return Ok(1);
    }
    if !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(anyhow!("Invalid Marvel Multiverse modifier '{}'", part));
    }
    match digits.parse::<u32>() {
        Ok(count) if count <= MAX_DICE => Ok(count as i32),
        _ => Err(anyhow!("Maximum {MAX_DICE} {what} allowed")),
    }
}

// Shared level parsing for the advantage/disadvantage modifiers. The upper
// bound mirrors the 500 dice cap, since each level rolls one extra die.
fn parse_advantage_level(digits: &str, part: &str) -> Result<u32> {
    let level: u32 = digits
        .parse()
        .map_err(|_| anyhow!("Invalid advantage/disadvantage level in '{}'", part))?;

    if level > MAX_DICE {
        return Err(anyhow!(
            "Maximum advantage/disadvantage level is {MAX_DICE}"
        ));
    }

    Ok(level)
}

// Essence20 skill dice are carried as a rank number into `ESSENCE20_RANKS`
// (1 = d2 … 8 = 3d6) so the modifier token never contains a `d`.
fn parse_essence20_rank(digits: &str, part: &str, specialization: bool) -> Result<Modifier> {
    let rank: u32 = digits
        .parse()
        .map_err(|_| anyhow!("Invalid Essence20 skill rank in '{}'", part))?;

    let highest_rank = ESSENCE20_RANKS.len() as u32;
    if !(1..=highest_rank).contains(&rank) {
        return Err(anyhow!(
            "Essence20 skill rank must be 1-{highest_rank}, got {rank}"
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
                .map_err(|_| anyhow!("Invalid number in target number modifier")),
            None => Ok(default),
        }
    };

    let target = number(1, 0)?;
    let focus = number(2, 0)?;
    let complication = number(3, 20)?;

    if !(1..=20).contains(&target) {
        return Err(anyhow!("Target number must be 1-20, got {}", target));
    }
    if focus > CONAN_MAX_FOCUS {
        return Err(anyhow!(
            "Focus must be 0-{}, got {}",
            CONAN_MAX_FOCUS,
            focus
        ));
    }
    if focus > target {
        return Err(anyhow!(
            "Focus {} cannot exceed target number {}",
            focus,
            target
        ));
    }
    if !(2..=20).contains(&complication) {
        return Err(anyhow!(
            "Complication range must be 2-20, got {}",
            complication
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
    let modifier = parse_modifier_token(part)?;
    // The value alone: an alias's token (`wngw1dn…`) isn't what the user typed
    if let Some(value) = oversized_threshold(&modifier) {
        return Err(anyhow!(
            "{value} is too large: a modifier's number can be at most {}",
            i32::MAX
        ));
    }
    Ok(modifier)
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
        return Err(anyhow!("Unrecognized modifier pattern: 'l' in 'l'"));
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
            .map_err(|_| anyhow!("Invalid stress level in Alien stress modifier '{}'", part))?;

        if stress_level == 0 {
            return Err(anyhow!("Alien stress level cannot be 0"));
        }
        if stress_level > 10 {
            return Err(anyhow!("Alien stress level cannot exceed 10"));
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
            .map_err(|_| anyhow!("Invalid Cypher System level in '{}'", part))?;
        if !(1..=10).contains(&level) {
            return Err(anyhow!(
                "Cypher System difficulty level must be 1-10, got {}",
                level
            ));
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
            .map_err(|_| anyhow!("Invalid WFRP target in '{}'", part))?;
        if target > WFRP_MAX_TARGET {
            return Err(anyhow!(
                "Maximum WFRP target is {WFRP_MAX_TARGET}, got {target}"
            ));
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
            return Err(anyhow!("Invalid Broken Empires skill in '{}'", part));
        }

        let skill: u32 = skill_text
            .parse()
            .map_err(|_| anyhow!("Invalid Broken Empires skill in '{}'", part))?;
        if skill == 0 {
            return Err(anyhow!("Broken Empires skill must be greater than 0"));
        }
        let expertise: u32 = expertise_text
            .unwrap_or("0")
            .parse()
            .map_err(|_| anyhow!("Invalid Broken Empires Expertise in '{}'", part))?;
        if expertise_text.is_some() && expertise == 0 {
            return Err(anyhow!("Broken Empires Expertise must be positive"));
        }
        if expertise > i32::MAX as u32 {
            return Err(anyhow!("Broken Empires Expertise is too large"));
        }
        return Ok(Modifier::BrokenEmpires(skill, expertise));
    }

    if let Some(stripped) = part.strip_prefix("favor") {
        let points: u32 = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid Broken Empires Favor in '{}'", part))?;
        if !(1..=3).contains(&points) {
            return Err(anyhow!(
                "Broken Empires Favor spent per roll must be 1-3, got {points}"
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
                "Conan skill rolls support 1-{} dice, got {}",
                CONAN_MAX_POOL,
                dice_count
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
            return Err(anyhow!(
                "Conan combat dice count must be 1-100, got {}",
                dice_count
            ));
        }
    }

    if is_multi_sided_dice_expression(part) {
        // This is additional dice that should be added to the roll
        let dice_roll = parse_dice_expression_only(part)?;
        return Ok(Modifier::AddDice(dice_roll));
    }

    // Check for invalid characters before parsing numbers
    if part.contains(['+', '-', '*', '/']) {
        return Err(anyhow!("Invalid modifier '{}' - contains operator", part));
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
            .map_err(|_| anyhow!("Invalid D6 System count in '{}'", part))?;
        // The roller rolls `count` dice in one go; uncapped, `d6s4294967295` hung a worker.
        if count > MAX_DICE {
            return Err(anyhow!("Maximum {MAX_DICE} dice allowed"));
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
            .map_err(|_| anyhow!("Invalid drop value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot drop 0 dice"));
        }
        return Ok(Modifier::Drop(num));
    }

    // Check indefinite reroll greater (irg) BEFORE regular reroll greater (rg)
    if let Some(stripped) = part.strip_prefix("irg") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid indefinite reroll greater value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll on 0 - invalid threshold"));
        }
        return Ok(Modifier::RerollGreaterIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix("rg") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid reroll greater value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll on 0 - invalid threshold"));
        }
        return Ok(Modifier::RerollGreater(num));
    }

    // Exact rerolls (irx, rx) BEFORE `ir` and `r`, which would reject the `x`
    if let Some(stripped) = part.strip_prefix("irx") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid indefinite reroll exact value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll 0s - no die shows 0"));
        }
        return Ok(Modifier::RerollExactIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix("rx") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid reroll exact value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll 0s - no die shows 0"));
        }
        return Ok(Modifier::RerollExact(num));
    }

    // Continue with other modifiers...
    if let Some(stripped) = part.strip_prefix("ir") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid reroll value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll on 0 - invalid threshold"));
        }
        return Ok(Modifier::RerollIndefinite(num));
    }

    if let Some(stripped) = part.strip_prefix('r') {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid reroll value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot reroll on 0 - invalid threshold"));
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
                    .map_err(|_| anyhow!("Invalid implode value in '{}'", part))?,
            )
        };
        if let Some(val) = num
            && val == 0
        {
            return Err(anyhow!("Cannot implode on 0"));
        }
        return Ok(Modifier::Implode(num));
    }

    if let Some(stripped) = part.strip_prefix("km") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid keep middle value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot keep 0 dice"));
        }
        return Ok(Modifier::KeepMiddle(num));
    }

    if let Some(stripped) = part.strip_prefix("kl") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid keep low value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot keep 0 dice"));
        }
        return Ok(Modifier::KeepLow(num));
    }

    if let Some(stripped) = part.strip_prefix('k') {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid keep value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Cannot keep 0 dice"));
        }
        return Ok(Modifier::KeepHigh(num));
    }

    // Target with doubles t{num}ds{num} must be checked BEFORE other targets
    if let Some(captures) = TARGET_DS_SIDES_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| anyhow!("Invalid target value in TargetWithDoubleSuccess '{}'", part))?;
        let double_value = captures[2]
            .parse()
            .map_err(|_| anyhow!("Invalid double value in TargetWithDoubleSuccess '{}'", part))?;

        // Validation for new syntax only
        if target == 0 {
            return Err(anyhow!("Target value must be greater than 0"));
        }
        if double_value == 0 {
            return Err(anyhow!("Double success must be greater than 0"));
        }
        if double_value < target {
            return Err(anyhow!(
                "Double success ({}) must be >= target value ({})",
                double_value,
                target
            ));
        }

        return Ok(Modifier::TargetWithDoubleSuccess(target, double_value));
    }

    // Check for t{target}ds pattern (default double success = target)
    if let Some(captures) = TARGET_DS_REGEX.captures(part) {
        let target = captures[1]
            .parse()
            .map_err(|_| anyhow!("Invalid target value in TargetWithDoubleSuccess '{}'", part))?;

        // Validation
        if target == 0 {
            return Err(anyhow!("Target value must be greater than 0"));
        }

        // Default: double success value = target value
        return Ok(Modifier::TargetWithDoubleSuccess(target, target));
    }

    // Parse target lower with double success (explicit)
    if let Some(captures) = TARGET_LOWER_DS_SIDES_REGEX.captures(part) {
        let target = captures[1].parse().map_err(|_| {
            anyhow!(
                "Invalid target value in TargetLowerWithDoubleSuccess '{}'",
                part
            )
        })?;
        let double_value = captures[2].parse().map_err(|_| {
            anyhow!(
                "Invalid double success value in TargetLowerWithDoubleSuccess '{}'",
                part
            )
        })?;

        // Validation
        if target == 0 {
            return Err(anyhow!("Target lower value must be greater than 0"));
        }
        if double_value == 0 {
            return Err(anyhow!("Double success value must be greater than 0"));
        }
        if double_value > target {
            return Err(anyhow!(
                "Double success value ({}) must be <= target lower value ({})",
                double_value,
                target
            ));
        }

        return Ok(Modifier::TargetLowerWithDoubleSuccess(target, double_value));
    }

    // Parse target lower with double success (default)
    if let Some(captures) = TARGET_LOWER_DS_REGEX.captures(part) {
        let target = captures[1].parse().map_err(|_| {
            anyhow!(
                "Invalid target value in TargetLowerWithDoubleSuccess '{}'",
                part
            )
        })?;

        // Validation
        if target == 0 {
            return Err(anyhow!("Target lower value must be greater than 0"));
        }

        // Default: double success value = target value
        return Ok(Modifier::TargetLowerWithDoubleSuccess(target, target));
    }

    // Target Lower (tl) must be checked BEFORE Target (t) to avoid conflicts
    if let Some(stripped) = part.strip_prefix("tl") {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid target lower value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Target lower value must be greater than 0"));
        }
        return Ok(Modifier::TargetLower(num));
    }

    if let Some(stripped) = part.strip_prefix('t') {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid target value in '{}'", part))?;
        if num == 0 {
            return Err(anyhow!("Target value must be greater than 0"));
        }
        return Ok(Modifier::Target(num));
    }

    if let Some(stripped) = part.strip_prefix('f') {
        let num = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid failure value in '{}'", part))?;
        // `f0` counted no die, so the roll quietly showed 0 failures
        if num == 0 {
            return Err(anyhow!("Failure value must be greater than 0"));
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
                    .map_err(|_| anyhow!("Invalid botch value in '{}'", part))?,
            )
        };
        // `b0` counted no die, so the roll quietly showed 0 botches
        if num == Some(0) {
            return Err(anyhow!("Botch value must be greater than 0"));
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
                    .map_err(|_| anyhow!("Invalid wrath dice count in '{}'", part))?;
            }
        }

        let (difficulty, use_total) = parse_wrath_glory_mode(remaining)
            .ok_or_else(|| anyhow!("Invalid Wrath & Glory modifier: {}", part))?;

        // 0 for rolls without a Wrath Die: damage, Determination and
        // Initiative ("This roll does not include a Wrath Die", p.178).
        if wrath_count > 5 {
            return Err(anyhow!("Wrath dice count must be 0-5, got {wrath_count}"));
        }
        return Ok(Modifier::WrathGlory(difficulty, use_total, wrath_count));
    }

    // Savage Worlds handling (AFTER D6 System but before other modifiers)
    if let Some(stripped) = part.strip_prefix("sw") {
        let sides = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid Savage Worlds trait die in '{}'", part))?;
        if !(4..=12).contains(&sides) || sides % 2 != 0 {
            return Err(anyhow!(
                "Savage Worlds trait die must be d4, d6, d8, d10, or d12"
            ));
        }
        return Ok(Modifier::SavageWorlds(sides));
    }

    // Shadowrun handling
    if let Some(stripped) = part.strip_prefix("shadowrun") {
        let dice_count = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid Shadowrun dice count in '{}'", part))?;
        if dice_count == 0 {
            return Err(anyhow!("Shadowrun dice count must be greater than 0"));
        }
        return Ok(Modifier::Shadowrun(dice_count));
    }

    // Wild Words RPG cutting mechanics
    if let Some(stripped) = part.strip_prefix("wwc") {
        let cut_count: u32 = stripped
            .parse()
            .map_err(|_| anyhow!("Invalid cut count in Wild Words modifier '{}'", part))?;

        if cut_count == 0 {
            return Err(anyhow!("Cannot cut 0 dice in Wild Words"));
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
        let edges = parse_marvel_count(stripped, part, "edges")?;
        return Ok(Modifier::MarvelMultiverse(edges, 0));
    }

    if let Some(stripped) = part.strip_prefix("mmt") {
        let troubles = parse_marvel_count(stripped, part, "troubles")?;
        return Ok(Modifier::MarvelMultiverse(0, troubles));
    }

    if let Some(stripped) = part.strip_prefix("sil") {
        if stripped.is_empty() {
            return Ok(Modifier::Silhouette(1));
        } else {
            let dice_count = stripped
                .parse()
                .map_err(|_| anyhow!("Invalid Silhouette dice count in '{}'", part))?;
            if dice_count == 0 || dice_count > 10 {
                return Err(anyhow!(
                    "Silhouette dice count must be 1-10, got {}",
                    dice_count
                ));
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

            let pool_size = pool_str
                .parse::<u32>()
                .map_err(|_| anyhow!("Invalid VTM5 pool size in '{}'", part))?;
            let hunger_dice = hunger_str
                .parse::<u32>()
                .map_err(|_| anyhow!("Invalid VTM5 hunger dice count in '{}'", part))?;

            // Validate ranges
            if pool_size == 0 || pool_size > 30 {
                return Err(anyhow!("VTM5 pool size must be 1-30, got {}", pool_size));
            }
            if hunger_dice > pool_size {
                return Err(anyhow!(
                    "VTM5 hunger dice ({}) cannot exceed pool size ({})",
                    hunger_dice,
                    pool_size
                ));
            }
            if hunger_dice > 5 {
                return Err(anyhow!(
                    "VTM5 hunger dice cannot exceed 5, got {}",
                    hunger_dice
                ));
            }

            return Ok(Modifier::VampireMasquerade5(pool_size, hunger_dice));
        }
    }

    // Lasers & Feelings handling (lf2, lf2l, lf2f, etc.)
    if let Some(stripped) = part.strip_prefix("lf") {
        // Parse target and optional type (lf4l, lf4f, lf4)
        let chars: Vec<char> = stripped.chars().collect();

        if chars.is_empty() {
            return Err(anyhow!("Invalid Lasers & Feelings format: '{}'", part));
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
            return Err(anyhow!("Invalid Lasers & Feelings target in '{}'", part));
        }

        let target_str: String = chars[..number_end].iter().collect();
        let type_str: String = chars[number_end..].iter().collect();

        let target = target_str
            .parse()
            .map_err(|_| anyhow!("Invalid Lasers & Feelings target in '{}'", part))?;

        // Validate target number (2-5 as per L&F rules)
        if !(2..=5).contains(&target) {
            return Err(anyhow!(
                "Lasers & Feelings target must be between 2 and 5, got {} in '{}'",
                target,
                part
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
                    "Invalid Lasers & Feelings type '{}' in '{}'",
                    type_str,
                    part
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
            .map_err(|_| anyhow!("Invalid cut count in Wild Words modifier"))?;

        if cut_count == 0 {
            return Err(anyhow!("Cannot cut 0 dice in Wild Words"));
        }

        return Ok(Modifier::WildWords(Some(cut_count)));
    }

    Err(anyhow!("Unknown modifier: {}", part))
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
    Regex::new(r"^(\d{2,})d(\d+)$").expect("Failed to compile MULTI_DIGIT_COUNT_DICE_REGEX")
});

static MULTI_DIGIT_SIDES_DICE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d)d(\d{2,})$").expect("Failed to compile MULTI_DIGIT_SIDES_DICE_REGEX")
});

static COMMON_DIE_SIZE_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"^(\d+)d([46]|8|10|12|20|100)$").expect("Failed to compile COMMON_DIE_SIZE_REGEX")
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
        r"^\d*d\d+$", // Basic dice like "3d6", "d20", "1d4"
        r"^\d*d%$",   // Percentile dice like "d%", "2d%"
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
        .map_err(|_| anyhow!("Invalid set count"))?;

    // VALIDATION: Centralized in one place
    if !(2..=20).contains(&count) {
        return Err(anyhow!("Set count must be between 2 and 20"));
    }

    // Parse the dice expression
    let mut dice = parse_single_dice_expression(&expand_roll_set_expression(&captures[2]))?;

    // Transfer metadata if provided (for flag support)
    if let Some(meta) = metadata {
        transfer_dice_metadata(meta, &mut dice);
    }

    Ok(build_roll_set(&dice, count))
}
