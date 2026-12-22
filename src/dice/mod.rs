//! Core domain types and the top-level `parse_and_roll` convenience function.
//!
//! Everything in the dice engine revolves around three types:
//!
//! * [`DiceRoll`] — a fully-parsed dice expression ready to be executed.
//!   Produced by `parser::parse_dice_string`.
//! * [`RollResult`] — the outcome of executing one `DiceRoll`.
//!   Produced by `roller::roll_dice`.
//! * [`Modifier`] — an enum variant attached to a `DiceRoll` that changes how
//!   the roll is resolved (exploding, keep/drop, success counting, game-system
//!   specific logic, …).
//!
//! [`DiceGroup`] records the individual dice that belong to one "roll event"
//! (e.g. the base dice vs. an exploded pool) and is used by the formatter to
//! produce the per-dice breakdown shown in Discord messages.
//!
//! # Adding a new game system
//!
//! Follow this sequence — every step is required:
//!
//! 1. `aliases.rs`            — add alias expansion
//! 2. **this file**           — add a `Modifier` variant
//! 3. `parser.rs`             — add parsing in `split_combined_modifiers` and
//!    `parse_modifiers_from_part`
//! 4. `roller.rs`             — add roll execution logic
//! 5. **this file**           — add display logic to [`RollResult`], if notes aren't enough
//! 6. `game_systems_tests.rs` — add table-driven tests
//! 7. `roll_syntax.md`        — document the new syntax
//!
//! # Modifier ordering invariant
//!
//! **Drop before explode.**  [`Modifier::Advantage`] / [`Modifier::Disadvantage`]
//! discard their surplus dice before any explosion runs, and a discarded die is
//! never reconsidered for explosion.  Open Legend requires this.
//!
//! `d#`/`k#` run the other way round: they are applied *after* explosions, so
//! exploded dice can themselves be dropped.  Both orderings are intentional and
//! covered by tests — do not change or merge them.

pub mod aliases;
pub mod budget;
pub mod parser;
pub mod rng;
pub mod roller;

use anyhow::Result;
use once_cell::sync::Lazy;
use regex::Regex;
use std::fmt;

pub use rng::{create_enhanced_rng, create_fast_rng, create_seeded_rng, get_dice_rng};

#[derive(Debug, Clone)]
pub struct DiceRoll {
    pub count: u32,
    pub sides: u32,
    pub modifiers: Vec<Modifier>,
    pub comment: Option<String>,
    pub label: Option<String>,
    pub private: bool,
    pub simple: bool,
    pub no_results: bool,
    pub unsorted: bool,
    pub original_expression: Option<String>, // The expression as the user typed it
}

#[derive(Debug, Clone)]
pub enum HeroSystemType {
    Normal,  // hsn - normal damage
    Killing, // hsk - killing damage
    Hit,     // hsh - to hit roll (3d6 roll-under)
}

/// Essence20 skill-die ranks, lowest to highest, as `(count, sides)`.
///
/// A skill test is `1d20` plus the character's rank.  With a *specialization*
/// the character rolls their own rank **and every rank below it**, keeping the
/// single highest result (Renegade Game Studios, Essence20 core rules).
pub const ESSENCE20_RANKS: [(u32, u32); 8] = [
    (1, 2),
    (1, 4),
    (1, 6),
    (1, 8),
    (1, 10),
    (1, 12),
    (2, 8),
    (3, 6),
];

/// 1-based rank number of `count`d`sides` in [`ESSENCE20_RANKS`], or `None` if
/// it is not a legal Essence20 skill die.
pub fn essence20_rank_number(count: u32, sides: u32) -> Option<u32> {
    ESSENCE20_RANKS
        .iter()
        .position(|&rank| rank == (count, sides))
        .map(|index| index as u32 + 1)
}

#[derive(Debug, Clone, PartialEq)]
pub enum LaserFeelingsType {
    Lasers,   // Roll <= target for success
    Feelings, // Roll >= target for success
}

impl fmt::Display for LaserFeelingsType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            LaserFeelingsType::Lasers => write!(f, "Lasers"),
            LaserFeelingsType::Feelings => write!(f, "Feelings"),
        }
    }
}

/// Highest effective WFRP target a difficulty modifier can produce. A base
/// Characteristic or Skill caps at 100; Easy (+20) and Very Easy (+40) tests
/// push past it, and beyond this everything short of an automatic failure
/// succeeds anyway.
pub const WFRP_MAX_TARGET: u32 = 200;

/// The highest stress level the Alien aliases track: the character sheet's ten
/// boxes. No rule found says what a push at this level does, so the bot
/// refuses it plainly rather than claim one (aliases::alien_push_refusal).
pub(crate) const ALIEN_MAX_STRESS: u32 = 10;

/// Highest Mothership target. A relevant Skill adds its bonus to the Stat
/// (Player's Survival Guide §5: Trained +10%, Expert +15%, Master +20%), so a
/// target can pass 99; every roll but 99 then succeeds.
pub const MOTHERSHIP_MAX_TARGET: u32 = 200;

/// Conan caps Expertise and Focus at 5, so a Focus above this is a typo rather
/// than a legal rating.
pub const CONAN_MAX_FOCUS: u32 = 5;

/// A Conan test uses at most 5d20, but assistance dice explicitly do not count
/// toward that limit and are capped at +4d20, so nine is the largest pool the
/// rules can produce.
pub const CONAN_MAX_POOL: u32 = 9;

/// The largest pool any roll may draw: written dice, advantage extras, a dice
/// operand, a `d6s` pool, Marvel edges or troubles. Each die or reroll is a step
/// of a loop on a shard worker, so an unbounded count hangs every shard in the
/// process.
pub(crate) const MAX_DICE: u32 = 500;

#[derive(Debug, Clone)]
pub enum Modifier {
    Add(i32),
    Subtract(i32),
    Multiply(i32),
    Divide(i32),
    /// `N/XdY`: N divided by the roll total. Always the first modifier.
    NumberDividedByRoll(i32),
    Explode(Option<u32>),                   // e or e#
    ExplodeIndefinite(Option<u32>),         // ie or ie#
    Implode(Option<u32>),                   // i or i#
    Drop(u32),                              // d#
    Advantage(u32),                         // adv# - drop # lowest before exploding
    Disadvantage(u32),                      // dis# - drop # highest before exploding
    KeepHigh(u32),                          // k#
    KeepLow(u32),                           // kl#
    KeepMiddle(u32),                        // km#
    Reroll(u32),                            // r#
    RerollIndefinite(u32),                  // ir#
    Target(u32),                            // t#  - count successes >= target
    RerollGreater(u32),                     // rg# - reroll >= threshold once
    RerollGreaterIndefinite(u32),           // irg# - reroll >= threshold indefinitely
    RerollExact(u32),                       // rx# - reroll a die showing exactly # once
    RerollExactIndefinite(u32),             // irx# - reroll a die until it stops showing #
    TargetLower(u32),                       // tl# - count successes <= target
    TargetWithDoubleSuccess(u32, u32),      // t{target}ds{double}
    TargetLowerWithDoubleSuccess(u32, u32), // tl{target}ds{double}
    Failure(u32),                           // f#
    Botch(Option<u32>),                     // b or b#
    Cancel,                                 // c
    AddDice(DiceRoll),                      // Additional dice
    SubtractDice(DiceRoll),                 // Subtract dice result
    MultiplyDice(DiceRoll),
    DivideDice(DiceRoll),
    WrathGlory(Option<u32>, bool, u32), // Wrath & Glory: (difficulty, use_total_instead_of_successes, wrath_dice)
    Godbound(bool),                     // gb (false) or gbs (true for straight damage)
    HeroSystem(HeroSystemType),         // Hero System damage/hit calculations
    Fudge,                              // df - Fudge dice with symbol display
    DarkHeresy,
    SavageWorlds(u32),
    D6System(u32),
    Shadowrun(u32),
    MarvelMultiverse(i32, i32), // (edges, troubles) - already calculated net values
    CyberpunkRed,
    CyberpunkRedDamage,      // cpd - Nd6 damage, 2+ sixes = Critical Injury
    Wfrp(u32),               // wfrp# - Warhammer Fantasy 4e roll-under with Success Levels
    BrokenEmpires(u32, u32), // tbe#e# - The Broken Empires (skill, Expertise; 0 = none)
    BrokenEmpiresFavor(u32), // favor# - spend 1-3 Favor for +10 skill per point
    Witcher,
    CypherSystem(u32),
    BraveNewWorld(u32),
    ConanSkill(u32),  // conan, conan1-conan9 - d20 skill rolls
    ConanCombat(u32), // cd, cd4, cd5 - combat dice interpretation
    /// `tn#`, `tn#f#`, `tn#f#c#` - Conan / 2d20 skill test. Each d20 at or under
    /// `target` (Attribute + Expertise) scores one success, at or under `focus`
    /// scores two, and at or over `complication` generates a Complication.
    ///
    /// `focus` is 0 when the user omits `f#`, which means no criticals. That is
    /// correct for Conan: unlike Star Trek Adventures, a natural 1 carries no
    /// special rule here and only ever crits by being at or under the Focus.
    TwoD20Test {
        target: u32,
        focus: u32,
        complication: u32,
    },
    Silhouette(u32),
    VampireMasquerade5(u32, u32),
    LaserFeelings(u32, u32, LaserFeelingsType), // (unused, always 0; target; roll_type)
    Alien,                                      // Basic alien roll (count 6s as successes)
    // Stress dice (count 6s, track 1s for panic). `pushed` marks a roll the
    // push alias made (`alien3s1p`), which must not offer a push again.
    AlienStress {
        level: u32,
        pushed: bool,
    },
    ForgedDark,
    ForgedDarkZero,
    Daggerheart,                   // Daggerheart player roll (2d12 Hope/Fear)
    WildWords(Option<u32>),        // Wild Words RPG: None=basic, Some(n)=cut n highest dice
    Mothership(Option<u32>, bool), // Mothership RPG: (stat_target, is_advantage) - roll-under with doubles as crits
    MutantsMasterminds,            // Mutants & Masterminds degree system
    PlotDie,                       // Plotweaver system plot die
    Essence20(u32, bool),          // ess# / esss# - (skill rank 1-8, specialization)
    DarkestHouse(bool),            // tdh / tdhc - House Die (true = called upon the house)
}

impl Modifier {
    /// Splits math by position: math before the first target applies to each
    /// die, math after the last applies to the success count (when one of the
    /// targets sets a success count, see `sets_success_count`).
    pub fn is_target(&self) -> bool {
        self.sets_success_count() || matches!(self, Modifier::Failure(_) | Modifier::Botch(_))
    }

    /// Systems whose roller counts the pooled dice (Icons, sixes, the highest
    /// die) and applies no math to the result. An added dice operand joins the
    /// pool (apply_dice_operand puts its dice in kept_rolls, which these count),
    /// so `+ 1d6` works, as their rules phrase a bonus; a number or `- * /` is
    /// dropped by the roller, so the parser refuses it. Returns what the system
    /// does, for the error. W&G total mode (`wngt`) sums the dice, keeping math.
    pub fn counts_dice_without_math(&self) -> Option<&'static str> {
        match self {
            Modifier::WrathGlory(_, false, _) => Some("Wrath & Glory counts Icons"),
            Modifier::Alien | Modifier::AlienStress { .. } => Some("Alien counts sixes"),
            Modifier::ForgedDark | Modifier::ForgedDarkZero => {
                Some("Forged in the Dark reads the highest die")
            }
            Modifier::WildWords(_) => Some("Wild Words reads the highest die"),
            Modifier::LaserFeelings(..) => {
                Some("Lasers & Feelings counts dice against your number")
            }
            _ => None,
        }
    }

    /// Targets that make the roller apply math after them to the success count.
    /// `f#` and `b#` don't: with only those, math after `f#` is ignored and math
    /// after `b#` goes on the total, unless math also comes before `b#`, which
    /// drops it (`4d1 + 1 b1 + 5` is 8).
    pub fn sets_success_count(&self) -> bool {
        matches!(
            self,
            Modifier::Target(_)
                | Modifier::TargetLower(_)
                | Modifier::TargetWithDoubleSuccess(..)
                | Modifier::TargetLowerWithDoubleSuccess(..)
                | Modifier::TwoD20Test { .. }
        )
    }
}

#[derive(Debug, Clone)]
pub struct DiceGroup {
    pub _description: String, // Never displayed; kept for debugging
    pub rolls: Vec<i32>,
    pub dropped_rolls: Vec<i32>, // Dropped dice for strikethrough display
    pub modifier_type: String,   // "base", "add", "subtract", "multiply", "divide", "result"
    /// A Marvel Multiverse group, where a `-1` die is the Marvel logo. Only these
    /// groups show it as **M**: per-die math (`6d10 - 2 t7`) can leave a real -1.
    pub marvel_logo: bool,
}

#[derive(Debug, Clone, Default)]
pub struct RollResult {
    pub individual_rolls: Vec<i32>,
    pub kept_rolls: Vec<i32>,
    pub dropped_rolls: Vec<i32>,
    pub total: i32,
    pub successes: Option<i32>,
    pub failures: Option<i32>,
    pub botches: Option<i32>,
    /// A pass/fail test read by its die (Mothership): `successes` is 1 on a
    /// pass so a roll set's Total counts passes, but the headline shows the die
    /// as it does on a failure. Headlined as "**1** successes", a pass hid the
    /// number the player compares to the stat.
    pub headline_shows_die: bool,
    pub comment: Option<String>,
    pub label: Option<String>,
    pub notes: Vec<String>,
    pub dice_groups: Vec<DiceGroup>,
    pub original_expression: Option<String>, // The expression that generated this result
    pub simple: bool,                        // `s` flag: result only, no dice breakdown
    pub no_results: bool,                    // `nr` flag: dice breakdown only, no result
    pub private: bool,                       // `p` flag: ephemeral response
    pub godbound_damage: Option<i32>,        // Store converted Godbound damage
    pub fudge_symbols: Option<Vec<String>>,  // Store Fudge dice symbols
    // Wrath & Glory specific fields
    pub wng_wrath_die: Option<i32>, // Value of the wrath die (first die)
    pub wng_icons: Option<i32>,     // Count of icons (4-5 results)
    pub wng_exalted_icons: Option<i32>, // Count of exalted icons (6 results)
    pub wng_wrath_dice: Option<Vec<i32>>, // All wrath dice values (for multiple dice)
    pub suppress_comment: bool,
    pub alien_stress_level: Option<u32>, // Current stress level for Alien RPG
    pub alien_panic_roll: Option<i32>,   // Panic roll result (1d6 + stress level)
    pub alien_stress_ones: Option<i32>,  // Count of 1s rolled on stress dice
    pub fitd_outcome: Option<String>, // "SUCCESS", "PARTIAL SUCCESS", "FAILURE", "CRITICAL SUCCESS"
    pub fitd_result: Option<String>,  // Description of what the outcome means
    pub fitd_highest_die: Option<i32>, // The key die used for the result
    pub plot_symbols: Option<Vec<String>>, // Store Plot dice symbols
    // Imploded dice (`i` / `i#`): rolled extras stored as positive values and
    // subtracted from the total. Kept out of `kept_rolls` so they are never
    // dropped, kept, or counted as successes.
    pub implosion_rolls: Vec<i32>,
    // Dice of added rolls that counted their own target (`+ 1d10 t8`). Kept
    // out of `kept_rolls` so the roll's target doesn't count them twice, but
    // they are still part of the pool: cancel (`c`) reads their 10s and 1s.
    pub self_counted_operand_rolls: Vec<i32>,
}

impl RollResult {
    /// Empty result carrying the display metadata of the roll that produced it.
    ///
    /// Every game-system handler starts from this, so a field added to
    /// `RollResult` gets its per-roll default in exactly one place instead of
    /// being forgotten in one handler out of a dozen.
    pub fn from_dice(dice: &DiceRoll) -> Self {
        Self {
            comment: dice.comment.clone(),
            label: dice.label.clone(),
            original_expression: dice.original_expression.clone(),
            simple: dice.simple,
            no_results: dice.no_results,
            private: dice.private,
            ..Self::default()
        }
    }

    /// Format the dice roll display based on whether we have dice groups or kept rolls
    fn format_dice_display(&self) -> String {
        // Special handling for Fudge dice
        if let Some(ref symbols) = self.fudge_symbols {
            return format!("`[{}]`", symbols.join(", "));
        }

        // Special handling for a Plot die
        if let Some(ref symbols) = self.plot_symbols {
            return format!("`[{}]`", symbols.join(", "));
        }

        // When there are dropped dice, show every original die, not only the kept ones
        if !self.dropped_rolls.is_empty() {
            if !self.dice_groups.is_empty() {
                // Dice groups hold every original die; the dropped ones are
                // struck through after the first group (format_dice_groups)
                return self.format_dice_groups();
            } else {
                // Simple case: no dice groups, but there are dropped dice
                // Show all original dice (kept + dropped) as a single group
                let mut all_original_dice = self.individual_rolls.clone();
                all_original_dice.extend(self.dropped_rolls.clone());
                return format!(
                    "`[{}]`",
                    all_original_dice
                        .iter()
                        .map(|x| x.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                );
            }
        }

        // Standard behavior for cases without dropped dice
        if !self.dice_groups.is_empty() {
            self.format_dice_groups()
        } else if !self.kept_rolls.is_empty() {
            format!(
                "`[{}]`",
                self.kept_rolls
                    .iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        } else {
            String::new()
        }
    }

    /// Format dice groups with proper separators
    fn format_dice_groups(&self) -> String {
        let mut output = String::new();
        for (i, group) in self.dice_groups.iter().enumerate() {
            if i > 0 {
                match group.modifier_type.as_str() {
                    "add" => output.push_str(" + "),
                    "subtract" => output.push_str(" - "),
                    "multiply" => output.push_str(" * "),
                    "divide" => output.push_str(" / "),
                    "result" => output.push_str(" → "),
                    _ => output.push(' '),
                }
            }
            let formatted_rolls: Vec<String> = group
                .rolls
                .iter()
                .map(|&roll| {
                    // Plain: the dice sit in a code span, where `**M**` showed
                    // its asterisks instead of bold
                    if group.marvel_logo && roll == -1 {
                        "M".to_string()
                    } else {
                        roll.to_string()
                    }
                })
                .collect();

            output.push_str(&format!("`[{}]`", formatted_rolls.join(", ")));

            if !group.dropped_rolls.is_empty() {
                let dropped_formatted: Vec<String> = group
                    .dropped_rolls
                    .iter()
                    .map(|&roll| roll.to_string())
                    .collect();
                output.push_str(&format!(" ~~[{}]~~", dropped_formatted.join(", ")));
            }
            // The roll's own dropped dice belong to the first group, the main
            // roll's (see `update_base_group`). Printed after the last group,
            // `2d20 k1 + 1d4` read `[11, 3]` + `[1]` ~~[3]~~: the d4's drop.
            if i == 0 {
                output.push_str(&self.format_dropped_dice());
            }
        }
        output
    }

    /// Whether the dice show as groups, which place the dropped dice themselves
    fn shows_dice_groups(&self) -> bool {
        self.fudge_symbols.is_none() && self.plot_symbols.is_none() && !self.dice_groups.is_empty()
    }

    /// Format dropped dice if any exist
    fn format_dropped_dice(&self) -> String {
        if self.dropped_rolls.is_empty() {
            String::new()
        } else {
            format!(
                " ~~[{}]~~",
                self.dropped_rolls
                    .iter()
                    .map(|x| x.to_string())
                    .collect::<Vec<_>>()
                    .join(", ")
            )
        }
    }

    /// Format the result value (damage, successes, or total)
    fn format_result_value(&self) -> String {
        // Special handling for Wrath & Glory
        if let (Some(icons), Some(exalted_icons)) = (self.wng_icons, self.wng_exalted_icons) {
            let exalted_value = exalted_icons * 2;
            let icon_totals = format!(
                "TOTAL - Icons: `{icons}` Exalted Icons: `{exalted_icons}` (Value:{exalted_value})"
            );

            // Damage, Determination and exempt rolls have no Wrath Die
            let Some(wrath_dice) = self.wng_wrath_dice.as_ref() else {
                return icon_totals;
            };

            // Format wrath dice display
            let wrath_display = if wrath_dice.len() == 1 {
                format!("Wrath: `{}`", wrath_dice[0])
            } else {
                format!(
                    "Wrath: `[{}]`",
                    wrath_dice
                        .iter()
                        .map(|d| d.to_string())
                        .collect::<Vec<_>>()
                        .join(", ")
                )
            };

            return format!("{wrath_display} | {icon_totals}");
        }

        // Forged in the Dark result formatting
        if let (Some(outcome), Some(highest_die)) = (&self.fitd_outcome, self.fitd_highest_die) {
            return format!("**{outcome}** (die: `{highest_die}`)");
        }

        if let Some(gb_damage) = self.godbound_damage {
            format!("**{gb_damage}** damage")
        } else if let Some(successes) = self.successes
            && !self.headline_shows_die
        {
            let mut result = format!(
                "**{successes}** {}",
                noun(successes, "success", "successes")
            );
            if let Some(failures) = self.failures
                && failures > 0
            {
                let failures_noun = noun(failures, "failure", "failures");
                result.push_str(&format!(" ({failures} {failures_noun})"));
            }
            if let Some(botches) = self.botches
                && botches > 0
            {
                let botches_noun = noun(botches, "botch", "botches");
                result.push_str(&format!(" ({botches} {botches_noun})"));
            }
            result
        } else if let Some(botches) = self.botches {
            let botches_noun = noun(botches, "botch", "botches");
            format!("**{}** total, **{botches}** {botches_noun}", self.total)
        } else {
            format!("**{}**", self.total)
        }
    }

    /// Format the complete output based on the result type
    fn format_output(&self, show_dice: bool, show_result: bool) -> String {
        let mut output = String::new();

        if let Some(label) = &self.label {
            output.push_str(&format!("**{label}**: "));
        }

        if show_dice {
            let dice_display = self.format_dice_display();
            if !dice_display.is_empty() {
                output.push_str("Roll: ");
                output.push_str(&dice_display);
                if !self.shows_dice_groups() {
                    output.push_str(&self.format_dropped_dice());
                }
            }
        }

        if show_result {
            let result_value = self.format_result_value();
            if show_dice && !self.format_dice_display().is_empty() {
                output.push_str(&format!(" = {result_value}"));
            } else {
                output.push_str(&format!("= {result_value}"));
            }
        }

        output
    }

    /// Add comment and notes to the output
    fn add_comment_and_notes(&self, output: &mut String) {
        // Only add comment if not suppressed
        // A bare `!`, or one with only bidi controls after it (which the reply
        // drops), leaves an empty comment: no `Reason: ``` for it
        if !self.suppress_comment
            && let Some(comment) = self.comment.as_ref().filter(|c| shows_text(c))
        {
            output.push_str(&format!(" Reason: `{comment}`"));
        }

        for note in &self.notes {
            output.push_str(&format!("\n*Note: {note}*"));
        }
    }
}

impl fmt::Display for RollResult {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut output = if self.no_results {
            // Show dice breakdown but no total/results
            self.format_output(true, false)
        } else if self.simple {
            // Simple output: show only the total/successes without dice breakdown
            self.format_output(false, true)
        } else {
            // Full output: show dice breakdown and results
            self.format_output(true, true)
        };

        self.add_comment_and_notes(&mut output);
        write!(f, "{output}")
    }
}

/// A bidirectional control character. Replies drop them from the user's
/// text (a right-to-left override reversed the rest of the reply), so text made
/// only of them shows as nothing.
pub fn is_bidi_control(c: char) -> bool {
    matches!(
        c,
        '\u{061C}' | '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}'
    )
}

/// Whether `text` shows anything once a reply drops its bidi controls.
pub(crate) fn shows_text(text: &str) -> bool {
    text.chars()
        .any(|c| !c.is_whitespace() && !is_bidi_control(c))
}

pub fn parse_and_roll(input: &str) -> Result<Vec<RollResult>> {
    parse_and_roll_with_rng(input, &mut rng::get_dice_rng())
}

/// Parse and roll `input` drawing every die from `rng`.
///
/// With a seeded generator this is fully reproducible, which is how the test
/// suite pins the exact output of systems whose dice are fixed by the system
/// itself and so cannot be made deterministic through notation.
pub fn parse_and_roll_with_rng(input: &str, rng: &mut impl rand::Rng) -> Result<Vec<RollResult>> {
    let dice_expressions = crate::dice::parser::parse_dice_string(input)?;
    // One budget for every roll-set copy and `;` part of the request
    let _request = budget::RequestScope::enter();
    let mut results = Vec::new();

    for dice in dice_expressions {
        let result = crate::dice::roller::roll_dice_with_rng(dice, rng)?;
        results.push(result);
    }

    Ok(results)
}

pub fn format_multiple_results(results: &[RollResult]) -> String {
    if results.is_empty() {
        return "No dice to roll!".to_string();
    }

    if results.len() == 1 {
        return results[0].to_string();
    }

    if is_roll_set(results) {
        format_roll_set_results(results)
    } else if is_semicolon_separated(results) {
        format_semicolon_separated_results(results)
    } else {
        format_standard_multiple_results(results)
    }
}

/// Sum of a roll set's results. In `i64` because each result can be near
/// `i32::MAX` (`2 1d1 +2147483646`), and a formatter has no error to return.
fn roll_set_total(results: &[RollResult]) -> i64 {
    results
        .iter()
        .map(|result| i64::from(calculate_result_value(result)))
        .sum()
}

/// The noun for `count` things: `one` for exactly one, else `many` ("1 success",
/// "0 successes", "2 successes").
pub(crate) fn noun<T: PartialEq + From<u8>>(
    count: T,
    one: &'static str,
    many: &'static str,
) -> &'static str {
    if count == T::from(1) { one } else { many }
}

/// A roll set's Total as shown. A set of pass/fail tests whose headlines show
/// the die (`3 ms45`: 14, 53, 25) counts passes, so its Total says so
/// ("2 successes"); a bare 2 under three die values read as a wrong sum.
fn roll_set_total_text(results: &[RollResult]) -> String {
    let total = roll_set_total(results);
    if results.iter().all(|r| r.headline_shows_die) {
        format!("{total} {}", noun(total, "success", "successes"))
    } else {
        total.to_string()
    }
}

/// Format roll set results with totals and single comment display
fn format_roll_set_results(results: &[RollResult]) -> String {
    let mut output = String::new();

    // Extract the comment from the first roll to show once for the entire set
    let set_comment = results
        .first()
        .and_then(|r| r.comment.as_ref())
        .filter(|c| shows_text(c));

    for (i, result) in results.iter().enumerate() {
        if i > 0 {
            output.push('\n');
        }

        // Create a copy with suppressed comment for individual display
        let mut display_result = result.clone();
        display_result.suppress_comment = true;

        output.push_str(&display_result.to_string());
    }

    // `nr` shows dice only, no total; the reason still closes the set.
    let total = (!results.iter().all(|r| r.no_results))
        .then(|| format!("**Total: {}**", roll_set_total_text(results)));
    let reason = set_comment.map(|comment| format!("Reason: `{comment}`"));
    let footer: Vec<String> = total.into_iter().chain(reason).collect();
    if !footer.is_empty() {
        output.push('\n');
        output.push_str(&footer.join(" "));
    }

    output
}

/// The number a result adds to a roll set's Total.
///
/// A failed pass/fail test (Mothership, Mutants & Masterminds) sets `failures`
/// but leaves `successes` empty, so its die total stands in the headline. It
/// adds no successes: counted by its total, `3 ms45` added two successes to a
/// failed roll of 93 and reported 95. Every success-counting roll sets
/// `successes`, so the arm cannot catch one.
///
/// A Forged in the Dark roll is read by its outcome alone, so its dice sum
/// means nothing (`3 fitd2` showed SUCCESS, PARTIAL, FAILURE and "Total: 26").
/// Each set that reached any success tier the rules name (partial, full or
/// critical) adds one, the same way a passed Mothership test does.
fn calculate_result_value(result: &RollResult) -> i32 {
    if let Some(gb_damage) = result.godbound_damage {
        gb_damage
    } else if let Some(outcome) = &result.fitd_outcome {
        i32::from(outcome.ends_with("SUCCESS"))
    } else if let Some(successes) = result.successes {
        successes
    } else if result.failures.is_some() {
        0
    } else {
        result.total
    }
}

/// Helper function to format multiple results with a custom formatter
fn format_results_with_separator<F>(results: &[RollResult], formatter: F) -> String
where
    F: Fn(&RollResult) -> String,
{
    let mut output = String::new();
    for (i, result) in results.iter().enumerate() {
        if i > 0 {
            output.push('\n');
        }
        output.push_str(&formatter(result));
    }
    output
}

/// Format semicolon-separated results showing individual requests
fn format_semicolon_separated_results(results: &[RollResult]) -> String {
    format_results_with_separator(results, |result| {
        // Show the request for each part, without its comment or leading label
        if let Some(expr) = &result.original_expression {
            let clean_expr = strip_label_and_comment(expr);
            format!("Request: `{clean_expr}` {result}")
        } else {
            result.to_string()
        }
    })
}

/// Format standard multiple results
fn format_standard_multiple_results(results: &[RollResult]) -> String {
    format_results_with_separator(results, |result| result.to_string())
}

/// A label at the start of a roll, after any flags or roll-set count
/// (`p (Attack) 1d20`, `3 (Attack) 1d20`). Anchored at the start only: a label
/// there was echoed in the request as well as shown as the label
/// (`p (Attack) 1d20` read `` `p (Attack) 1d20` **Attack**: ``).
static LEADING_LABEL_REGEX: Lazy<Regex> = Lazy::new(|| {
    Regex::new(r"(?i)^(\s*(?:(?:p|s|nr|ul|[0-9]+)\s+)*)\([^)]*\)\s*")
        .expect("Failed to compile LEADING_LABEL_REGEX")
});

/// A roll's request as the reply echoes it: without its comments, or the label
/// each `;` part starts with, which the reply shows as the label. Split at every
/// `;`, as the parser splits the parts. A part's own request line and a private
/// roll's head line both come through here: the head kept every label but the
/// first (`p (Atk) 1d20; (Dmg) 1d8` echoed `(Dmg)` and showed **Dmg**). Flags stay.
pub fn strip_label_and_comment(expr: &str) -> String {
    let without_labels: Vec<_> = expr
        .split(';')
        .map(|part| LEADING_LABEL_REGEX.replace(part, "${1}"))
        .collect();
    strip_comment_from_expression(&without_labels.join(";"))
}

/// The expression without its comments: each `!` up to the next `;`, with the
/// spaces before it. Labels stay, a `!` inside one included (`s (Hit!) 1d20`).
pub(crate) fn strip_comment_from_expression(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let mut was_comment = false;
    for (ch, part) in parser::text_parts(expr) {
        let is_comment = part == parser::TextPart::Comment;
        if is_comment && !was_comment {
            out.truncate(out.trim_end().len());
        }
        if !is_comment {
            out.push(ch);
        }
        was_comment = is_comment;
    }
    out.trim().to_string()
}

/// A roll set: several results, each labelled "Set N" (or the user's label and
/// N), from one request. Only `;` parts carry their own expression, so several
/// results without one are a roll set. When
/// every `;` part was a roll set (`dndstats; dndstats`, `2 1d20 + 5; 2 1d8`),
/// the parts merged into one list with Set numbers starting over, no request
/// per part, and one Total that added attacks to damage. Those are `;` rolls:
/// each part shows its own request, as when the parts are mixed.
pub(crate) fn is_roll_set(results: &[RollResult]) -> bool {
    results.len() > 1
        && results
            .iter()
            .all(|r| r.original_expression.is_none() && r.label.is_some())
}

/// Semicolon-separated rolls: several results carrying their own expressions,
/// and not a roll set.
pub(crate) fn is_semicolon_separated(results: &[RollResult]) -> bool {
    results.len() > 1
        && !is_roll_set(results)
        && results.iter().any(|r| r.original_expression.is_some())
}

/// Discord's message limit, counted by [`message_length`]. Public so the tests
/// check replies against this limit and counting rule, not copies of them.
///
/// The roll formatters deliberately budget against it in bytes (see
/// `TextUnit`): a byte budget is never looser than Discord's count, so roll
/// output is simplified with a notice instead of being cut by the backstop. A
/// roll budget must subtract byte lengths (`str::len`), never `message_length`.
pub const DISCORD_MESSAGE_LIMIT: usize = 2000;

/// Why a reply shows less than the full roll.
const SIMPLIFIED_NOTICE: &str = "Simplified roll due to character limit";

/// How a length limit counts text.
///
/// Discord counts a message in UTF-16 code units, so the backstop on every reply
/// does too: counted in bytes, `/help alias` (under 2000 units, but over 2000
/// bytes for its arrows and emoji) lost its last entries. The roll formatters'
/// budgets stay in bytes, which are never fewer than UTF-16 units, so roll
/// output that fits its budget always fits the message and is never re-cut.
#[derive(Clone, Copy)]
enum TextUnit {
    Bytes,
    Utf16,
}

impl TextUnit {
    fn of_char(self, c: char) -> usize {
        match self {
            TextUnit::Bytes => c.len_utf8(),
            TextUnit::Utf16 => c.len_utf16(),
        }
    }

    fn of_str(self, text: &str) -> usize {
        text.chars().map(|c| self.of_char(c)).sum()
    }
}

/// The length of `content` as Discord counts it toward the message limit.
pub fn message_length(content: &str) -> usize {
    TextUnit::Utf16.of_str(content)
}

/// Whether `content` fits one Discord message as Discord counts it.
pub fn fits_message_limit(content: &str) -> bool {
    message_length(content) <= DISCORD_MESSAGE_LIMIT
}

/// Cut `content` to fit one Discord message, marking the cut with `...`. A send
/// over the limit fails outright and the user sees "interaction failed", so
/// every reply passes through this before it goes out.
pub fn truncate_to_message_limit(content: String) -> String {
    truncate_to(content, DISCORD_MESSAGE_LIMIT, TextUnit::Utf16)
}

/// Cut `content` to at most `limit` units, marking the cut with `...`.
fn truncate_to(mut content: String, limit: usize, unit: TextUnit) -> String {
    if unit.of_str(&content) <= limit {
        return content;
    }
    // "..." is 3 units either way. Cut before the first char that would end past
    // the room left, which is always a char boundary: `truncate` panics inside a
    // multi-byte char (emoji)
    let room = limit.saturating_sub(3);
    let mut used = 0;
    let cut = content
        .char_indices()
        .find_map(|(at, c)| {
            used += unit.of_char(c);
            (used > room).then_some(at)
        })
        .unwrap_or(content.len());
    content.truncate(cut);
    content.push_str("...");
    content
}

/// Roll output that fits a whole Discord message on its own.
pub fn format_multiple_results_with_limit(results: &[RollResult]) -> String {
    format_multiple_results_within(results, DISCORD_MESSAGE_LIMIT)
}

/// Roll output in at most `budget` bytes, falling back to ever more compact
/// forms. `/roll` passes what is left of the message after its request line;
/// budgeting the whole 2000 bytes here let output that fit on its own push the
/// finished message over, and the reply lost every number.
///
/// Every compact form ends with a note saying it was simplified: without one,
/// a `;` roll cut down to bare totals gave no sign that anything was left out.
pub fn format_multiple_results_within(results: &[RollResult], budget: usize) -> String {
    let full_output = format_multiple_results(results);

    if full_output.len() <= budget {
        return full_output;
    }

    let notice = format!("\n*Note: {SIMPLIFIED_NOTICE}*");
    let room = budget.saturating_sub(notice.len());
    let with_notice = |output: String| output + &notice;

    // Level 1: each result's value without its dice, keeping the user's
    // comment. Roll sets too: kept with their dice, this level was the full
    // output plus a Reason, so it could never fit where the full output had
    // not. The notice is added once, below; it used to replace the comment
    // as well, so a roll set showed it twice (as its Reason and as a note).
    let simplified_results: Vec<RollResult> = results
        .iter()
        .map(|r| RollResult {
            simple: true,
            ..r.clone()
        })
        .collect();

    let level1_output = if simplified_results.len() == 1 {
        simplified_results[0].to_string()
    } else if is_roll_set(&simplified_results) {
        format_roll_set_results(&simplified_results)
    } else if is_semicolon_separated(&simplified_results) {
        // Each part keeps its request, so the values can be told apart
        format_semicolon_separated_results(&simplified_results)
    } else {
        format_standard_multiple_results(&simplified_results)
    };

    if level1_output.len() <= room {
        return with_notice(level1_output);
    }

    if is_semicolon_separated(&simplified_results) {
        // The values alone, when the requests don't fit
        let values_only = format_standard_multiple_results(&simplified_results);
        if values_only.len() <= room {
            return with_notice(values_only);
        }
    }

    // Levels 2 and 3: the values only, then a summary. An `nr` roll asked for
    // no result, so it gets neither: it showed its total here.
    let compact = if results.iter().all(|r| r.no_results) {
        vec!["The dice don't fit in one message".to_string()]
    } else {
        vec![
            format_ultra_compact_results(results),
            format_summary_results(results),
        ]
    };
    // The user's comment stays while there is room: these levels dropped it
    // (`10 alien4s3 ! x`). Not for `;` parts, where it names only the first.
    let reason = (results.len() == 1 || is_roll_set(results))
        .then(|| {
            results
                .iter()
                .find_map(|r| r.comment.as_deref().filter(|c| shows_text(c)))
        })
        .flatten()
        .map(|comment| format!(" Reason: `{comment}`"));
    for output in &compact {
        if let Some(reason) = &reason
            && output.len() + reason.len() <= room
        {
            return with_notice(format!("{output}{reason}"));
        }
        if output.len() <= room {
            return with_notice(output.clone());
        }
    }

    // Level 4: Emergency truncation
    let last = compact.into_iter().last().unwrap_or_default();
    truncate_to(last, budget, TextUnit::Bytes)
}

/// Format ultra-compact results (totals only, minimal text)
fn format_ultra_compact_results(results: &[RollResult]) -> String {
    if results.is_empty() {
        return "No results".to_string();
    }

    if results.len() == 1 {
        let result = &results[0];
        if let Some(gb_damage) = result.godbound_damage {
            format!("**{gb_damage}** damage")
        } else if let Some(successes) = result.successes
            && !result.headline_shows_die
        {
            format!(
                "**{successes}** {}",
                noun(successes, "success", "successes")
            )
        } else {
            format!("**{}**", result.total)
        }
    } else {
        if is_roll_set(results) {
            // Show individual set results AND combined total
            let formatted_results: Vec<String> = results
                .iter()
                .map(|result| {
                    let value = calculate_result_value(result);
                    if let Some(gb_damage) = result.godbound_damage {
                        format!("**{gb_damage}**")
                    } else if let Some(successes) = result.successes {
                        format!("**{successes}**")
                    } else {
                        format!("**{value}**")
                    }
                })
                .collect();

            format!(
                "{}\n**Total: {}**",
                formatted_results.join(", "),
                roll_set_total_text(results)
            )
        } else {
            // Multiple separate rolls (semicolon-separated)
            let formatted_results: Vec<String> = results
                .iter()
                .map(|result| {
                    if let Some(gb_damage) = result.godbound_damage {
                        format!("**{gb_damage}** dmg")
                    } else if let Some(successes) = result.successes
                        && !result.headline_shows_die
                    {
                        format!("**{successes}** succ")
                    } else {
                        format!("**{}**", result.total)
                    }
                })
                .collect();
            formatted_results.join(", ")
        }
    }
}

/// Format summary results (very minimal information)
fn format_summary_results(results: &[RollResult]) -> String {
    if results.is_empty() {
        return "No results".to_string();
    }

    if results.len() == 1 {
        format!("Result: **{}**", calculate_result_value(&results[0]))
    } else {
        if is_roll_set(results) {
            format!(
                "{} sets, Total: **{}**",
                results.len(),
                roll_set_total_text(results)
            )
        } else {
            format!("{} results", results.len())
        }
    }
}
